//! `notification-daemon`: its socket, its methods, and its end. The notifications of other
//! programs come over the session bus, under the name that the desktop knows.
use std::{env, sync::Arc, time::Duration};

use anyhow::{Context as _, Result, ensure};
use bar_api::notifications::{
    self as api, NotTaken, NotificationSnapshot, UpdateNotice,
    active::NotHandled,
    history::{NotDeleted, NotRead},
    settings::NotSet,
};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never, Refused},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, Caller, FrameLimits, FrameListener},
};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};

use super::{tasks::MonitorTasks, work::Work};
use crate::{
    activity::{
        config::notification_database_path,
        notifications::{
            engine::NotificationEngine,
            server::{BUS_NAME, NotificationServer, OBJECT_PATH},
            service::NotificationService,
        },
        refusal::Words,
    },
    state::StateStore,
};

mod active;
mod center;
mod history;
mod settings;
#[cfg(test)]
mod tests;

/// Longer than every wait of a method for another program.
const END: Duration = Duration::from_secs(60);

/// The daemon as its callers meet it.
struct NotificationDaemon {
    state: StateStore,
    notifications: Arc<NotificationService>,
    work: Work,
}

shelllist_daemon_tokio::serve_tables! {
    service: NotificationDaemon;
    daemon: api::NotificationDaemon;
    tables: [api, api::active, api::settings, api::history, api::center];
    enter: entered;
    gone: forget;
}

/// The word of a method for who asks a daemon that stands beside SwayNC.
trait External: Words {
    const EXTERNAL: Self;
}

macro_rules! external {
    ($($refusal:ident),+) => {
        $(impl External for $refusal {
            const EXTERNAL: Self = Self::External;
        })+
    };
}

external!(NotHandled, NotSet, NotRead, NotDeleted);

impl NotificationDaemon {
    fn new(state: StateStore, notifications: Arc<NotificationService>) -> Self {
        Self {
            state,
            notifications,
            work: Work::default(),
        }
    }

    async fn entered(&self) -> Option<impl Sized + use<>> {
        self.work.begin()
    }

    /// What a caller was shown to delete is of no use to anybody else.
    async fn forget(&self, caller: &Caller) {
        if let Some(engine) = self.notifications.native_engine() {
            engine.forget_deletes(caller.id());
        }
    }

    fn engine<E: External>(&self) -> Result<&Arc<NotificationEngine>, Refused<E>> {
        let engine = self.notifications.native_engine();
        engine.ok_or(Refused::Said(E::EXTERNAL))
    }

    /// What is done with the notifications of this daemon is done, and told, also when its
    /// caller does not wait for it.
    async fn change<T, E, F>(
        &self,
        change: impl FnOnce(Arc<NotificationEngine>) -> F,
    ) -> Answer<T, E>
    where
        T: Send + 'static,
        E: External,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let engine = Arc::clone(self.engine()?);
        self.work.change(change(engine)).await
    }

    async fn end(&self) -> Result<()> {
        self.work.finish(END).await;
        close_store(self.notifications.native_engine()).await
    }
}

async fn close_store(engine: Option<&Arc<NotificationEngine>>) -> Result<()> {
    let Some(engine) = engine else {
        return Ok(());
    };
    let closed = engine.shutdown().await;
    closed.context("drain notification store on shutdown")
}

impl api::Handler for NotificationDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<NotificationSnapshot, Never> {
        Ok(self.state.notification_snapshot().await)
    }

    async fn toggle_panel(&self, (): (), _: Asker) -> Answer<(), Never> {
        let notifications = Arc::clone(&self.notifications);
        let toggle = async move { notifications.toggle_panel().await };
        self.work.change(toggle).await
    }

    async fn notify_update(&self, notice: UpdateNotice, _: Asker) -> Answer<(), NotTaken> {
        let notifications = Arc::clone(&self.notifications);
        let notify = async move { notifications.notify_update(notice).await };
        self.work.change(notify).await
    }
}

pub(crate) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = FrameListener::bind(
        &crate::paths::runtime_dir()?,
        api::NotificationDaemon::SOCKET,
    )
    .await?;
    let connection = zbus::connection::Builder::session()
        .build()
        .await
        .context("connect to the session bus")?;
    let state = StateStore::with(native);
    let external = env::var("BAR_DAEMON_NOTIFICATION_BACKEND")
        .is_ok_and(|backend| backend.eq_ignore_ascii_case("swaync"));
    let notifications = if external {
        NotificationService::swaync()
    } else {
        // Also before the store: it would be made for nothing.
        ensure_no_server(&connection).await?;
        let engine = NotificationEngine::open(state.clone(), notification_database_path())
            .await
            .context("initialize native notification engine")?;
        if let Err(error) = become_server(&connection, &engine).await {
            return close_store(Some(&engine)).await.and(Err(error));
        }
        NotificationService::native(engine)
    };
    let tasks = MonitorTasks::notifications(state.clone(), Arc::clone(&notifications), connection);
    let daemon = Arc::new(NotificationDaemon::new(state, notifications));
    tracing::info!(socket = %listener.path().display(), external, "notification-daemon started");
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

fn taken() -> String {
    format!("another daemon owns {BUS_NAME}; stop it before starting notification-daemon")
}

async fn ensure_no_server(connection: &zbus::Connection) -> Result<()> {
    let bus = DBusProxy::new(connection).await?;
    ensure!(!bus.name_has_owner(BUS_NAME.try_into()?).await?, taken());
    Ok(())
}

/// The name comes last: who finds it can send a notification at once.
async fn become_server(
    connection: &zbus::Connection,
    engine: &Arc<NotificationEngine>,
) -> Result<()> {
    let server = NotificationServer::new(Arc::clone(engine));
    let exported = connection.object_server().at(OBJECT_PATH, server).await;
    exported.context("export notification server interface")?;
    let reply = connection
        .request_name_with_flags(BUS_NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await;
    match reply {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(()),
        Ok(_) | Err(zbus::Error::NameTaken) => anyhow::bail!(taken()),
        Err(error) => Err(error).context("D-Bus failed while claiming the notification name"),
    }
}
