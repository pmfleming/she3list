//! Unprivileged, v1-compatible identity captured from local-build's original root.
use crate::{
    config::Config,
    encoding::fingerprint,
    fs::{file_hash, read_regular, write_json},
    process::Runner,
    source::{Source, text},
    tree,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FileIdentity {
    File(FileTag, bool, String),
    Link(LinkTag, String),
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum FileTag {
    #[serde(rename = "file")]
    File,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum LinkTag {
    #[serde(rename = "symlink")]
    Link,
}

pub fn file_identity(path: &Path) -> Result<Option<FileIdentity>> {
    let Some(metadata) = crate::fs::optional_metadata(path)? else {
        return Ok(None);
    };
    Ok(Some(if metadata.is_symlink() {
        FileIdentity::Link(
            LinkTag::Link,
            fs::read_link(path)?
                .to_str()
                .context("non-UTF8 link")?
                .into(),
        )
    } else {
        ensure!(
            metadata.is_file(),
            "unsupported configuration file: {}",
            path.display()
        );
        FileIdentity::File(
            FileTag::File,
            metadata.permissions().mode() & 0o111 != 0,
            file_hash(path)?,
        )
    }))
}
fn identity(root: &Path, names: impl IntoIterator<Item = PathBuf>) -> Result<String> {
    let mut entries = BTreeMap::new();
    for name in names {
        if name == Path::new("flake.lock") {
            continue;
        }
        // A mutable parent symlink must not hide an edit from Git's index flags.
        for parent in name
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            let metadata = fs::symlink_metadata(root.join(parent))?;
            ensure!(metadata.is_dir(), "configuration parent is not a directory");
        }
        if let Some(value) = file_identity(&root.join(&name))? {
            entries.insert(
                name.to_str()
                    .context("non-UTF8 configuration path")?
                    .to_owned(),
                value,
            );
        }
    }
    fingerprint(&serde_json::to_value(entries)?)
}
pub fn frozen_identity(root: &Path) -> Result<String> {
    let mut names = Vec::new();
    tree::walk(root, Path::new(""), &mut |name, kind| {
        if !kind.is_dir() {
            names.push(name.to_owned());
        }
        Ok(true)
    })?;
    identity(root, names)
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub revision: String,
    pub configuration: String,
    pub lock: Option<FileIdentity>,
    pub eligible: bool,
    #[serde(rename = "remoteLock", skip_serializing_if = "Option::is_none")]
    pub remote_lock: Option<String>,
    #[serde(rename = "approvalBlocker", skip_serializing_if = "Option::is_none")]
    pub approval_blocker: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Verified {
    pub revision: String,
    #[serde(rename = "lockHash")]
    pub lock_hash: String,
}
pub struct Inspector<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
    pub root: &'a Path,
}
impl Inspector<'_> {
    async fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        Source {
            config: self.config,
            runner: self.runner,
        }
        .git_at(self.root, args)
        .await
    }
    pub async fn revision(&self) -> Result<String> {
        text(self.git(&["rev-parse", "--verify", "HEAD"]).await?)
    }
    async fn matches(&self, manifest: &Manifest) -> Result<bool> {
        if self.revision().await? != manifest.revision
            || !self
                .git(&[
                    "status",
                    "--porcelain=v1",
                    "--untracked-files=all",
                    "--",
                    ".",
                    ":(exclude)flake.lock",
                ])
                .await?
                .is_empty()
        {
            return Ok(false);
        }
        let names = self.git(&["ls-files", "--cached", "-z"]).await?;
        let names = names
            .split(|b| *b == 0)
            .filter(|n| !n.is_empty())
            .map(|name| Ok(PathBuf::from(std::str::from_utf8(name)?)))
            .collect::<Result<Vec<_>>>()?;
        Ok(identity(self.root, names)? == manifest.configuration
            && file_identity(&self.root.join("flake.lock"))? == manifest.lock)
    }
    pub async fn capture(&self, frozen: &Path, revision: String) -> Result<Manifest> {
        let mut manifest = Manifest {
            version: 1,
            revision,
            configuration: frozen_identity(frozen)?,
            lock: file_identity(&frozen.join("flake.lock"))?,
            eligible: false,
            remote_lock: None,
            approval_blocker: None,
        };
        manifest.eligible = self.matches(&manifest).await?;
        Ok(manifest)
    }
    pub async fn verify(&self, path: &Path) -> Result<Verified> {
        let manifest: Manifest = serde_json::from_slice(&read_regular(path)?)?;
        ensure!(
            manifest.version == 1 && manifest.eligible,
            "baseline not approved: {}",
            manifest
                .approval_blocker
                .as_deref()
                .unwrap_or("configuration was dirty or changed during capture")
        );
        ensure!(
            self.matches(&manifest).await?,
            "baseline not approved: sources changed during build"
        );
        let Some(FileIdentity::File(_, _, lock_hash)) = manifest.lock else {
            bail!("baseline not approved: missing regular configuration lock file");
        };
        Ok(Verified {
            revision: manifest.revision,
            lock_hash,
        })
    }
    async fn helper(&self, args: &[&std::ffi::OsStr]) -> Result<Value> {
        let output = self
            .runner
            .run(&self.config.local_build_helper, args)
            .await?;
        Ok(serde_json::from_slice(&output)?)
    }
    async fn remote_lock(&self, root: &Path, path: &Path) -> Result<Option<String>> {
        if crate::fs::optional_metadata(path)?.is_none() {
            return Ok(None);
        }
        let temporary = tempfile::tempdir()?;
        let lock = temporary.path().join("flake.lock");
        fs::write(&lock, read_regular(path)?)?;
        self.runner
            .run(
                &self.config.local_build_helper,
                &["prune-lock".as_ref(), root.as_os_str(), lock.as_os_str()],
            )
            .await?;
        Ok(Some(fingerprint(&serde_json::from_slice(&read_regular(
            &lock,
        )?)?)?))
    }
    pub async fn prepare(&self, destination: &Path, path: &Path) -> Result<Value> {
        let revision = self.revision().await?;
        let result = self
            .helper(&[
                "prepare".as_ref(),
                self.root.as_os_str(),
                destination.as_os_str(),
                "--capture-root".as_ref(),
            ])
            .await?;
        let original = destination.join(".approval-root");
        let frozen = destination.join("root");
        ensure!(
            result["originalRoot"] == json!(original)
                && result["flake"] == format!("path:{}", frozen.display()),
            "local-build did not return the captured configuration worktree"
        );
        let mut manifest = self.capture(&original, revision).await?;
        let remote = self
            .remote_lock(&original, &original.join("flake.lock"))
            .await?;
        if remote
            != self
                .remote_lock(&original, &frozen.join("flake.lock"))
                .await?
        {
            manifest.eligible = false;
            manifest.approval_blocker = Some("remote pins changed during snapshot resolution; update the remote lock and rebuild".into());
        }
        manifest.remote_lock = remote;
        write_json(path, &manifest, 0o644)?;
        Ok(result)
    }
}
/// Root approval re-enters this command after dropping privileges. Direct root
/// source inspection is forbidden; this command never acquires deployment locks.
pub async fn command(config: &Config, args: &[String]) -> Result<Value> {
    ensure!(
        !nix::unistd::geteuid().is_root(),
        "source inspection must run as the source user"
    );
    let [operation, root, rest @ ..] = args else {
        bail!("source requires operation and root");
    };
    let root = fs::canonicalize(root)?;
    let runner = Runner::new(config.runtime_path.as_str());
    let inspector = Inspector {
        config,
        runner: &runner,
        root: &root,
    };
    match (operation.as_str(), rest) {
        ("preflight", []) => {
            inspector
                .helper(&["preflight".as_ref(), root.as_os_str()])
                .await
        }
        ("verify", [manifest]) => Ok(serde_json::to_value(
            inspector.verify(Path::new(manifest)).await?,
        )?),
        ("prepare", [destination, manifest]) => {
            inspector
                .prepare(
                    &std::path::absolute(destination)?,
                    &std::path::absolute(manifest)?,
                )
                .await
        }
        _ => bail!("unknown source command or unexpected arguments"),
    }
}
