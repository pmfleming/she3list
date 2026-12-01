//! Unprivileged, v1-compatible identity captured from local-build's original root.
use crate::{
    config::Config,
    encoding::fingerprint,
    fs::{read_regular, write_json},
    process::Runner,
    source::Source,
    tree::{self, FileIdentity, file_identity},
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) fn identities(root: &Path, names: &[u8]) -> Result<BTreeMap<String, FileIdentity>> {
    let mut entries = BTreeMap::new();
    for name in names.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = std::str::from_utf8(name)?;
        let path = Path::new(name);
        if path == Path::new("flake.lock") {
            continue;
        }
        // A mutable parent symlink must not hide an edit from Git's index flags.
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            let metadata = fs::symlink_metadata(root.join(parent))?;
            ensure!(metadata.is_dir(), "configuration parent is not a directory");
        }
        if let Some(value) = file_identity(&root.join(path))? {
            entries.insert(name.to_owned(), value);
        }
    }
    Ok(entries)
}
fn identity(root: &Path, names: &[u8]) -> Result<String> {
    fingerprint(&serde_json::to_value(identities(root, names)?)?)
}
pub fn frozen_identity(root: &Path) -> Result<String> {
    fingerprint(&serde_json::to_value(tree::entries(root)?)?)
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, FileIdentity>>,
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
    /// One source command, as the source user.
    async fn dispatch(&self, operation: &str, rest: &[String]) -> Result<Value> {
        match (operation, rest) {
            ("preflight", []) => {
                let mut result = self
                    .helper(&["preflight".as_ref(), self.root.as_os_str()])
                    .await?;
                result["baseline"] = self.eligibility().await?;
                Ok(result)
            }
            ("archive", [destination]) => self.archive(Path::new(destination), None).await,
            ("archive", [destination, revision]) => {
                self.archive(Path::new(destination), Some(revision)).await
            }
            ("verify", [manifest]) => Ok(serde_json::to_value(
                self.verify(Path::new(manifest)).await?,
            )?),
            ("prepare", [destination, manifest]) => {
                self.prepare(
                    &std::path::absolute(destination)?,
                    &std::path::absolute(manifest)?,
                )
                .await
            }
            _ => bail!("unknown source command or unexpected arguments"),
        }
    }
    /// Copy the committed tree (HEAD or `revision`) and report its identity.
    async fn archive(&self, destination: &Path, revision: Option<&str>) -> Result<Value> {
        let mut source_config = self.config.clone();
        source_config.flake_directory = self.root.to_owned();
        let source = Source {
            config: &source_config,
            runner: self.runner,
        };
        let stage = match revision {
            Some(revision) => source.stage_revision(revision).await?,
            None => source.stage().await?,
        };
        tree::copy(&stage.path, destination)?;
        Ok(
            json!({"revision":stage.revision,"source_hash":stage.identity()?,"lock_hash":crate::fs::hash(&stage.lock()?)}),
        )
    }
    fn source(&self) -> Source<'_> {
        Source {
            config: self.config,
            runner: self.runner,
        }
    }
    async fn matches(&self, manifest: &Manifest) -> Result<bool> {
        if self.source().revision(self.root).await? != manifest.revision
            || !self.source().clean_at(self.root).await?
        {
            return Ok(false);
        }
        let names = self
            .source()
            .git_at(self.root, &["ls-files", "--cached", "-z"])
            .await?;
        Ok(identity(self.root, &names)? == manifest.configuration
            && file_identity(&self.root.join("flake.lock"))? == manifest.lock)
    }
    pub async fn capture(&self, frozen: &Path, revision: String) -> Result<Manifest> {
        let files = tree::entries(frozen)?;
        let mut manifest = Manifest {
            version: 1,
            revision,
            configuration: fingerprint(&serde_json::to_value(&files)?)?,
            lock: file_identity(&frozen.join("flake.lock"))?,
            eligible: false,
            remote_lock: None,
            approval_blocker: None,
            files: Some(files),
        };
        manifest.eligible = self.matches(&manifest).await?;
        if !manifest.eligible {
            let dirty = self.dirty().await?;
            manifest.approval_blocker = Some(if dirty.is_empty() {
                format!(
                    "{} changed during capture: {}",
                    self.root.display(),
                    self.differences(&manifest).await?
                )
            } else {
                format!(
                    "{} dirty at capture: {}",
                    self.root.display(),
                    dirty.join(", ")
                )
            });
        }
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
            "baseline not approved: sources changed during build: {}: {}",
            self.root.display(),
            self.differences(&manifest).await?
        );
        let Some(FileIdentity::File(_, _, lock_hash)) = manifest.lock else {
            bail!("baseline not approved: missing regular configuration lock file");
        };
        Ok(Verified {
            revision: manifest.revision,
            lock_hash,
        })
    }
    async fn dirty(&self) -> Result<Vec<String>> {
        let bytes = self
            .source()
            .git_at(
                self.root,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=all",
                    "--",
                    ".",
                    ":(exclude)flake.lock",
                ],
            )
            .await?;
        Ok(bytes
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| format!("{:?}", String::from_utf8_lossy(s)))
            .collect())
    }
    pub async fn eligibility(&self) -> Result<Value> {
        let dirty = self.dirty().await?;
        Ok(
            json!({"eligible":dirty.is_empty(), "repository":self.root, "blockers":dirty,
            "prediction":true, "policy":"Only configuration edits block approval; dirty sibling projects are allowed. Snapshot and final verification still required."}),
        )
    }
    async fn differences(&self, manifest: &Manifest) -> Result<String> {
        let mut changed = self.dirty().await?;
        if self.source().revision(self.root).await? != manifest.revision {
            changed.push("HEAD revision changed".into());
        }
        if file_identity(&self.root.join("flake.lock"))? != manifest.lock {
            changed.push("flake.lock changed".into());
        }
        if let Some(before) = &manifest.files {
            let names = self
                .source()
                .git_at(self.root, &["ls-files", "--cached", "-z"])
                .await?;
            let after = identities(self.root, &names)?;
            for name in before
                .keys()
                .chain(after.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                if before.get(name) != after.get(name) {
                    changed.push(format!("{name:?} content/type/mode changed"));
                }
            }
        }
        if changed.is_empty() {
            changed.push(
                "configuration identity changed (legacy manifest has no file details)".into(),
            );
        }
        Ok(changed.join(", "))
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
        let revision = self.source().revision(self.root).await?;
        let mut result = self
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
        let mut sources = BTreeMap::new();
        if let Some(captured) = result["sources"].as_object() {
            for (repo, directory) in captured {
                let directory = Path::new(
                    directory
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("invalid captured source"))?,
                );
                sources.insert(repo.clone(), tree::entries(directory)?);
            }
        }
        sources.insert(
            self.root.to_string_lossy().into_owned(),
            tree::entries(&original)?,
        );
        result["sourceManifest"] =
            json!({"schema_version":1,"sources":sources,"remote_lock":manifest.remote_lock});
        write_json(
            &frozen.join(".update-sources.json"),
            &result["sourceManifest"],
            0o644,
        )?;
        result["baseline"] =
            json!({"eligible":manifest.eligible,"reason":manifest.approval_blocker});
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
    let mut runner = config.runner();
    // Source helpers themselves spawn process groups. Drain those groups before
    // the privileged parent's two-second TERM grace expires.
    runner.grace = std::time::Duration::from_millis(500);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let inspector = Inspector {
        config,
        runner: &runner,
        root: &root,
    };
    let operation = inspector.dispatch(operation, rest);
    tokio::pin!(operation);
    let cancelled = async {
        tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {} }
        runner
            .cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    };
    tokio::select! { result = &mut operation => result, _ = cancelled => operation.await }
}
