use crate::{
    config::Config,
    fs::{atomic_write, lock, optional, private_directory, remove},
    job::{Phase, Status, now},
    process::Runner,
    source::{Source, args},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{fs, path::Path};

pub const MANAGED: &str = "nixpkgs-unstable";
pub fn projection(mut lock: Value) -> Result<Value> {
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
    let managed = inputs
        .remove(MANAGED)
        .context("missing managed input")?
        .as_str()
        .context("managed input must be direct")?
        .to_owned();
    ensure!(
        !inputs.values().any(|v| v.as_str() == Some(&managed)),
        "managed input aliases an unmanaged input"
    );
    // A shared node cannot be omitted from comparison: other dependencies own it too.
    ensure!(
        !nodes.iter().any(|(name, n)| name != &managed
            && n["inputs"]
                .as_object()
                .is_some_and(|i| i.values().any(|v| v.as_str() == Some(&managed)))),
        "managed node is shared"
    );
    ensure!(nodes.remove(&managed).is_some(), "missing managed node");
    Ok(lock)
}
pub fn locks_match(left: &[u8], right: &[u8]) -> bool {
    let compare = || -> Result<bool> {
        Ok(projection(serde_json::from_slice(left)?)?
            == projection(serde_json::from_slice(right)?)?)
    };
    compare().unwrap_or(false)
}
pub fn timestamp(path: &Path) -> Result<u64> {
    Ok(optional(path)?
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0))
}
pub fn recent(stamp: u64, now: u64, interval: u64) -> bool {
    stamp > 0 && now >= stamp && now - stamp < interval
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
                let mut r = self.runner.clone();
                r.timeout = std::time::Duration::from_secs(15);
                let _ = r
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
        let stage = Source {
            config: self.config,
            runner: self.runner,
        }
        .stage()
        .await?;
        let saved_lock = self.config.ai_state_directory.join("flake.lock");
        let saved_revision = self.config.ai_state_directory.join("source-revision");
        let live = fs::read(stage.path.join("flake.lock"))?;
        if let Some(saved) = optional(&saved_lock)? {
            if locks_match(&saved, &live) {
                atomic_write(&stage.path.join("flake.lock"), &saved, 0o644)?;
            }
        }
        let candidate = stage.temporary.path().join("flake.lock");
        let flake = format!("path:{}", stage.path.display());
        self.runner
            .run(
                "nix",
                &args(&[
                    "flake".as_ref(),
                    "update".as_ref(),
                    MANAGED.as_ref(),
                    "--flake".as_ref(),
                    flake.as_ref(),
                    "--output-lock-file".as_ref(),
                    candidate.as_os_str(),
                ]),
            )
            .await?;
        let bytes = fs::read(candidate)?;
        let _: Value = serde_json::from_slice(&bytes)?;
        atomic_write(&stage.path.join("flake.lock"), &bytes, 0o644)?;
        let current = self.config.ai_state_directory.join("current");
        // A single durable receipt binds both metadata fields to the published profile.
        // Legacy metadata alone never authorizes the fast path after migration.
        let receipt_path = self.config.ai_state_directory.join("receipt.json");
        let receipt = serde_json::json!({"revision": stage.revision, "lock_hash": crate::source::hash(&bytes)});
        if current.is_symlink() && current.exists() {
            if let Some(old) = optional(&receipt_path)? {
                if let Ok(old) = serde_json::from_slice::<Value>(&old) {
                    if old["revision"] == receipt["revision"]
                        && old["lock_hash"] == receipt["lock_hash"]
                        && old["profile"].as_str().is_some_and(|p| {
                            fs::canonicalize(&current).ok().as_deref() == Some(Path::new(p))
                        })
                    {
                        return self.success(Phase::Current);
                    }
                }
            }
        }
        self.status.phase(Phase::Building)?;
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
                &args(&[
                    "build".as_ref(),
                    "--no-update-lock-file".as_ref(),
                    "--print-build-logs".as_ref(),
                    "--out-link".as_ref(),
                    current.as_os_str(),
                    format!("{flake}#packages.x86_64-linux.aiTools").as_ref(),
                ]),
            )
            .await?;
        self.runner.check_cancelled()?;
        atomic_write(&saved_lock, &bytes, 0o644)?;
        atomic_write(
            &saved_revision,
            format!("{}\n", stage.revision).as_bytes(),
            0o644,
        )?;
        let mut receipt = receipt;
        receipt["profile"] = serde_json::to_value(fs::canonicalize(current)?)?;
        atomic_write(&receipt_path, &serde_json::to_vec(&receipt)?, 0o644)?;
        self.success(Phase::Activated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_is_strict_and_clock_rollback_is_stale() {
        let baseline = serde_json::json!({"root":"root", "nodes":{"root":{"inputs":{"nixpkgs-unstable":"fast","stable":"stable"}}, "fast":{"rev":"a"}, "stable":{"rev":"b"}}});
        let mut candidate = baseline.clone();
        candidate["nodes"]["fast"]["rev"] = "c".into();
        assert_eq!(
            projection(baseline.clone()).unwrap(),
            projection(candidate.clone()).unwrap()
        );
        candidate["nodes"]["stable"]["inputs"] = serde_json::json!({"shared":"fast"});
        assert!(projection(candidate).is_err());
        assert!(!locks_match(b"null", b"[]"));
        assert!(!recent(200, 100, 500));
        assert!(recent(100, 200, 500));
    }
}
