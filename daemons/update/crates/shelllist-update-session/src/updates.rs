//! What the daemon knows: it looks at what root and the rebuild scripts write down, tells who
//! watches, and hands the person a notification.
use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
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
        history.announce(directory).await;
        history.warn(&state).await;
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
    /// The build by itself that was looked at last.
    build: Option<BackgroundBuild>,
    /// `None`: nobody is told of anything.
    publisher: Option<desktop::Publisher>,
}

impl HistoryMonitor {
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

impl HistoryMonitor {
    /// A build by itself that was stopped has no run, so it is told from the state.
    async fn warn(&mut self, state: &UpdateState) {
        let Some(publisher) = &mut self.publisher else {
            return;
        };
        if state.awaits_restart || self.build == state.background {
            return;
        }
        match publisher.warn(state.background.as_ref()).await {
            Ok(()) => self.build.clone_from(&state.background),
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "The warning cannot be told");
            }
        }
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
    // Root has its time for each of them, and a caller waits for all three. It has few places for
    // everybody, so a look takes two of them and not three.
    let (jobs, (background, builds)) = std::thread::scope(|scope| {
        let build = scope.spawn(|| (public::background(ledger), public::builds(ledger)));
        let jobs = jobs::read(ledger);
        let build = build.join();
        (
            jobs,
            build.unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        )
    });
    let Ok((jobs, error)) = jobs else {
        return UpdateState {
            awaits_restart: true,
            ..state
        };
    };
    let background = background.unwrap_or_else(|error| {
        tracing::warn!(error = %format_args!("{error:#}"), "The build by itself cannot be read");
        None
    });
    // Until somebody has chosen both are off.
    let builds = builds.map(Option::unwrap_or_default);
    let builds = builds.map_err(|error| {
        tracing::warn!(error = %format_args!("{error:#}"), "When the computer builds cannot be read");
    });
    UpdateState {
        jobs,
        error,
        builds: builds.ok(),
        background,
        ..state
    }
}

#[cfg(test)]
mod producer_tests;
#[cfg(test)]
mod tests;
