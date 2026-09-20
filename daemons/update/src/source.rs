//! Read repository objects as the configured source user, never as root.
//! No archive extraction: objects are copied into a fresh private tree with
//! explicit path/type validation. Repository executable configuration is disabled.
use crate::{config::Config, fs::atomic_write, process::Runner};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    fs,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn read_regular(path: &Path) -> Result<Vec<u8>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "source must be a regular file: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 64 * 1024 * 1024,
        "source file exceeds size limit"
    );
    Ok(bytes)
}
pub fn file_hash(path: &Path) -> Result<String> {
    Ok(hash(&read_regular(path)?))
}
pub fn text(bytes: Vec<u8>) -> Result<String> {
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}

pub async fn as_user(
    runner: &Runner,
    config: &Config,
    program: &str,
    args: &[OsString],
) -> Result<Vec<u8>> {
    if nix::unistd::geteuid().is_root() {
        // runuser drops supplementary groups as well as uid/gid.
        let mut command = vec![
            OsString::from("-u"),
            config.username.clone().into(),
            "--".into(),
            program.into(),
        ];
        command.extend_from_slice(args);
        runner.run("runuser", &command).await
    } else {
        runner.run(program, args).await
    }
}

pub struct Source<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
}
pub struct Stage {
    pub temporary: TempDir,
    pub path: PathBuf,
    pub revision: String,
    // Keep local-source indirect GC roots alive until the whole stage is done.
    pub workspaces: Vec<TempDir>,
}
impl Source<'_> {
    pub async fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut command: Vec<OsString> = [
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "diff.external=",
            "-C",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        command.push(self.config.flake_directory.as_os_str().into());
        command.extend(args.iter().map(OsString::from));
        as_user(self.runner, self.config, "git", &command).await
    }
    pub async fn revision(&self) -> Result<String> {
        let rev = text(self.git(&["rev-parse", "--verify", "HEAD"]).await?)?;
        ensure!(
            (rev.len() == 40 || rev.len() == 64) && rev.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid Git revision"
        );
        Ok(rev)
    }
    pub async fn clean_except_lock(&self) -> Result<bool> {
        // Failure MUST propagate, independently of whether stdout is empty.
        Ok(self
            .git(&[
                "status",
                "--porcelain=v1",
                "--untracked-files=all",
                "--",
                ".",
                ":(exclude)flake.lock",
            ])
            .await?
            .is_empty())
    }
    pub async fn stage(&self) -> Result<Stage> {
        let revision = self.revision().await?;
        let temporary = tempfile::Builder::new()
            .prefix("update-worker-")
            .tempdir()?;
        let path = temporary.path().join("flake");
        fs::create_dir(&path)?;
        let tree = self
            .git(&["ls-tree", "-rz", "--full-tree", &revision])
            .await?;
        for record in tree.split(|c| *c == 0).filter(|r| !r.is_empty()) {
            let tab = record
                .iter()
                .position(|c| *c == b'\t')
                .context("malformed Git tree")?;
            let header = std::str::from_utf8(&record[..tab])?
                .split_whitespace()
                .collect::<Vec<_>>();
            ensure!(
                header.len() == 3 && header[1] == "blob",
                "unsupported Git object (submodules are not snapshots)"
            );
            let relative = PathBuf::from(OsString::from_vec(record[tab + 1..].to_vec()));
            ensure!(safe_relative(&relative), "unsafe Git tree path");
            let destination = path.join(&relative);
            fs::create_dir_all(destination.parent().context("missing parent")?)?;
            let data = self.git(&["cat-file", "blob", header[2]]).await?;
            match header[0] {
                "100644" | "100755" => atomic_write(
                    &destination,
                    &data,
                    if header[0] == "100755" { 0o755 } else { 0o644 },
                )?,
                "120000" => {
                    ensure!(
                        relative != Path::new("flake.lock"),
                        "flake.lock must not be a symlink"
                    );
                    let target = PathBuf::from(OsString::from_vec(data));
                    ensure!(
                        safe_link(&relative, &target),
                        "snapshot link escapes its root"
                    );
                    std::os::unix::fs::symlink(target, destination)?;
                }
                mode => bail!("unsupported Git file mode: {mode}"),
            }
        }
        // Lexical checks alone miss chained links (dir/a -> ../b, b -> .).
        // Resolve the finished tree before any evaluator can follow its links.
        validate_tree(&path, &path)?;
        // Replace, never follow an archived link. The live lock must be regular.
        let live = self.config.flake_directory.join("flake.lock");
        ensure!(
            fs::symlink_metadata(&live)?.is_file(),
            "live flake.lock must be regular"
        );
        atomic_write(&path.join("flake.lock"), &read_regular(&live)?, 0o644)?;
        Ok(Stage {
            temporary,
            path,
            revision,
            workspaces: Vec::new(),
        })
    }
}
pub fn validate_tree(root: &Path, directory: &Path) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let target =
                fs::canonicalize(entry.path()).context("dangling or cyclic snapshot link")?;
            ensure!(
                target.starts_with(root),
                "resolved snapshot link escapes its root"
            );
        } else if kind.is_dir() {
            validate_tree(root, &entry.path())?;
        } else {
            ensure!(kind.is_file(), "unsupported snapshot file type");
        }
    }
    Ok(())
}

pub fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}
pub fn safe_link(relative: &Path, target: &Path) -> bool {
    let mut depth = relative
        .parent()
        .map(|p| p.components().count())
        .unwrap_or(0);
    for component in target.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    true
}

/// Give a trusted, packaged source helper a disposable workspace as the source
/// user. It must never inspect mutable Git metadata with elevated credentials.
pub fn user_workspace(config: &Config) -> Result<TempDir> {
    let temp = tempfile::Builder::new()
        .prefix("update-source-")
        .tempdir()?;
    if nix::unistd::geteuid().is_root() {
        let user =
            nix::unistd::User::from_name(&config.username)?.context("source user missing")?;
        nix::unistd::chown(temp.path(), Some(user.uid), Some(user.gid))?;
    }
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))?;
    Ok(temp)
}

pub fn args(values: &[&OsStr]) -> Vec<OsString> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_path_and_link_validation() {
        assert!(!safe_relative(Path::new("../escape")));
        assert!(!safe_relative(Path::new("/escape")));
        assert!(!safe_link(Path::new("file"), Path::new("../escape")));
        assert!(!safe_link(Path::new("file"), Path::new("/etc/shadow")));
        assert!(safe_link(Path::new("dir/file"), Path::new("../inside")));
    }
}
