//! What the daemon knows: it looks at what root and the rebuild scripts write down, tells who
//! watches, and hands the person a notification.
use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use shelllist_update_status::{JobState, Outcome};
use update_api::{overview::UpdateState, params::OpenParams};

use crate::{Config, notification::NotificationService, state::StateStore};

mod catalog;
#[expect(
    clippy::disallowed_methods,
    reason = "what was told is JSON in our database, until the job `state into the store`"
)]
mod desktop;
mod files;
pub mod history;
mod jobs;
#[expect(
    clippy::disallowed_methods,
    reason = "the rebuild scripts write JSON, until they are a command (a later job)"
)]
pub mod manual;
#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros,
    reason = "the rebuild scripts write JSON"
)]
mod manual_tests;
pub mod overview;
mod pending;
mod reader;
mod snapshot;
mod watch;

/// Starts the program that shows the updates. Nothing of it is the caller's but the name of a
/// run and the token that brings its window to the front.
pub async fn open(config: &Config, params: &OpenParams) -> Result<()> {
    let mut command = tokio::process::Command::new(&config.shelllist);
    match &params.run_id {
        Some(run) => command.args(["updates", "run", run]),
        None => command.args(["updates", "next"]),
    };
    let token = params.activation_token.as_ref();
    if let Some(token) = token.filter(|it| it.len() <= 4096) {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::null());
    let status = tokio::time::timeout(Duration::from_secs(5), command.status())
        .await
        .context("Updates launcher timed out")??;
    ensure!(status.success(), "Updates launcher failed");
    Ok(())
}

/// Looks for as long as the daemon runs.
pub async fn monitor(store: &StateStore, config: &Config, notifications: NotificationService) {
    let publisher = config.deliveries.clone();
    let mut history = HistoryMonitor {
        publisher: publisher.map(|it| desktop::Publisher::new(notifications, it)),
        ..HistoryMonitor::default()
    };
    let (directory, rebuilds) = (&config.state_dir, config.rebuild_dir.as_deref());
    let mut watch = watch::Watch::new();
    let mut manual_watch = watch::Watch::new_rebuilds();
    loop {
        watch.refresh(directory);
        if let Some(path) = rebuilds {
            manual_watch.refresh(path);
        }
        // Readers between this wake and the reload below load directly.
        snapshot::invalidate(directory, rebuilds);
        let state = refresh(store, directory).await;
        let mut active = state.jobs.iter().any(|it| it.status == JobState::Running);
        match history.refresh(store, config).await {
            Ok(running) => active |= running,
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Update history refresh unavailable");
            }
        }
        history.announce(directory).await;
        tokio::select! {
            () = watch.wait(active) => {}
            () = manual_watch.wait(active), if rebuilds.is_some() => {}
        }
    }
}

#[derive(Default)]
struct HistoryMonitor {
    last_revision: Option<u64>,
    delivered_revision: Option<u64>,
    /// The pending set that was announced last.
    announced: Option<String>,
    /// `None`: nobody is told of anything.
    publisher: Option<desktop::Publisher>,
}

impl HistoryMonitor {
    /// Whether something is under way.
    async fn refresh(&mut self, store: &StateStore, config: &Config) -> Result<bool> {
        let (root, rebuilds) = (config.state_dir.clone(), config.rebuild_dir.clone());
        let read = move || Ok(Arc::new(history::load_catalog(&root, rebuilds.as_deref())));
        let catalog = reader::run(read).await?;
        let revision = catalog.revision().context("Fingerprint update catalog")?;
        // Publish before invalidating clients so their re-read hits this copy.
        snapshot::publish(
            &config.state_dir,
            config.rebuild_dir.as_deref(),
            Arc::clone(&catalog),
        );
        if self.last_revision != Some(revision) {
            store.history_changed();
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
        let mut runs = catalog.entries.iter();
        Ok(runs.any(|entry| entry.run.outcome == Outcome::Running))
    }

    /// One notification for each new pending set.
    async fn announce(&mut self, directory: &Path) {
        let Some(publisher) = &mut self.publisher else {
            return;
        };
        let set = match pending::read(directory) {
            Ok(Some(set)) if self.announced.as_ref() != Some(&set.id) => set,
            Ok(_) => return,
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Pending update set unavailable");
                return;
            }
        };
        match publisher.announce(&set).await {
            Ok(()) => self.announced = Some(set.id),
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Pending update notification unavailable");
            }
        }
    }
}

/// Looks at the jobs again and tells who watches when they are others.
pub async fn refresh(store: &StateStore, directory: &Path) -> UpdateState {
    let read = {
        let directory = directory.to_owned();
        tokio::task::spawn_blocking(move || read_state(&directory))
    };
    let state = read.await.unwrap_or_else(|error| UpdateState {
        // One look that failed does not take away what was known.
        error: Some(error.to_string()),
        ..store.last()
    });
    store.publish(state)
}

fn read_state(directory: &Path) -> UpdateState {
    let state = UpdateState {
        state_directory: directory.to_string_lossy().into_owned(),
        ..UpdateState::default()
    };
    if !directory.exists() {
        return state;
    }
    let (jobs, error) = jobs::read(directory);
    UpdateState {
        available: true,
        jobs,
        error,
        ..state
    }
}

#[cfg(test)]
mod producer_tests;
#[cfg(test)]
mod tests;
