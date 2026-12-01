//! System lane: baseline approval by a sudo-authorized rebuild, the owner's
//! Update (see `update`), and recovery of interrupted transactions. The
//! scheduled discover/quarantine/build/stage lane and its input queue are
//! retired: background work only checks (`pending`).
use crate::{
    config::Config,
    fs::{hash, lock, remove},
    job::{Job, Phase, Status},
    process::Runner,
    source::{Source, Stage, as_user},
    transaction::{self, Transaction},
};
use anyhow::{Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Artifacts of the retired scheduled lane, removed on the next system job.
const LEGACY: &[&str] = &[
    "ready.json",
    "ready-flake.lock",
    "ready-revision",
    "ready-base-hash",
    "ready-created-at",
    "auto-apply",
    "system",
    "queue.json",
    "queued-flake.lock",
    "queued-base-flake.lock",
    "queued-revision",
    "first-seen",
];

pub struct System<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
    pub status: &'a mut Status,
}
impl System<'_> {
    pub(crate) fn delayed(&self) -> PathBuf {
        self.config.state_directory.join("delayed")
    }
    pub(crate) fn source(&self) -> Source<'_> {
        Source {
            config: self.config,
            runner: self.runner,
        }
    }
    fn clear(&self, names: &[&str]) -> Result<()> {
        for name in names {
            remove(&self.delayed().join(name))?;
        }
        Ok(())
    }
    fn invalidate_readiness(&self) -> Result<()> {
        crate::readiness::publish(&self.delayed(), None)?;
        Ok(())
    }
    /// Readers must see not-ready before any candidate artifact is retired.
    fn retire_legacy(&self) -> Result<()> {
        self.invalidate_readiness()?;
        self.clear(LEGACY)
    }

    /// System effects own their deployment/state locks. Approval's caller already
    /// holds the deployment lock, so it must never attempt to acquire it again.
    pub async fn execute(&mut self, job: &Job) -> Result<i32> {
        let _deployment = if matches!(job, Job::Approve(..)) {
            None
        } else {
            let Some(held) = lock(&self.config.deployment_lock, false)? else {
                // The owner asked for this: say why nothing happened.
                ensure!(
                    !matches!(job, Job::Update(_) | Job::Recover),
                    "A rebuild or another update holds the deployment lock; try again when it finishes"
                );
                self.status.phase(Phase::Skipped)?;
                return Ok(0);
            };
            Some(held)
        };
        let Some(_state) = lock(&self.config.state_directory.join("update.lock"), true)? else {
            eprintln!("Another NixOS update operation is running");
            self.status.phase(Phase::Skipped)?;
            return Ok(job.collision_code());
        };
        self.run(job).await?;
        Ok(0)
    }
    async fn run(&mut self, job: &Job) -> Result<()> {
        crate::fs::private_directory(&self.delayed())?;
        // Never guess a legacy journal's missing identity/preimage.
        ensure!(
            !self
                .config
                .state_directory
                .join("apply-transaction")
                .exists(),
            "legacy transaction present; recover with the previous worker before migration"
        );
        // Older workers never published the public projection. Do not infer
        // ready from legacy fragments while migrating; a check revalidates it.
        if crate::fs::optional_metadata(&self.delayed().join(shelllist_update_status::FILE_NAME))?
            .is_none()
        {
            self.invalidate_readiness()?;
        }
        if *job == Job::Recover {
            self.status.phase(Phase::Recovering)?;
        }
        crate::rollback::recover(self.config, self.runner).await?;
        if let Job::Approve(manifest, deployed) = job {
            self.invalidate_readiness()?;
            return self.approve(manifest, deployed.as_deref()).await;
        }
        // A stop during one recovery must not start another: the journal stays.
        self.runner.check_cancelled()?;
        if Transaction::path(self.config).exists() {
            self.status.phase(Phase::Recovering)?;
            transaction::recover(self.config, self.runner).await?;
        }
        self.retire_legacy()?;
        match job {
            Job::Update(plan) => crate::update::run(self, plan).await,
            // Both journals were recovered above, under both locks.
            Job::Recover => Ok(()),
            _ => bail!("not a system operation"),
        }
    }
    async fn approve(&mut self, manifest: &Path, deployed: Option<&Path>) -> Result<()> {
        ensure!(
            !Transaction::path(self.config).exists(),
            "recover pending transaction before approving another baseline"
        );
        self.status.phase(Phase::Verifying)?;
        let identity = self.verify_manifest(manifest).await?;
        ensure!(
            self.source().clean_except_lock().await?,
            "configuration has unapproved edits"
        );
        let stage = self.source().stage().await?;
        ensure!(
            identity.revision == stage.revision,
            "source changed during approval"
        );
        let lock = stage.lock()?;
        ensure!(
            identity.lock_hash == hash(&lock),
            "lock changed during approval"
        );
        ensure!(
            stage.matches_live(&self.config.flake_directory)?,
            "live source differs from the committed snapshot"
        );
        let system = fs::canonicalize(&self.config.active_system)?;
        ensure!(
            transaction::is_switchable(&system),
            "active system is not switchable"
        );
        self.runner.check_cancelled()?;
        let source_hash = stage.identity()?;
        let mut approval = transaction::approval(stage.revision, system, &lock, source_hash);
        if let Some(path) = deployed {
            let bytes = deployed_lock(path, &approval.source_hash)?;
            approval.deployed_lock =
                Some(crate::deployed::record(self.config, self.runner, &bytes, &lock).await?);
        }
        transaction::write_approval(self.config, &approval)?;
        self.retire_legacy()?;
        self.status.phase(Phase::Approved)
    }
    /// The manifest's verified source identity. As root, the installed
    /// executable re-enters as the source user, never a helper selected by
    /// the caller or a mutable checkout.
    async fn verify_manifest(&self, manifest: &Path) -> Result<crate::manifest::Verified> {
        if !nix::unistd::geteuid().is_root() {
            return crate::manifest::Inspector {
                config: self.config,
                runner: self.runner,
                root: &self.config.flake_directory,
            }
            .verify(manifest)
            .await;
        }
        let output = as_user(
            self.runner,
            self.config,
            std::env::current_exe()?,
            &[
                "source".as_ref(),
                "verify".as_ref(),
                self.config.flake_directory.as_os_str(),
                manifest.as_os_str(),
            ],
        )
        .await?;
        Ok(serde_json::from_slice(&output)?)
    }
    /// The configured host's system, never re-locking the frozen lock.
    pub(crate) async fn build_system(
        &self,
        stage: &Stage,
        options: &[&std::ffi::OsStr],
    ) -> Result<Vec<u8>> {
        let target = format!(
            "path:{}#nixosConfigurations.{}.config.system.build.toplevel",
            stage.path.display(),
            self.config.host_name
        );
        let preflight = format!("path:{}#rebuildPreflight", stage.path.display());
        let mut args = vec![
            "build".as_ref(),
            "--no-update-lock-file".as_ref(),
            "--no-accept-flake-config".as_ref(),
            "--option".as_ref(),
            "pure-eval".as_ref(),
            "true".as_ref(),
            preflight.as_ref(),
            target.as_ref(),
        ];
        args.extend_from_slice(options);
        self.runner.run("nix", &args).await
    }
}

/// A rebuild's deployed lock, once its snapshot is proven to be the approved
/// source. As root it must be the immutable store snapshot's own lock.
fn deployed_lock(path: &Path, source_hash: &str) -> Result<Vec<u8>> {
    let root = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Deployed lock has no source directory"))?;
    if nix::unistd::geteuid().is_root() {
        ensure!(
            root.parent() == Some(Path::new("/nix/store"))
                && path.file_name().is_some_and(|name| name == "flake.lock")
                && fs::canonicalize(path)? == path,
            "The deployed lock must be in the immutable rebuild snapshot"
        );
    }
    let mut entries = crate::tree::entries(root)?;
    entries.remove(crate::package_plan::SNAPSHOT_FILE);
    entries.remove(".update-sources.json");
    ensure!(
        hash(&serde_json::to_vec(&entries)?) == source_hash,
        "The deployed source snapshot differs from the approved configuration"
    );
    crate::fs::read_bounded(path, 4 * 1024 * 1024, "deployed lock too large")
}
