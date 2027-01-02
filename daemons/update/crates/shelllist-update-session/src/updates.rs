use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use shelllist_daemon_core::watch::WatchBackoff;
use shelllist_update_status::{FILE_NAME, MAX_BYTES, Readiness};

use crate::{
    model::{UpdateLane, UpdateState},
    state::StateStore,
};

mod catalog;
mod desktop;
#[cfg(test)]
mod desktop_tests;
mod files;
pub mod history;
mod jobs;
mod json;
pub mod manual;
#[cfg(test)]
mod manual_tests;
pub mod overview;
mod pending;
mod reader;
mod snapshot;
mod tray;
mod watch;

pub async fn open(run_id: &str, token: Option<&str>) -> Result<()> {
    ensure!(
        run_id.is_empty() || shelllist_update_status::valid_run_id(run_id),
        "Invalid update run identity"
    );
    let mut command = tokio::process::Command::new(
        std::env::var_os("BAR_DAEMON_SHELLLIST").unwrap_or_else(|| "shelllist".into()),
    );
    if run_id.is_empty() {
        command.args(["updates", "next"]);
    } else {
        command.args(["updates", "run", run_id]);
    }
    if let Some(token) = token.filter(|token| token.len() <= 4096) {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    command.kill_on_drop(true);
    let status = tokio::time::timeout(std::time::Duration::from_secs(5), command.status())
        .await
        .context("Updates launcher timed out")??;
    ensure!(status.success(), "Updates launcher failed");
    Ok(())
}

const DEFAULT_STATE_DIR: &str = "/var/lib/nixos-delayed-updates-v2";

pub fn state_dir() -> PathBuf {
    std::env::var_os("BAR_DAEMON_UPDATE_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_STATE_DIR))
}

pub async fn monitor(
    store: StateStore,
    service: std::sync::Arc<crate::notification::NotificationService>,
) {
    monitor_path(store, state_dir(), Some(service)).await;
}

async fn monitor_path(
    store: StateStore,
    directory: PathBuf,
    service: Option<std::sync::Arc<crate::notification::NotificationService>>,
) {
    let enabled =
        service.is_some() && std::env::var("BAR_DAEMON_UPDATE_DESKTOP").as_deref() != Ok("0");
    let collect_history = service.is_some();
    let manual_directory = collect_history.then(manual::directory).flatten();
    let mut history = service.map(|service| HistoryMonitor {
        publisher: enabled.then(|| desktop::Publisher::new(service)),
        last_revision: None,
        delivered_revision: None,
    });
    let tray = if enabled {
        tray::start()
            .await
            .map_err(|error| tracing::warn!(%error, "Update tray unavailable"))
            .ok()
    } else {
        None
    };
    let mut watch = watch::Watch::new();
    let mut manual_watch = watch::Watch::new_rebuilds();
    let mut pending = PendingMonitor::default();
    let mut again = WatchBackoff::new(Instant::now());
    loop {
        watch.refresh(&directory);
        if let Some(path) = &manual_directory {
            manual_watch.refresh(path);
        }
        if history.is_some() {
            // Readers between this wake and the reload below load directly.
            snapshot::invalidate(&directory, manual_directory.as_deref());
        }
        let mut active = refresh_path(&store, directory.clone()).await;
        let mut undelivered = false;
        if let Some(history) = &mut history {
            match history
                .refresh(&store, directory.clone(), manual_directory.clone())
                .await
            {
                Ok(running) => active |= running,
                Err(error) => {
                    tracing::warn!(error = %format_args!("{error:#}"), "Update history refresh unavailable")
                }
            }
            let publisher = history.publisher.as_mut();
            let announced = pending.refresh(&directory, publisher, tray.as_ref());
            undelivered = !announced.await || history.is_undelivered();
        }
        // Nothing in the folder changes when whoever shows the notices comes back.
        if undelivered {
            again.failed(Instant::now());
        } else {
            again = WatchBackoff::new(Instant::now());
        }
        tokio::select! {
            _ = watch.wait(active) => {},
            _ = manual_watch.wait(active), if manual_directory.is_some() => {},
            _ = tokio::time::sleep_until(again.deadline().into()), if undelivered => {},
        }
    }
}

/// The tray summary and the one notification per new pending set.
#[derive(Default)]
struct PendingMonitor {
    shown: Option<String>,
    announced: Option<String>,
}
impl PendingMonitor {
    /// Gives whether nothing waits to be announced.
    async fn refresh(
        &mut self,
        directory: &Path,
        publisher: Option<&mut desktop::Publisher>,
        tray: Option<&tray::Guard>,
    ) -> bool {
        let set = match pending::read(directory) {
            Ok(set) => set,
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Pending update set unavailable");
                None
            }
        };
        let reboot = pending::reboot_needed(
            Path::new("/run/current-system"),
            Path::new("/run/booted-system"),
        );
        let summary = pending::summary(set.as_ref(), reboot);
        if self.shown.as_ref() != Some(&summary) {
            if let Some(tray) = tray {
                tray.summarize(summary.clone()).await;
            }
            self.shown = Some(summary);
        }
        let (Some(set), Some(publisher)) = (set, publisher) else {
            return true;
        };
        if self.announced.as_ref() == Some(&set.id) {
            return true;
        }
        match publisher.announce(&set).await {
            Ok(()) => {
                self.announced = Some(set.id);
                true
            }
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Pending update notification unavailable");
                false
            }
        }
    }
}

struct HistoryMonitor {
    last_revision: Option<u64>,
    delivered_revision: Option<u64>,
    publisher: Option<desktop::Publisher>,
}
impl HistoryMonitor {
    /// Whether what was read last has an outcome of which the person was not told.
    fn is_undelivered(&self) -> bool {
        self.publisher.is_some() && self.delivered_revision != self.last_revision
    }

    async fn refresh(
        &mut self,
        store: &StateStore,
        directory: PathBuf,
        manual: Option<PathBuf>,
    ) -> Result<bool> {
        let catalog = {
            let (directory, manual) = (directory.clone(), manual.clone());
            reader::run(move || {
                Ok(std::sync::Arc::new(history::load_catalog(
                    &directory,
                    manual.as_deref(),
                )))
            })
            .await?
        };
        let revision = catalog.revision().context("Fingerprint update catalog")?;
        // Publish before invalidating clients so their re-read hits this copy.
        snapshot::publish(
            &directory,
            manual.as_deref(),
            std::sync::Arc::clone(&catalog),
        );
        if self.last_revision != Some(revision) {
            store.invalidate_update_history().await;
            self.last_revision = Some(revision);
        }
        // Successful delivery needs no repeated cursor I/O or reconciliation.
        // Keep failures retryable even when history itself has not changed.
        if self.delivered_revision != Some(revision)
            && let Some(publisher) = &mut self.publisher
        {
            publisher
                .reconcile(&catalog)
                .await
                .context("Deliver update outcomes")?;
            self.delivered_revision = Some(revision);
        }
        Ok(catalog
            .entries
            .iter()
            .any(|entry| entry.outcome == "running"))
    }
}

pub async fn refresh_default(store: &StateStore) -> Result<UpdateState> {
    let directory = state_dir();
    let state = tokio::task::spawn_blocking(move || read_state(&directory))
        .await
        .context("join update status refresh")??;
    store.update_updates(state.clone()).await;
    Ok(state)
}

/// True while a job is projected as running.
async fn refresh_path(store: &StateStore, directory: PathBuf) -> bool {
    let state_directory = directory_display(&directory);
    let result = tokio::task::spawn_blocking(move || read_state(&directory))
        .await
        .unwrap_or_else(|error| Err(error.into()));
    let state = match result {
        Ok(state) => state,
        // Keep the last published lanes and jobs rather than reporting the
        // service as unavailable because one read failed.
        Err(error) => UpdateState {
            state_directory,
            error: Some(format!("{error:#}")),
            ..store.snapshot().await
        },
    };
    let active = state.jobs.iter().any(|job| job.status == "running");
    store.update_updates(state).await;
    active
}

fn read_state(directory: &Path) -> Result<UpdateState> {
    if !directory.exists() {
        return Ok(UpdateState {
            available: false,
            state_directory: directory_display(directory),
            error: None,
            ..UpdateState::default()
        });
    }
    let (lane, error) = match read_lane(directory, "delayed") {
        Ok(lane) => (lane, None),
        Err(error) => (
            UpdateLane {
                name: "delayed".into(),
                ..Default::default()
            },
            Some(format!("Update readiness is unavailable: {error:#}")),
        ),
    };
    let (jobs, jobs_error) = jobs::read(directory);
    let error = match (error, jobs_error) {
        (Some(lane), Some(jobs)) => Some(format!("{lane}\n{jobs}")),
        (lane, jobs) => lane.or(jobs),
    };
    Ok(UpdateState {
        available: true,
        ready: lane.ready,
        lanes: vec![lane],
        jobs,
        state_directory: directory_display(directory),
        error,
    })
}

fn read_lane(directory: &Path, name: &str) -> Result<UpdateLane> {
    let bytes = shelllist_daemon_core::read_bytes_bounded(
        &directory.join(name).join(FILE_NAME),
        MAX_BYTES as u64,
    )?
    .context("readiness.json is missing; update-worker must publish its public status")?;
    let record = Readiness::decode(&bytes)?;
    let Some(candidate) = record.candidate else {
        return Ok(UpdateLane {
            name: name.into(),
            ..Default::default()
        });
    };
    // Check the path contained in this record, never the mutable legacy link.
    ensure!(
        std::fs::metadata(&candidate.system)?.is_dir(),
        "Candidate system is not a directory"
    );
    Ok(UpdateLane {
        name: name.into(),
        ready: true,
        revision: Some(candidate.revision),
        base_hash: Some(candidate.base_hash),
        created_at: Some(candidate.created_at),
        auto_apply: candidate.auto_apply,
        system: Some(directory_display(&candidate.system)),
    })
}

fn directory_display(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

#[cfg(test)]
mod producer_tests;
#[cfg(test)]
mod tests;
