//! System lane: baseline approval by a sudo-authorized rebuild, the owner's
//! Update (see `update`), and recovery of interrupted transactions. The
//! scheduled discover/quarantine/build/stage lane and its input queue are
//! retired: background work only checks (`pending`).
use crate::{
    config::Config,
    fs::{file_hash, hash, lock, remove},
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
                // The owner asked for this update: say why nothing happened.
                ensure!(
                    !matches!(job, Job::Update(_)),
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
        crate::rollback::recover(self.config, self.runner).await?;
        if let Job::Approve(manifest, deployed) = job {
            self.invalidate_readiness()?;
            return self.approve(manifest, deployed.as_deref()).await;
        }
        self.recover().await?;
        self.retire_legacy()?;
        match job {
            Job::Update(plan) => crate::update::run(self, plan).await,
            _ => bail!("not a system operation"),
        }
    }
    async fn approve(&mut self, manifest: &Path, deployed: Option<&Path>) -> Result<()> {
        ensure!(
            !Transaction::path(self.config).exists(),
            "recover pending transaction before approving another baseline"
        );
        self.status.phase(Phase::Verifying)?;
        let identity = if nix::unistd::geteuid().is_root() {
            // Re-enter the installed executable as the source user, not a helper
            // selected by the caller or mutable checkout.
            serde_json::from_slice::<crate::manifest::Verified>(
                &as_user(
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
                .await?,
            )?
        } else {
            crate::manifest::Inspector {
                config: self.config,
                runner: self.runner,
                root: &self.config.flake_directory,
            }
            .verify(manifest)
            .await?
        };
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
            // Recorded only inside the sudo-authorized rebuild that deployed it.
            // Without it the approval stands; only the Update button is unavailable.
            let recorded = async {
                let bytes =
                    crate::fs::read_bounded(path, 4 * 1024 * 1024, "deployed lock too large")?;
                crate::deployed::record(self.config, self.runner, &bytes, &lock).await
            };
            match recorded.await {
                Ok(hash) => approval.deployed_lock = Some(hash),
                Err(error) => {
                    eprintln!("Deployed sources not recorded; Update needs a rebuild: {error:#}")
                }
            }
        }
        transaction::write_approval(self.config, &approval)?;
        self.retire_legacy()?;
        self.status.phase(Phase::Approved)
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
        let mut args = vec![
            "build".as_ref(),
            "--no-update-lock-file".as_ref(),
            "--no-accept-flake-config".as_ref(),
            "--option".as_ref(),
            "pure-eval".as_ref(),
            "true".as_ref(),
            target.as_ref(),
        ];
        args.extend_from_slice(options);
        self.runner.run("nix", &args).await
    }
    fn finish(&self) -> Result<()> {
        self.retire_legacy()?;
        remove(&Transaction::path(self.config))
    }
    async fn recover(&mut self) -> Result<()> {
        let Some(mut tx) = Transaction::load(self.config)? else {
            return Ok(());
        };
        self.invalidate_readiness()?;
        self.status.phase(Phase::Recovering)?;
        if tx.phase == transaction::Phase::Committed {
            return self.finish();
        }
        if tx.phase == transaction::Phase::BootStaged
            && fs::canonicalize(&self.config.active_system)? == tx.candidate.system
            && file_hash(&self.config.flake_directory.join("flake.lock"))? == tx.candidate.lock_hash
        {
            tx.publish(self.config)?;
            self.finish()
        } else {
            tx.rollback(self.config, self.runner).await
        }
    }
}
