//! What the daemon knows: it looks at what root and the rebuild scripts write down, tells who
//! watches, and hands the person a notification.
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use shelllist_daemon_core::watch::WatchBackoff;
use shelllist_update_status::{JobState, Outcome};
use shelllist_update_store::public::{self, Ledger};
use update_api::{building::BackgroundBuild, overview::UpdateState, params::OpenParams};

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
    let ledger = config.ledger();
    let mut watch = watch::Watch::new();
    let mut manual_watch = watch::Watch::new_rebuilds();
    let mut again = WatchBackoff::new(Instant::now());
    loop {
        watch.refresh(directory);
        if let Some(path) = rebuilds {
            manual_watch.refresh(path);
        }
        // Readers between this wake and the reload below load directly.
        snapshot::invalidate(directory, rebuilds);
        let state = refresh(store, &ledger).await;
        let mut active = state.jobs.iter().any(|it| it.status == JobState::Running);
        match history.refresh(store, config).await {
            Ok(running) => active |= running,
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Update history refresh unavailable");
            }
        }
        let announced = history.announce(directory).await;
        let warned = history.warn(&state).await;
        // Nothing in the folders changes when whoever shows the notifications comes back.
        let undelivered = !(announced && warned) || history.is_undelivered();
        if undelivered {
            again.failed(Instant::now());
        } else {
            again = WatchBackoff::new(Instant::now());
        }
        tokio::select! {
            () = watch.wait(active) => {}
            () = manual_watch.wait(active), if rebuilds.is_some() => {}
            () = tokio::time::sleep_until(again.deadline().into()), if undelivered => {}
        }
    }
}

#[derive(Default)]
struct HistoryMonitor {
    last_revision: Option<u64>,
    delivered_revision: Option<u64>,
    /// The pending set that was announced last.
    announced: Option<String>,
    /// The build by itself that was looked at last.
    build: Option<BackgroundBuild>,
    /// `None`: nobody is told of anything.
    publisher: Option<desktop::Publisher>,
}

impl HistoryMonitor {
    /// Whether the history that was read last has an outcome that the person was not told.
    fn is_undelivered(&self) -> bool {
        self.publisher.is_some() && self.delivered_revision != self.last_revision
    }

    /// Whether something is under way.
    async fn refresh(&mut self, store: &StateStore, config: &Config) -> Result<bool> {
        let (ledger, rebuilds) = (config.ledger(), config.rebuild_dir.clone());
        let read = move || {
            Ok(Arc::new(history::load_catalog(
                &ledger,
                rebuilds.as_deref(),
            )))
        };
        let generation = snapshot::generation();
        let catalog = reader::run(read).await?;
        let revision = catalog.revision().context("Fingerprint update catalog")?;
        // Publish before invalidating clients so their re-read hits this copy.
        snapshot::publish_if(
            generation,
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

    /// One notification for each new pending set. Gives whether none waits to be told.
    async fn announce(&mut self, directory: &Path) -> bool {
        let Some(publisher) = &mut self.publisher else {
            return true;
        };
        let set = match pending::read(directory) {
            Ok(Some(set)) if self.announced.as_ref() != Some(&set.id) => set,
            Ok(_) => return true,
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "Pending update set unavailable");
                return true;
            }
        };
        let announced = publisher.announce(&set).await;
        if let Err(error) = &announced {
            tracing::warn!(error = %format_args!("{error:#}"), "Pending update notification unavailable");
        } else {
            self.announced = Some(set.id);
        }
        announced.is_ok()
    }
}

impl HistoryMonitor {
    /// A build by itself that was stopped has no run, so it is told from the state. Gives
    /// whether nothing waits to be told.
    async fn warn(&mut self, state: &UpdateState) -> bool {
        let Some(publisher) = &mut self.publisher else {
            return true;
        };
        if state.awaits_restart || self.build == state.background {
            return true;
        }
        let warned = publisher.warn(state.background.as_ref()).await;
        if let Err(error) = &warned {
            tracing::warn!(error = %format_args!("{error:#}"), "The warning cannot be told");
        } else {
            self.build.clone_from(&state.background);
        }
        warned.is_ok()
    }
}

/// Looks at the jobs again and tells who watches when they are others.
pub async fn refresh(store: &StateStore, ledger: &Ledger) -> UpdateState {
    let look = store.look();
    let read = {
        let ledger = ledger.clone();
        tokio::task::spawn_blocking(move || read_state(&ledger))
    };
    let state = read.await.unwrap_or_else(|error| UpdateState {
        // One look that failed does not take away what was known.
        error: Some(error.to_string()),
        ..store.last()
    });
    store.found(look, state)
}

/// Somebody has heard that root is from another build. What was remembered of root does not
/// count any more, and who watches is told at once.
pub async fn look_again(store: &StateStore, config: &Config) {
    if store.last().awaits_restart {
        return;
    }
    public::forget();
    snapshot::invalidate(&config.state_dir, config.rebuild_dir.as_deref());
    if refresh(store, &config.ledger()).await.awaits_restart {
        store.history_changed();
    }
}

fn read_state(ledger: &Ledger) -> UpdateState {
    let directory = ledger.directory();
    let state = UpdateState {
        state_directory: directory.to_string_lossy().into_owned(),
        ..UpdateState::default()
    };
    if !directory.exists() {
        return state;
    }
    let state = UpdateState {
        available: true,
        ..state
    };
    let Ok((jobs, error)) = jobs::read(ledger) else {
        return UpdateState {
            awaits_restart: true,
            ..state
        };
    };
    let background = public::background(ledger).unwrap_or_else(|error| {
        tracing::warn!(error = %format_args!("{error:#}"), "The build by itself cannot be read");
        None
    });
    UpdateState {
        jobs,
        error,
        background,
        ..state
    }
}

#[cfg(test)]
mod producer_tests;
#[cfg(test)]
mod tests;
