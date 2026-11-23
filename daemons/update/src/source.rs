//! Unprivileged Git/helper inspection and private validated deployment snapshots.
use crate::{
    config::Config,
    fs::{atomic_write, read_regular},
    process::Runner,
    tree,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    ffi::{OsStr, OsString},
    fs,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;

pub const MANAGED: &str = "nixpkgs-unstable";

pub fn text(bytes: Vec<u8>) -> Result<String> {
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}
pub async fn as_user<S: AsRef<OsStr>>(
    runner: &Runner,
    config: &Config,
    program: impl AsRef<OsStr>,
    args: &[S],
) -> Result<Vec<u8>> {
    let program = program.as_ref();
    if !nix::unistd::geteuid().is_root() {
        return runner.run(program, args).await;
    }
    // runuser drops supplementary groups as well as uid/gid.
    let mut command = vec![
        OsStr::new("-u"),
        OsStr::new(&config.username),
        OsStr::new("--"),
        program,
    ];
    command.extend(args.iter().map(AsRef::as_ref));
    runner.run("runuser", &command).await
}

pub struct Source<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
}
pub struct Stage {
    pub local_sources: Value,
    pub temporary: TempDir,
    pub path: PathBuf,
    pub revision: String,
    // Keep local-source indirect GC roots alive until the whole stage is done.
    pub workspaces: Vec<TempDir>,
}
impl Stage {
    pub fn identity(&self) -> Result<String> {
        tree::identity(&self.path)
    }
    pub fn matches_live(&self, live: &Path) -> Result<bool> {
        tree::matches(live, &self.path)
    }
    pub fn lock(&self) -> Result<Vec<u8>> {
        read_regular(&self.path.join("flake.lock"))
    }
    pub fn replace_lock(&self, lock: &[u8]) -> Result<()> {
        atomic_write(&self.path.join("flake.lock"), lock, 0o644)
    }
}
impl Source<'_> {
    pub async fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.git_at(&self.config.flake_directory, args).await
    }
    pub async fn git_at(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let mut command = vec![OsStr::new("--no-replace-objects")];
        for setting in [
            "core.fsmonitor=false",
            "core.hooksPath=/dev/null",
            "core.untrackedCache=false",
            "core.attributesFile=/dev/null",
            "diff.external=",
        ] {
            command.extend([OsStr::new("-c"), OsStr::new(setting)]);
        }
        command.extend(["-C".as_ref(), root.as_os_str()]);
        command.extend(args.iter().map(OsStr::new));
        as_user(self.runner, self.config, "git", &command).await
    }
    pub async fn revision(&self, root: &Path) -> Result<String> {
        let rev = text(
            self.git_at(root, &["rev-parse", "--verify", "HEAD"])
                .await?,
        )?;
        ensure!(
            (rev.len() == 40 || rev.len() == 64) && rev.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid Git revision"
        );
        Ok(rev)
    }
    pub async fn clean_except_lock(&self) -> Result<bool> {
        self.clean_at(&self.config.flake_directory).await
    }
    pub async fn clean_at(&self, root: &Path) -> Result<bool> {
        // Failure MUST propagate, independently of whether stdout is empty.
        Ok(self
            .git_at(
                root,
                &[
                    "status",
                    "--porcelain=v1",
                    "--untracked-files=all",
                    "--",
                    ".",
                    ":(exclude)flake.lock",
                ],
            )
            .await?
            .is_empty())
    }
    pub async fn stage(&self) -> Result<Stage> {
        if nix::unistd::geteuid().is_root() {
            return self.stage_as_owner(None).await;
        }
        self.stage_local(None).await
    }
    /// The committed tree of `revision`, whatever the working tree holds now.
    /// Callers verify its identity; the lock is the committed one.
    pub async fn stage_revision(&self, revision: &str) -> Result<Stage> {
        ensure!(
            (revision.len() == 40 || revision.len() == 64)
                && revision.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid Git revision"
        );
        if nix::unistd::geteuid().is_root() {
            return self.stage_as_owner(Some(revision)).await;
        }
        self.stage_local(Some(revision)).await
    }
    async fn stage_as_owner(&self, requested: Option<&str>) -> Result<Stage> {
        let workspace = tempfile::Builder::new()
            .prefix("update-inspect-")
            .tempdir()?;
        self.user_owned(workspace.path())?;
        let exported = workspace.path().join("source");
        let mut arguments = vec![
            OsStr::new("source"),
            OsStr::new("archive"),
            self.config.flake_directory.as_os_str(),
            exported.as_os_str(),
        ];
        arguments.extend(requested.map(OsStr::new));
        let report: Value = serde_json::from_slice(
            &as_user(
                self.runner,
                self.config,
                std::env::current_exe()?,
                &arguments,
            )
            .await?,
        )?;
        let revision = report["revision"]
            .as_str()
            .context("missing archived revision")?
            .to_owned();
        ensure!(
            (revision.len() == 40 || revision.len() == 64)
                && revision.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid archived revision"
        );
        ensure!(
            requested.is_none_or(|wanted| wanted == revision),
            "archived a different revision"
        );
        let temporary = tempfile::Builder::new()
            .prefix("update-worker-")
            .tempdir()?;
        let path = temporary.path().join("flake");
        // Never evaluate the source-user-owned export. Copy through the existing
        // regular-file/symlink validator, then verify the complete copied identity.
        tree::copy(&exported, &path)?;
        ensure!(
            report["source_hash"] == tree::identity(&path)?
                && report["lock_hash"] == crate::fs::hash(&read_regular(&path.join("flake.lock"))?),
            "source export changed while copying"
        );
        Ok(Stage {
            local_sources: Value::Null,
            temporary,
            path,
            revision,
            workspaces: vec![workspace],
        })
    }
    async fn stage_local(&self, requested: Option<&str>) -> Result<Stage> {
        let revision = match requested {
            Some(revision) => text(
                self.git(&["rev-parse", "--verify", &format!("{revision}^{{commit}}")])
                    .await?,
            )?,
            None => self.revision(&self.config.flake_directory).await?,
        };
        let temporary = tempfile::Builder::new()
            .prefix("update-worker-")
            .tempdir()?;
        let path = temporary.path().join("flake");
        fs::create_dir(&path)?;
        let tree = self
            .git(&["ls-tree", "-rz", "--full-tree", &revision])
            .await?;
        for record in tree.split(|c| *c == 0).filter(|r| !r.is_empty()) {
            self.copy_blob(&path, record).await?;
        }
        // Lexical checks alone miss chained links. Resolve before evaluation.
        tree::validate(&path)?;
        let stage = Stage {
            local_sources: Value::Null,
            temporary,
            path,
            revision,
            workspaces: Vec::new(),
        };
        // Replacement never follows an archived link; the live lock must be regular.
        if requested.is_none() {
            stage.replace_lock(&read_regular(
                &self.config.flake_directory.join("flake.lock"),
            )?)?;
        }
        Ok(stage)
    }
    async fn copy_blob(&self, root: &Path, record: &[u8]) -> Result<()> {
        let tab = record
            .iter()
            .position(|c| *c == b'\t')
            .context("malformed Git tree")?;
        let (mode, object) = std::str::from_utf8(&record[..tab])?
            .split_once(" blob ")
            .context("unsupported Git object (submodules are not snapshots)")?;
        let relative = PathBuf::from(OsString::from_vec(record[tab + 1..].to_vec()));
        ensure!(safe_relative(&relative), "unsafe Git tree path");
        let destination = root.join(&relative);
        fs::create_dir_all(destination.parent().context("missing parent")?)?;
        let data = self.git(&["cat-file", "blob", object]).await?;
        match mode {
            "100644" => atomic_write(&destination, &data, 0o644),
            "100755" => atomic_write(&destination, &data, 0o755),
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
                Ok(std::os::unix::fs::symlink(target, destination)?)
            }
            mode => bail!("unsupported Git file mode: {mode}"),
        }
    }
    /// Helpers inspect mutable sources as the source user. Only a private copy
    /// matching the committed configuration may reach privileged Nix evaluation.
    pub async fn prepare(&self, stage: &mut Stage) -> Result<()> {
        let expected = stage.identity()?;
        let workspace = self.workspace(stage)?;
        let destination = workspace.path().join("sources");
        let result: Value = serde_json::from_slice(
            &self
                .helper(&[
                    "prepare".as_ref(),
                    workspace.path().join("input").as_os_str(),
                    destination.as_os_str(),
                    "--root-is-snapshot".as_ref(),
                ])
                .await?,
        )?;
        let root = destination.join("root");
        ensure!(
            result["flake"].as_str() == Some(&format!("path:{}", root.display())),
            "unexpected helper output root"
        );
        let prepared = stage
            .temporary
            .path()
            .join(format!("prepared-{}", stage.workspaces.len()));
        tree::copy(&root, &prepared)?;
        ensure!(
            tree::identity(&prepared)? == expected,
            "source helper changed committed configuration"
        );
        stage.path = prepared;
        let mut sources = serde_json::Map::new();
        if let Some(captured) = result["sources"].as_object() {
            for (repo, directory) in captured {
                let directory =
                    fs::canonicalize(directory.as_str().context("invalid captured source path")?)?;
                ensure!(
                    directory.starts_with(fs::canonicalize(&destination)?),
                    "captured source escapes snapshot"
                );
                sources.insert(
                    repo.clone(),
                    serde_json::to_value(tree::entries(&directory)?)?,
                );
            }
        }
        stage.local_sources = serde_json::json!({"schema_version":1,"sources":sources});
        stage.workspaces.push(workspace);
        Ok(())
    }
    pub async fn prune(&self, stage: &Stage, bytes: &[u8]) -> Result<Vec<u8>> {
        let workspace = self.workspace(stage)?;
        let lock = workspace.path().join("candidate.lock");
        fs::write(&lock, bytes)?;
        self.user_owned(&lock)?;
        self.helper(&[
            "prune-lock".as_ref(),
            workspace.path().join("input").as_os_str(),
            lock.as_os_str(),
        ])
        .await?;
        let bytes = read_regular(&lock)?;
        let _: Value = serde_json::from_slice(&bytes)?;
        Ok(bytes)
    }
    async fn helper(&self, arguments: &[&OsStr]) -> Result<Vec<u8>> {
        as_user(
            self.runner,
            self.config,
            &self.config.local_build_helper,
            arguments,
        )
        .await
    }
    fn workspace(&self, stage: &Stage) -> Result<TempDir> {
        let temp = tempfile::Builder::new()
            .prefix("update-source-")
            .tempdir()?;
        self.user_owned(temp.path())?;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))?;
        tree::copy(&stage.path, &temp.path().join("input"))?;
        Ok(temp)
    }
    fn user_owned(&self, path: &Path) -> Result<()> {
        if nix::unistd::geteuid().is_root() {
            let user = self.config.user()?;
            nix::unistd::chown(path, Some(user.uid), Some(user.gid))?;
        }
        Ok(())
    }
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}
fn safe_link(relative: &Path, target: &Path) -> bool {
    let mut depth = relative.parent().map_or(0, |p| p.components().count());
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

fn projection(mut lock: Value) -> Result<Value> {
    let root = lock["root"]
        .as_str()
        .context("missing lock root")?
        .to_owned();
    let nodes = lock["nodes"]
        .as_object_mut()
        .context("missing lock nodes")?;
    let inputs = nodes.get_mut(&root).context("missing root node")?["inputs"]
        .as_object_mut()
        .context("missing root inputs")?;
    let managed = inputs.remove(MANAGED).context("missing managed input")?;
    let managed = managed.as_str().context("managed input must be direct")?;
    ensure!(
        !inputs.values().any(|v| v.as_str() == Some(managed)),
        "managed input aliases an unmanaged input"
    );
    ensure!(
        !nodes.iter().any(|(name, n)| name != managed
            && n["inputs"]
                .as_object()
                .is_some_and(|i| i.values().any(|v| v.as_str() == Some(managed)))),
        "managed node is shared"
    );
    ensure!(nodes.remove(managed).is_some(), "missing managed node");
    Ok(lock)
}
pub fn locks_match(left: &[u8], right: &[u8]) -> bool {
    let compare = || -> Result<bool> {
        Ok(projection(serde_json::from_slice(left)?)?
            == projection(serde_json::from_slice(right)?)?)
    };
    compare().unwrap_or(false)
}
