use crate::{
    config::Config,
    fs::{atomic_write, hash, lock, optional, private_directory, remove, write_json},
    job::{Phase, Status, now, recent, timestamp},
    process::Runner,
    source::{MANAGED, Source, locks_match},
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Receipt {
    revision: String,
    lock_hash: String,
    // Includes content-addressed local snapshots, not just persistent remote pins.
    resolved_lock_hash: String,
    profile: PathBuf,
}
pub struct Ai<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
    pub status: &'a mut Status,
}
impl Ai<'_> {
    async fn notify(&self, marker: &str, title: &str, body: &str) -> Result<()> {
        let marker = self.config.ai_state_directory.join(marker);
        if recent(timestamp(&marker)?, now(), self.config.notify_interval) {
            return Ok(());
        }
        if let Some(user) = nix::unistd::User::from_name(&self.config.username)? {
            let bus = format!("/run/user/{}/bus", user.uid);
            if Path::new(&bus).exists() {
                let mut runner = self.runner.clone();
                runner.timeout = std::time::Duration::from_secs(15);
                let _ = runner
                    .run(
                        "runuser",
                        &[
                            "-u",
                            &self.config.username,
                            "--",
                            "env",
                            &format!("DBUS_SESSION_BUS_ADDRESS=unix:path={bus}"),
                            "notify-send",
                            "--urgency=critical",
                            "--app-name=nixos-ai-tools",
                            title,
                            body,
                        ],
                    )
                    .await;
            }
        }
        atomic_write(&marker, format!("{}\n", now()).as_bytes(), 0o644)
    }
    fn success(&mut self, phase: Phase) -> Result<()> {
        atomic_write(
            &self.config.ai_state_directory.join("last-success"),
            format!("{}\n", now()).as_bytes(),
            0o644,
        )?;
        for name in ["last-failure-notification", "last-stale-notification"] {
            remove(&self.config.ai_state_directory.join(name))?;
        }
        self.status.phase(phase)
    }
    pub async fn stale(&mut self) -> Result<()> {
        private_directory(&self.config.ai_state_directory)?;
        if recent(
            timestamp(&self.config.ai_state_directory.join("last-success"))?,
            now(),
            self.config.stale_seconds,
        ) {
            return self.status.phase(Phase::Current);
        }
        self.status.phase(Phase::Stale)?;
        self.notify(
            "last-stale-notification",
            "AI tools have not updated recently",
            "Inspect nixos-ai-tools-update.service.",
        )
        .await
    }
    pub async fn update(&mut self) -> Result<()> {
        private_directory(&self.config.ai_state_directory)?;
        let Some(_lock) = lock(&self.config.ai_state_directory.join("update.lock"), true)? else {
            return self.status.phase(Phase::Skipped);
        };
        let result = self.update_inner().await;
        if result.is_err() {
            let _ = self
                .notify(
                    "last-failure-notification",
                    "AI tool update failed",
                    "Inspect journalctl -u nixos-ai-tools-update.service.",
                )
                .await;
        }
        result
    }
    async fn update_inner(&mut self) -> Result<()> {
        self.status.phase(Phase::Checking)?;
        let source = Source {
            config: self.config,
            runner: self.runner,
        };
        let mut stage = source.stage().await?;
        let saved_lock = self.config.ai_state_directory.join("flake.lock");
        // Local pins are disposable; compare only persistent remote baselines.
        // Invalid legacy caches are ignored, never allowed to replace the live lock.
        let live = source.prune(&stage, &stage.lock()?).await?;
        if let Some(saved) = optional(&saved_lock)?
            && let Ok(saved) = source.prune(&stage, &saved).await
            && locks_match(&saved, &live)
        {
            stage.replace_lock(&saved)?;
        }
        // Capture local worktrees once. Retain their GC roots and this exact
        // resolved graph through the update, extension gate and profile build.
        source.prepare(&mut stage).await?;
        let candidate = stage.temporary.path().join("flake.lock");
        let flake = format!("path:{}", stage.path.display());
        self.runner
            .run(
                "nix",
                &[
                    "flake".as_ref(),
                    "update".as_ref(),
                    MANAGED.as_ref(),
                    "--flake".as_ref(),
                    flake.as_ref(),
                    "--output-lock-file".as_ref(),
                    candidate.as_os_str(),
                ],
            )
            .await?;
        let bytes = fs::read(candidate)?;
        let resolved: Value = serde_json::from_slice(&bytes)?;
        let resolved_lock_hash = hash(&serde_json::to_vec(&resolved)?);
        stage.replace_lock(&bytes)?;
        // Never persist local snapshot paths as the next run's source baseline.
        let persistent = source.prune(&stage, &bytes).await?;
        let current = self.config.ai_state_directory.join("current");
        // Missing/malformed metadata must force the checked build path.
        let receipt_path = self.config.ai_state_directory.join("receipt.json");
        let lock_hash = hash(&persistent);
        if current.is_symlink()
            && current.exists()
            && let Some(old) = optional(&receipt_path)?
            && let Ok(old) = serde_json::from_slice::<Receipt>(&old)
            && old.revision == stage.revision
            && old.lock_hash == lock_hash
            && old.resolved_lock_hash == resolved_lock_hash
            && fs::canonicalize(&current).ok().as_ref() == Some(&old.profile)
        {
            return self.success(Phase::Current);
        }
        self.status.phase(Phase::Building)?;
        self.build_profile(&flake, &current).await?;
        self.runner.check_cancelled()?;
        atomic_write(&saved_lock, &persistent, 0o644)?;
        atomic_write(
            &self.config.ai_state_directory.join("source-revision"),
            format!("{}\n", stage.revision).as_bytes(),
            0o644,
        )?;
        let receipt = Receipt {
            revision: stage.revision,
            lock_hash,
            resolved_lock_hash,
            profile: fs::canonicalize(current)?,
        };
        write_json(&receipt_path, &receipt, 0o644)?;
        self.success(Phase::Activated)
    }
    async fn build_profile(&self, flake: &str, current: &Path) -> Result<()> {
        self.runner
            .run(
                "nix",
                &[
                    "build",
                    "--no-link",
                    "--no-update-lock-file",
                    "--print-build-logs",
                    &format!("{flake}#checks.x86_64-linux.pi-extensions"),
                ],
            )
            .await?;
        self.runner
            .run(
                "nix",
                &[
                    "build".as_ref(),
                    "--no-update-lock-file".as_ref(),
                    "--print-build-logs".as_ref(),
                    "--out-link".as_ref(),
                    current.as_os_str(),
                    format!("{flake}#packages.x86_64-linux.aiTools").as_ref(),
                ],
            )
            .await?;
        Ok(())
    }
}
