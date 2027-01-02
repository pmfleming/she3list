//! `activity-daemon`: its socket, its methods, and its end.
use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use bar_api::activity::{self as api, ActivityChanged, ActivitySnapshot, ActivityState};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, FrameLimits, FrameListener, States},
};

use super::{tasks::MonitorTasks, work::Work};
use crate::{activity::ActivityService, state::StateStore};

mod agenda;
mod calendar;
mod location;
#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the owner writes the file with the calendars as JSON"
)]
mod tests;

/// Longer than a change of the location, which is the longest thing that a method begins.
const END: Duration = Duration::from_secs(60);

/// The daemon as its callers meet it.
struct ActivityDaemon {
    state: StateStore,
    activity: Arc<ActivityService>,
    work: Work,
}

shelllist_daemon_tokio::serve_tables! {
    service: ActivityDaemon;
    daemon: api::ActivityDaemon;
    tables: [api, api::calendar, api::agenda, api::location];
    enter: entered;
}

impl ActivityDaemon {
    fn new(state: StateStore, activity: Arc<ActivityService>) -> Self {
        Self {
            state,
            activity,
            work: Work::default(),
        }
    }

    async fn entered(&self) -> Option<impl Sized + use<>> {
        self.work.begin()
    }

    async fn end(&self) -> Result<()> {
        self.work.finish(END).await;
        let closed = self.activity.shutdown().await;
        closed.context("drain agenda store on shutdown")
    }
}

impl api::Handler for ActivityDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<ActivitySnapshot, Never> {
        Ok(self.state.activity_snapshot().await)
    }

    async fn refresh(&self, (): (), _: Asker) -> Answer<ActivityState, Never> {
        self.activity.request_refresh().await;
        Ok(self.state.published::<ActivityChanged>().await.state)
    }

    async fn activity_changed(&self, (): (), _: Asker) -> Answer<States<ActivityChanged>, Never> {
        self.state.watch().await
    }
}

pub(crate) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener =
        FrameListener::bind(&crate::paths::runtime_dir()?, api::ActivityDaemon::SOCKET).await?;

    let state = StateStore::with(native);
    let activity = ActivityService::new(state.clone()).await;
    let tasks = MonitorTasks::activity(state.clone(), Arc::clone(&activity));
    let daemon = Arc::new(ActivityDaemon::new(state, activity));
    tracing::info!(socket = %listener.path().display(), "activity-daemon started");
    let mut failure = None;
    let stop = async {
        tokio::select! {
            () = shutdown.wait() => {}
            error = tasks.failure() => failure = Some(error),
        }
    };
    let served = listener
        .serve(daemon.clone(), FrameLimits::default(), stop)
        .await;
    tasks.shutdown().await;
    let ended = daemon.end().await;
    failure.map_or(served, Err).and(ended)
}
