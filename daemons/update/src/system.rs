use crate::{
    config::Config,
    fs::{atomic_write, file_hash, hash, lock, read_json, remove, write_json},
    job::{Job, Phase, Status, now, timestamp},
    process::Runner,
    source::{MANAGED, Source, Stage, as_user, locks_match, text},
    transaction::{self, Transaction},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Queue {
    revision: String,
    lock: Vec<u8>,
    base: Vec<u8>,
    first_seen: u64,
}
impl Queue {
    fn matured(&self, delay: u64) -> bool {
        now()
            .checked_sub(self.first_seen)
            .is_some_and(|age| age >= delay)
    }
}
#[derive(Serialize, Deserialize)]
struct Ready {
    #[serde(default)]
    packages: Option<crate::package_plan::Plan>,
    revision: String,
    source_hash: String,
    lock: Vec<u8>,
    base_hash: String,
    created_at: u64,
    auto_apply: bool,
}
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
    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        read_json(&self.delayed().join(name))
    }
    fn write(&self, name: &str, value: &impl Serialize) -> Result<()> {
        write_json(&self.delayed().join(name), value, 0o644)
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
    fn clear_ready(&self) -> Result<()> {
        // Readers must see not-ready before any candidate artifact is retired.
        self.invalidate_readiness()?;
        self.clear(&[
            "ready.json",
            "ready-flake.lock",
            "ready-revision",
            "ready-base-hash",
            "ready-created-at",
            "auto-apply",
            "system",
        ])
    }
    fn clear_queue(&self) -> Result<()> {
        self.clear(&[
            "queue.json",
            "queued-flake.lock",
            "queued-base-flake.lock",
            "queued-revision",
            "first-seen",
        ])
    }
    fn write_field(&self, name: &str, bytes: impl AsRef<[u8]>) -> Result<()> {
        atomic_write(&self.delayed().join(name), bytes.as_ref(), 0o644)
    }
    fn save_ready(&self, ready: &Ready) -> Result<()> {
        self.invalidate_readiness()?;
        self.write_field("ready-flake.lock", &ready.lock)?;
        self.write_field("ready-revision", format!("{}\n", ready.revision))?;
        self.write_field("ready-base-hash", format!("{}\n", ready.base_hash))?;
        self.write_field("ready-created-at", format!("{}\n", ready.created_at))?;
        if ready.auto_apply {
            self.write_field("auto-apply", b"auto\n")?;
        } else {
            self.clear(&["auto-apply"])?;
        }
        self.write("ready.json", ready)?;
        crate::readiness::publish(
            &self.delayed(),
            Some(shelllist_update_status::Candidate {
                revision: ready.revision.clone(),
                source_hash: ready.source_hash.clone(),
                lock_hash: hash(&ready.lock),
                base_hash: ready.base_hash.clone(),
                created_at: ready.created_at,
                auto_apply: ready.auto_apply,
                system: fs::canonicalize(self.delayed().join("system"))?,
            }),
        )?;
        Ok(())
    }
    fn save_queue(&self, queue: &Queue) -> Result<()> {
        self.write_field("queued-flake.lock", &queue.lock)?;
        self.write_field("queued-base-flake.lock", &queue.base)?;
        self.write_field("queued-revision", format!("{}\n", queue.revision))?;
        self.write_field("first-seen", format!("{}\n", queue.first_seen))?;
        self.write("queue.json", queue)
    }
    fn record_check(&self) -> Result<()> {
        self.write_field("last-check", format!("{}\n", now()))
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
        match job {
            Job::Check(auto) => self.check(*auto).await,
            Job::Apply => self.apply(false).await,
            Job::Run => self.run_delayed().await,
            Job::CatchUp => {
                let last = timestamp(&self.delayed().join("last-check"))?;
                if !crate::job::recent(last, now(), self.config.check_seconds) {
                    self.run_delayed().await
                } else {
                    self.status.phase(Phase::Skipped)
                }
            }
            Job::Update(plan) => crate::update::run(self, plan).await,
            _ => bail!("not a system operation"),
        }
    }
    async fn run_delayed(&mut self) -> Result<()> {
        self.check(true).await?;
        // Preserve blocked/queued/current when there is no ready candidate.
        if self.read::<Ready>("ready.json")?.is_some() {
            self.apply(true).await?;
        }
        Ok(())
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
        self.clear_ready()?;
        self.status.phase(Phase::Approved)
    }
    async fn baseline(&self) -> Result<Option<Stage>> {
        let Some(mut approved) = transaction::read_approval(self.config)? else {
            return Ok(None);
        };
        if fs::canonicalize(&self.config.active_system)? != approved.system
            || !self.source().clean_except_lock().await?
        {
            return Ok(None);
        }
        let stage = self.source().stage().await?;
        if stage.identity()? != approved.source_hash
            || !stage.matches_live(&self.config.flake_directory)?
        {
            return Ok(None);
        }
        let live_hash = hash(&stage.lock()?);
        if live_hash != approved.lock_hash {
            return Ok(None);
        }
        if stage.revision != approved.revision {
            // Only a lock-only commit of the already-installed lock is eligible.
            if hash(
                &self
                    .source()
                    .git(&["show", &format!("{}:flake.lock", stage.revision)])
                    .await?,
            ) != live_hash
            {
                return Ok(None);
            }
            approved.revision = stage.revision.clone();
            transaction::write_approval(self.config, &approved)?;
        }
        Ok(Some(stage))
    }
    async fn update_lock(&self, stage: &Stage, inputs: &[&str]) -> Result<Vec<u8>> {
        let output = stage.temporary.path().join("candidate.lock");
        let flake = format!("path:{}", stage.path.display());
        let mut command: Vec<&std::ffi::OsStr> = vec!["flake".as_ref(), "update".as_ref()];
        command.extend(inputs.iter().map(std::ffi::OsStr::new));
        command.extend([
            "--flake".as_ref(),
            flake.as_ref(),
            "--output-lock-file".as_ref(),
            output.as_os_str(),
        ]);
        self.runner.run("nix", &command).await?;
        self.source().prune(stage, &fs::read(output)?).await
    }
    async fn seed(&mut self, mut stage: Stage) -> Result<()> {
        let base = stage.lock()?;
        let lock: Value = serde_json::from_slice(&base)?;
        let root = lock["root"].as_str().context("missing lock root")?;
        let inputs: Vec<&str> = lock["nodes"][root]["inputs"]
            .as_object()
            .context("missing root inputs")?
            .keys()
            .filter(|name| name.as_str() != MANAGED && !self.config.manual_inputs.contains(name))
            .map(String::as_str)
            .collect();
        if inputs.is_empty() {
            self.clear_queue()?;
            return self.status.phase(Phase::Current);
        }
        self.source().prepare(&mut stage).await?;
        let candidate = self.update_lock(&stage, &inputs).await?;
        if lock == serde_json::from_slice::<Value>(&candidate)? {
            self.clear_queue()?;
            return self.status.phase(Phase::Current);
        }
        self.save_queue(&Queue {
            revision: stage.revision,
            lock: candidate,
            base,
            first_seen: now(),
        })?;
        self.status.phase(Phase::Queued)
    }
    fn retain_ready(&self, revision: &str, base_hash: &str, auto: bool) -> Result<bool> {
        if let Some(mut ready) = self.read::<Ready>("ready.json")?
            && ready.revision == revision
            && ready.base_hash == base_hash
            && self.delayed().join("system").exists()
        {
            ready.auto_apply |= auto;
            self.save_ready(&ready)?;
            return Ok(true);
        }
        self.clear_ready()?;
        Ok(false)
    }
    async fn check(&mut self, auto: bool) -> Result<()> {
        if !self.config.package_registry.packages.is_empty() {
            return self.check_packages(auto).await;
        }
        self.invalidate_readiness()?;
        self.status.phase(Phase::Checking)?;
        let Some(mut stage) = self.baseline().await? else {
            return self.status.phase(Phase::Blocked);
        };
        let live = stage.lock()?;
        let base_hash = hash(&live);
        if self.retain_ready(&stage.revision, &base_hash, auto)? {
            self.record_check()?;
            return self.status.phase(Phase::Ready);
        }
        let queue = self.read::<Queue>("queue.json")?;
        let Some(mut queue) = queue.filter(|q| locks_match(&q.base, &live)) else {
            self.clear_queue()?;
            self.seed(stage).await?;
            return self.record_check();
        };
        if queue.revision != stage.revision {
            queue.revision = stage.revision.clone();
            self.save_queue(&queue)?;
        }
        if !queue.matured(self.config.delay_seconds) {
            self.record_check()?;
            return self.status.phase(Phase::Queued);
        }
        let source_hash = stage.identity()?;
        let candidate = self.build(&mut stage, &queue.lock, None).await?;
        self.save_ready(&Ready {
            packages: None,
            revision: stage.revision,
            source_hash,
            lock: candidate,
            base_hash,
            created_at: now(),
            auto_apply: auto,
        })?;
        self.record_check()?;
        self.status.phase(Phase::Ready)
    }
    async fn check_packages(&mut self, auto: bool) -> Result<()> {
        self.invalidate_readiness()?;
        self.status.phase(Phase::Checking)?;
        let ledger = crate::availability::discover(self.config, self.runner).await?;
        ensure!(
            ledger.errors.is_empty(),
            "package discovery failed: {:?}",
            ledger.errors
        );
        let Some(mut stage) = self.baseline().await? else {
            return self.status.phase(Phase::Blocked);
        };
        let live = stage.lock()?;
        let mut queue = self.read::<Queue>("queue.json")?;
        if queue.as_ref().is_none_or(|q| !locks_match(&q.base, &live)) {
            self.seed(stage).await?;
            stage = self
                .baseline()
                .await?
                .context("baseline changed during discovery")?;
            queue = self.read::<Queue>("queue.json")?;
        }
        let matured = queue
            .as_ref()
            .filter(|q| q.matured(self.config.delay_seconds));
        let plan = crate::package_plan::make(self.config, now())?;
        if matured.is_none() && crate::package_plan::same_installed(self.config, &plan) {
            self.clear_ready()?;
            self.record_check()?;
            return self.status.phase(if queue.is_some() {
                Phase::Queued
            } else {
                Phase::Current
            });
        }
        let source_hash = stage.identity()?;
        let lock = matured.map_or(live.as_slice(), |q| q.lock.as_slice());
        let candidate = self.build(&mut stage, lock, Some(&plan)).await?;
        self.save_ready(&Ready {
            packages: Some(plan),
            revision: stage.revision,
            source_hash,
            lock: candidate,
            base_hash: hash(&live),
            created_at: now(),
            auto_apply: auto,
        })?;
        self.record_check()?;
        self.status.phase(Phase::Ready)
    }
    /// Package selections are re-verified against durable evidence before each build.
    fn stage_packages(&self, stage: &Stage, plan: &crate::package_plan::Plan) -> Result<()> {
        crate::package_plan::verify(self.config, plan, now())?;
        crate::package_plan::inject(&stage.path, plan)?;
        write_json(
            &stage.path.join(".update-sources.json"),
            &stage.local_sources,
            0o644,
        )
    }
    async fn build(
        &mut self,
        stage: &mut Stage,
        queued_lock: &[u8],
        packages: Option<&crate::package_plan::Plan>,
    ) -> Result<Vec<u8>> {
        stage.replace_lock(queued_lock)?;
        self.source().prepare(stage).await?;
        let candidate = self.update_lock(stage, &[MANAGED]).await?;
        stage.replace_lock(&candidate)?;
        self.source().prepare(stage).await?;
        self.clear_ready()?;
        if let Some(plan) = packages {
            self.stage_packages(stage, plan)?;
        }
        self.status.phase(Phase::Building)?;
        let flake = format!("path:{}", stage.path.display());
        self.runner
            .run("nix", &["flake", "check", &flake, "--no-update-lock-file"])
            .await?;
        self.build_system(
            stage,
            &[
                "--out-link".as_ref(),
                self.delayed().join("system").as_os_str(),
            ],
        )
        .await?;
        Ok(candidate)
    }
    // Discovery builds and independent verification must use the same target
    // and frozen-lock policy; only output/root handling differs.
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
            target.as_ref(),
        ];
        args.extend_from_slice(options);
        self.runner.run("nix", &args).await
    }
    async fn matches(&self, ready: &Ready) -> Result<Option<Stage>> {
        Ok(self.baseline().await?.filter(|stage| {
            stage.revision == ready.revision
                && stage.lock().is_ok_and(|b| hash(&b) == ready.base_hash)
        }))
    }
    async fn verify(&self, ready: &Ready, stage: &mut Stage) -> Result<PathBuf> {
        ensure!(
            stage.identity()? == ready.source_hash,
            "ready source identity changed"
        );
        stage.replace_lock(&ready.lock)?;
        self.source().prepare(stage).await?;
        if let Some(plan) = &ready.packages {
            self.stage_packages(stage, plan)?;
        }
        let output = match self
            .build_system(stage, &["--no-link".as_ref(), "--print-out-paths".as_ref()])
            .await
        {
            Ok(bytes) => text(bytes)?,
            Err(e) => {
                self.clear_ready()?;
                return Err(e);
            }
        };
        ensure!(
            output.lines().count() == 1 && Path::new(&output).is_absolute(),
            "verification must return exactly one absolute system path"
        );
        let expected = fs::canonicalize(&output)?;
        if fs::canonicalize(self.delayed().join("system"))? != expected
            || !transaction::is_switchable(&expected)
        {
            self.clear_ready()?;
            bail!("saved candidate differs from verified system");
        }
        Ok(expected)
    }
    async fn apply(&mut self, auto: bool) -> Result<()> {
        // Verification, staging, or a crash must not leave an actionable public
        // ready flag. Only private state and independent verification authorize apply.
        self.invalidate_readiness()?;
        let Some(ready) = self.read::<Ready>("ready.json")? else {
            return self.status.phase(Phase::Skipped);
        };
        if auto && !ready.auto_apply {
            return self.status.phase(Phase::Blocked);
        }
        let Some(mut stage) = self.matches(&ready).await? else {
            return self.status.phase(Phase::Blocked);
        };
        self.status.phase(Phase::Verifying)?;
        let expected = self.verify(&ready, &mut stage).await?;
        if self.matches(&ready).await?.is_none() {
            return self.status.phase(Phase::Blocked);
        }
        self.runner.check_cancelled()?;
        self.status.phase(Phase::Staging)?;
        let mut tx = Transaction::begin(
            self.config,
            transaction::approval(ready.revision, expected, &ready.lock, ready.source_hash),
        )?;
        if let Err(error) = tx.stage(self.config, self.runner, &ready.lock).await {
            // Failed rename/fsync can leave either phase durable; reload it.
            let durable = Transaction::load(self.config)?.context("transaction disappeared")?;
            if durable.phase != transaction::Phase::Committed {
                self.status.phase(Phase::Recovering).ok();
                durable
                    .rollback(self.config, self.runner)
                    .await
                    .context("rollback failed; persistent transaction retained")?;
            }
            return Err(error);
        }
        self.finish()?;
        if let Ok(system) = fs::canonicalize(&self.config.system_profile)
            && let Err(error) = crate::generations::capture(self.config, self.runner, &system).await
        {
            eprintln!("Generation dependency inventory unavailable: {error:#}");
        }
        self.status.phase(Phase::Staged)
    }
    fn finish(&self) -> Result<()> {
        self.clear_ready()?;
        self.clear_queue()?;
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
