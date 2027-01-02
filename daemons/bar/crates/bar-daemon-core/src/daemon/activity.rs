//! `activity-daemon`: its socket, its methods, and its end.
use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use bar_api::activity::{self as api, ActivityChanged, ActivitySnapshot, ActivityState};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never, NotDone, Refused},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, FrameLimits, FrameListener, States},
};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

use super::{tasks::MonitorTasks, work::Work};
use crate::{
    activity::{
        ActivityService,
        refusal::{Cause, Words, refused},
    },
    component::Component,
    state::StateStore,
};

mod agenda;
mod calendar;
mod location;
#[cfg(test)]
mod tests;

/// Longer than a change of the location, which is the longest thing that a method begins.
const END: Duration = Duration::from_secs(60);

/// The name of the daemon that all of them once were.
const LEGACY_NAME: &str = "org.laufan.BarDaemon";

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

    /// Makes a change, and tells the state after it, whether its caller waits for that or not.
    /// The end of the daemon waits for it too.
    async fn change<T: Send + 'static, E: Words>(
        &self,
        change: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Answer<T, E> {
        let Some(going) = self.work.begin() else {
            return Err(Refused::NotDone(NotDone::Stopping));
        };
        let changed = tokio::spawn(async move {
            let _going = going;
            change.await
        });
        let changed = changed.await.unwrap_or_else(|error| {
            let sentence = "the change broke off; ask for its receipt";
            Err(Cause::Unconfirmed.after(error, sentence))
        });
        changed.map_err(refused)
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

pub(super) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener =
        FrameListener::bind(&crate::paths::runtime_dir()?, api::ActivityDaemon::SOCKET).await?;
    let connection = zbus::connection::Builder::session()
        .build()
        .await
        .context("connect to the session bus")?;
    reserve_legacy_name(&connection).await?;
    let mut state = StateStore::for_component(Component::Activity);
    state.native = native;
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

/// Has the name of an old daemon, which writes the same to-dos, for as long as this one runs:
/// neither starts while the other is there.
async fn reserve_legacy_name(connection: &zbus::Connection) -> Result<()> {
    let taken = "a legacy bar-daemon owns the agenda writer name; stop it before starting activity";
    let asked = connection.request_name_with_flags(LEGACY_NAME, RequestNameFlags::DO_NOT_QUEUE);
    let reply = tokio::time::timeout(Duration::from_secs(3), asked)
        .await
        .context("D-Bus unavailable while reserving the legacy agenda writer name")?;
    match reply {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(()),
        Ok(_) | Err(zbus::Error::NameTaken) => anyhow::bail!(taken),
        Err(error) => Err(error).context("D-Bus failed while reserving the agenda writer name"),
    }
}
