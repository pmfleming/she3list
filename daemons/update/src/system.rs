use crate::{
    ai::{MANAGED, locks_match, timestamp},
    config::Config,
    fs::{atomic_write, optional, remove},
    graph,
    job::{Job, Phase, Status, now},
    process::Runner,
    source::{Source, Stage, args, as_user, file_hash, hash, text},
    transaction::{self, Transaction},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
struct Queue {
    revision: String,
    lock: Vec<u8>,
    base: Vec<u8>,
    first_seen: u64,
}
#[derive(Clone, Serialize, Deserialize)]
struct Ready {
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
    fn delayed(&self) -> PathBuf {
        self.config.state_directory.join("delayed")
    }
    fn source(&self) -> Source<'_> {
        Source {
            config: self.config,
            runner: self.runner,
        }
    }
    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        optional(&self.delayed().join(name))?
            .map(|b| Ok(serde_json::from_slice(&b)?))
            .transpose()
    }
    fn write<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        atomic_write(
            &self.delayed().join(name),
            &serde_json::to_vec(value)?,
            0o644,
        )
    }
    fn clear_ready(&self) -> Result<()> {
        for name in [
            "ready.json",
            "ready-flake.lock",
            "ready-revision",
            "ready-base-hash",
            "ready-created-at",
            "auto-apply",
            "system",
        ] {
            remove(&self.delayed().join(name))?;
        }
        Ok(())
    }
    fn clear_queue(&self) -> Result<()> {
        for name in [
            "queue.json",
            "queued-flake.lock",
            "queued-base-flake.lock",
            "queued-revision",
            "first-seen",
        ] {
            remove(&self.delayed().join(name))?;
        }
        Ok(())
    }
    fn save_ready(&self, ready: &Ready) -> Result<()> {
        for (name, data) in [
            ("ready-flake.lock", ready.lock.clone()),
            (
                "ready-revision",
                format!("{}\n", ready.revision).into_bytes(),
            ),
            (
                "ready-base-hash",
                format!("{}\n", ready.base_hash).into_bytes(),
            ),
            (
                "ready-created-at",
                format!("{}\n", ready.created_at).into_bytes(),
            ),
        ] {
            atomic_write(&self.delayed().join(name), &data, 0o644)?;
        }
        if ready.auto_apply {
            atomic_write(&self.delayed().join("auto-apply"), b"auto\n", 0o644)?;
        } else {
            remove(&self.delayed().join("auto-apply"))?;
        }
        self.write("ready.json", ready)
    }
    fn save_queue(&self, queue: &Queue) -> Result<()> {
        for (name, data) in [
            ("queued-flake.lock", queue.lock.clone()),
            ("queued-base-flake.lock", queue.base.clone()),
            (
                "queued-revision",
                format!("{}\n", queue.revision).into_bytes(),
            ),
            ("first-seen", format!("{}\n", queue.first_seen).into_bytes()),
        ] {
            atomic_write(&self.delayed().join(name), &data, 0o644)?;
        }
        self.write("queue.json", queue)
    }
    fn record_check(&self) -> Result<()> {
        atomic_write(
            &self.delayed().join("last-check"),
            format!("{}\n", now()).as_bytes(),
            0o644,
        )
    }
    pub async fn execute(&mut self, job: &Job) -> Result<()> {
        crate::fs::private_directory(&self.delayed())?;
        // Legacy transactions cannot establish a verified revision or complete
        // approval preimage. Never guess: recover them with the previous worker.
        ensure!(
            !self
                .config
                .state_directory
                .join("apply-transaction")
                .exists(),
            "legacy transaction present; recover with the previous worker before migration"
        );
        if let Job::Approve(manifest) = job {
            return self.approve(manifest).await;
        }
        self.recover().await?;
        match job {
            Job::Check(auto) => self.check(*auto).await,
            Job::Apply => self.apply(false).await,
            Job::Run => self.run_delayed().await,
            Job::CatchUp => {
                let last = timestamp(&self.delayed().join("last-check"))?;
                if last == 0 || last > now() || now() - last >= self.config.check_seconds {
                    self.run_delayed().await
                } else {
                    self.status.phase(Phase::Skipped)
                }
            }
            _ => bail!("not a system operation"),
        }
    }
    async fn run_delayed(&mut self) -> Result<()> {
        self.check(true).await?;
        // Preserve blocked/queued/current instead of replacing it with skipped
        // merely because there is no ready candidate to apply.
        if self.read::<Ready>("ready.json")?.is_some() {
            self.apply(true).await?;
        }
        Ok(())
    }
    async fn approve(&mut self, manifest: &Path) -> Result<()> {
        ensure!(
            !Transaction::path(self.config).exists(),
            "recover pending transaction before approving another baseline"
        );
        self.status.phase(Phase::Verifying)?;
        let identity: Value = serde_json::from_slice(
            &as_user(
                self.runner,
                self.config,
                "python3",
                &args(&[
                    "-I".as_ref(),
                    self.config.source_state_helper.as_os_str(),
                    "verify".as_ref(),
                    self.config.flake_directory.as_os_str(),
                    manifest.as_os_str(),
                ]),
            )
            .await?,
        )?;
        ensure!(
            self.source().clean_except_lock().await?,
            "configuration has unapproved edits"
        );
        let stage = self.source().stage().await?;
        ensure!(
            identity["revision"].as_str() == Some(&stage.revision),
            "source changed during approval"
        );
        let lock = fs::read(stage.path.join("flake.lock"))?;
        ensure!(
            identity["lockHash"].as_str() == Some(&hash(&lock)),
            "lock changed during approval"
        );
        ensure!(
            live_matches(self.config, &stage.path)?,
            "live source differs from the committed snapshot"
        );
        let system = fs::canonicalize(&self.config.active_system)?;
        ensure!(
            transaction::is_switchable(&system),
            "active system is not switchable"
        );
        self.runner.check_cancelled()?;
        transaction::write_approval(
            self.config,
            &transaction::approval(
                stage.revision,
                system,
                &lock,
                graph::tree_identity(&stage.path)?,
            ),
        )?;
        self.clear_ready()?;
        self.clear_queue()?;
        self.status.phase(Phase::Approved)
    }
    async fn baseline(&self) -> Result<Option<Stage>> {
        let Some(mut approved) = transaction::read_approval(self.config)? else {
            return Ok(None);
        };
        if fs::canonicalize(&self.config.active_system)? != approved.system {
            return Ok(None);
        }
        if !self.source().clean_except_lock().await? {
            return Ok(None);
        }
        let stage = self.source().stage().await?;
        if graph::tree_identity(&stage.path)? != approved.source_hash
            || !live_matches(self.config, &stage.path)?
        {
            return Ok(None);
        }
        let live_hash = file_hash(&stage.path.join("flake.lock"))?;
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
    async fn update_lock(&self, stage: &Stage, inputs: &[String]) -> Result<Vec<u8>> {
        let output = stage.temporary.path().join("candidate.lock");
        let mut command: Vec<std::ffi::OsString> = vec!["flake".into(), "update".into()];
        command.extend(inputs.iter().map(Into::into));
        command.extend([
            "--flake".into(),
            format!("path:{}", stage.path.display()).into(),
            "--output-lock-file".into(),
            output.as_os_str().into(),
        ]);
        self.runner.run("nix", &command).await?;
        graph::prune(self.config, self.runner, stage, &fs::read(output)?).await
    }
    async fn seed(&mut self, mut stage: Stage) -> Result<()> {
        let base = fs::read(stage.path.join("flake.lock"))?;
        let lock: Value = serde_json::from_slice(&base)?;
        let root = lock["root"].as_str().context("missing lock root")?;
        let inputs: Vec<String> = lock["nodes"][root]["inputs"]
            .as_object()
            .context("missing root inputs")?
            .keys()
            .filter(|name| name.as_str() != MANAGED && !self.config.manual_inputs.contains(name))
            .cloned()
            .collect();
        if inputs.is_empty() {
            self.clear_queue()?;
            return self.status.phase(Phase::Current);
        }
        graph::prepare(self.config, self.runner, &mut stage).await?;
        let candidate = self.update_lock(&stage, &inputs).await?;
        if serde_json::from_slice::<Value>(&base)? == serde_json::from_slice::<Value>(&candidate)? {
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
    async fn check(&mut self, auto: bool) -> Result<()> {
        self.status.phase(Phase::Checking)?;
        let Some(mut stage) = self.baseline().await? else {
            return self.status.phase(Phase::Blocked);
        };
        let live = fs::read(stage.path.join("flake.lock"))?;
        let base_hash = hash(&live);
        if let Some(mut ready) = self.read::<Ready>("ready.json")? {
            if ready.revision == stage.revision
                && ready.base_hash == base_hash
                && self.delayed().join("system").exists()
            {
                ready.auto_apply |= auto;
                self.save_ready(&ready)?;
                self.record_check()?;
                return self.status.phase(Phase::Ready);
            }
            self.clear_ready()?;
        }
        let queue = self.read::<Queue>("queue.json")?;
        let Some(queue) =
            queue.filter(|q| q.revision == stage.revision && locks_match(&q.base, &live))
        else {
            self.clear_queue()?;
            self.seed(stage).await?;
            return self.record_check();
        };
        if now() < queue.first_seen || now() - queue.first_seen < self.config.delay_seconds {
            self.record_check()?;
            return self.status.phase(Phase::Queued);
        }
        let source_hash = graph::tree_identity(&stage.path)?;
        atomic_write(&stage.path.join("flake.lock"), &queue.lock, 0o644)?;
        graph::prepare(self.config, self.runner, &mut stage).await?;
        let candidate = self.update_lock(&stage, &[MANAGED.into()]).await?;
        atomic_write(&stage.path.join("flake.lock"), &candidate, 0o644)?;
        graph::prepare(self.config, self.runner, &mut stage).await?;
        self.clear_ready()?;
        self.status.phase(Phase::Building)?;
        let flake = format!("path:{}", stage.path.display());
        self.runner
            .run("nix", &["flake", "check", &flake, "--no-update-lock-file"])
            .await?;
        self.runner
            .run(
                "nix",
                &args(&[
                    "build".as_ref(),
                    "--out-link".as_ref(),
                    self.delayed().join("system").as_os_str(),
                    "--no-update-lock-file".as_ref(),
                    format!(
                        "{flake}#nixosConfigurations.{}.config.system.build.toplevel",
                        self.config.host_name
                    )
                    .as_ref(),
                ]),
            )
            .await?;
        self.save_ready(&Ready {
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
    async fn matches(&self, ready: &Ready) -> Result<Option<Stage>> {
        Ok(self.baseline().await?.filter(|stage| {
            stage.revision == ready.revision
                && fs::read(stage.path.join("flake.lock"))
                    .is_ok_and(|b| hash(&b) == ready.base_hash)
        }))
    }
    async fn apply(&mut self, auto: bool) -> Result<()> {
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
        ensure!(
            graph::tree_identity(&stage.path)? == ready.source_hash,
            "ready source identity changed"
        );
        atomic_write(&stage.path.join("flake.lock"), &ready.lock, 0o644)?;
        graph::prepare(self.config, self.runner, &mut stage).await?;
        let result = self
            .runner
            .run(
                "nix",
                &[
                    "build",
                    "--no-link",
                    "--print-out-paths",
                    "--no-update-lock-file",
                    &format!(
                        "path:{}#nixosConfigurations.{}.config.system.build.toplevel",
                        stage.path.display(),
                        self.config.host_name
                    ),
                ],
            )
            .await;
        let output = match result {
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
        if self.matches(&ready).await?.is_none() {
            return self.status.phase(Phase::Blocked);
        }
        self.runner.check_cancelled()?;
        self.status.phase(Phase::Staging)?;
        let mut tx = Transaction::begin(
            self.config,
            transaction::approval(ready.revision, expected, &ready.lock, ready.source_hash),
        )?;
        let result = self.stage_transaction(&mut tx, &ready.lock).await;
        if let Err(error) = result {
            // Never trust the in-memory phase after a failed journal write.
            // A failure can happen either before rename or during directory fsync.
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
        self.status.phase(Phase::Staged)
    }
    async fn stage_transaction(&self, tx: &mut Transaction, lock: &[u8]) -> Result<()> {
        transaction::install_lock(self.config, lock)?;
        tx.phase(self.config, transaction::Phase::LockInstalled)?;
        self.runner
            .run(
                "nix-env",
                &[
                    "--profile".as_ref(),
                    self.config.system_profile.as_os_str(),
                    "--set".as_ref(),
                    tx.candidate.system.as_os_str(),
                ],
            )
            .await?;
        tx.phase(self.config, transaction::Phase::ProfileInstalled)?;
        self.runner
            .run(
                tx.candidate.system.join("bin/switch-to-configuration"),
                &["boot"],
            )
            .await?;
        tx.phase(self.config, transaction::Phase::BootStaged)?;
        tx.publish(self.config)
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

/// Git index flags (assume-unchanged/skip-worktree) cannot hide tracked edits.
fn live_matches(config: &Config, stage: &Path) -> Result<bool> {
    fn check(live: &Path, frozen: &Path, top: bool) -> Result<bool> {
        for entry in fs::read_dir(frozen)? {
            let entry = entry?;
            if top && entry.file_name() == "flake.lock" {
                continue;
            }
            let a = live.join(entry.file_name());
            let b = entry.path();
            let kind = entry.file_type()?;
            let meta = match fs::symlink_metadata(&a) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.into()),
            };
            if kind.is_dir() {
                if !meta.is_dir() || !check(&a, &b, false)? {
                    return Ok(false);
                }
            } else if kind.is_symlink() {
                if !meta.is_symlink() || fs::read_link(a)? != fs::read_link(b)? {
                    return Ok(false);
                }
            } else {
                use std::os::unix::fs::PermissionsExt;
                if !meta.is_file()
                    || (meta.permissions().mode() & 0o111 != 0)
                        != (fs::metadata(&b)?.permissions().mode() & 0o111 != 0)
                    || crate::source::read_regular(&a)? != crate::source::read_regular(&b)?
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
    check(&config.flake_directory, stage, true)
}
