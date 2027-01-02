use std::{env, sync::Arc};

use anyhow::{Context, Result};
use zbus::connection;

use crate::{
    activity::notifications,
    api::{ApiService, OBJECT_PATH},
    media::MediaService,
    state::StateStore,
};

use self::{subscriptions::BarDaemon, tasks::MonitorTasks};

mod activity;
mod owner;
#[cfg(test)]
#[path = "../../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;
mod power;
mod search;
mod socket;
mod subscriptions;
mod tasks;
#[cfg(test)]
mod test_socket;
mod work;

async fn claim_names(
    connection: &zbus::Connection,
    component: crate::component::Component,
    native_notifications: bool,
) -> Result<()> {
    use zbus::fdo::{RequestNameFlags, RequestNameReply};
    for name in std::iter::once(component.bus_name())
        .chain(native_notifications.then_some(notifications::server::BUS_NAME))
    {
        let reply = connection
            .request_name_with_flags(name, RequestNameFlags::DO_NOT_QUEUE)
            .await
            .with_context(|| {
                format!("claim exclusive {name} before initializing persistent stores")
            })?;
        anyhow::ensure!(
            reply == RequestNameReply::PrimaryOwner,
            "another daemon owns {name}; stop it before starting {}",
            component.name()
        );
    }
    Ok(())
}

async fn reserve_startup(
    connection: &zbus::Connection,
    component: crate::component::Component,
    native_notifications: bool,
) -> Result<()> {
    use zbus::fdo::{RequestNameFlags, RequestNameReply};
    let reservation = format!("{}.Starting", component.bus_name());
    let reply = connection
        .request_name_with_flags(reservation.as_str(), RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    anyhow::ensure!(
        reply == RequestNameReply::PrimaryOwner,
        "{} startup is already in progress",
        component.name()
    );
    let bus = zbus::fdo::DBusProxy::new(connection).await?;
    for name in std::iter::once(component.bus_name())
        .chain(native_notifications.then_some(notifications::server::BUS_NAME))
    {
        anyhow::ensure!(
            !bus.name_has_owner(name.try_into()?).await?,
            "another daemon owns {name}"
        );
    }
    Ok(())
}

struct Services {
    notification_engine: Option<Arc<notifications::engine::NotificationEngine>>,
    notification_service: Arc<notifications::service::NotificationService>,
}
type Build = fn(StateStore) -> futures::future::BoxFuture<'static, Result<Services>>;
type ApiFactory = fn(
    StateStore,
    Arc<notifications::service::NotificationService>,
    MediaService,
    crate::brightness::BrightnessService,
) -> ApiService;
type Spawn = fn(tasks::Inputs) -> MonitorTasks;
struct Assembly {
    component: crate::component::Component,
    build: Build,
    api: ApiFactory,
    spawn: Spawn,
}
fn basic_services(_: StateStore) -> futures::future::BoxFuture<'static, Result<Services>> {
    Box::pin(async {
        Ok(Services {
            notification_engine: None,
            notification_service: notifications::service::NotificationService::remote(),
        })
    })
}
fn notification_services(
    state: StateStore,
) -> futures::future::BoxFuture<'static, Result<Services>> {
    Box::pin(async move {
        let engine = if !env::var("BAR_DAEMON_NOTIFICATION_BACKEND")
            .is_ok_and(|v| v.eq_ignore_ascii_case("swaync"))
        {
            Some(
                notifications::engine::NotificationEngine::open(
                    state,
                    crate::activity::config::notification_database_path(),
                )
                .await
                .context("initialize native notification engine")?,
            )
        } else {
            None
        };
        let service = match &engine {
            Some(engine) => notifications::service::NotificationService::native(engine.clone()),
            None => notifications::service::NotificationService::swaync(),
        };
        Ok(Services {
            notification_engine: engine,
            notification_service: service,
        })
    })
}
pub(crate) async fn run_component(
    component: crate::component::Component,
    native: bar_native_api::NativeProviders,
) -> Result<()> {
    use crate::component::Component;
    match component {
        Component::Power => return power::run(native).await,
        Component::Activity => return activity::run(native).await,
        _ => {}
    }
    let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
    let (build, api, spawn): (Build, ApiFactory, Spawn) = match component {
        Component::Bar => (basic_services, ApiService::new, MonitorTasks::bar),
        Component::Power | Component::Activity => unreachable!("it runs by itself"),
        Component::Compositor => (
            basic_services,
            ApiService::without_audio,
            MonitorTasks::compositor,
        ),
        Component::Notifications => (
            notification_services,
            ApiService::without_audio,
            MonitorTasks::notifications,
        ),
    };
    run(
        Assembly {
            component,
            build,
            api,
            spawn,
        },
        native,
        shutdown,
    )
    .await
}
async fn run(
    assembly: Assembly,
    native: bar_native_api::NativeProviders,
    shutdown: shelllist_daemon_tokio::Shutdown,
) -> Result<()> {
    let component = assembly.component;
    let mut state = StateStore::for_component(component);
    state.native = native;
    let native_notifications = component == crate::component::Component::Notifications
        && !env::var("BAR_DAEMON_NOTIFICATION_BACKEND")
            .is_ok_and(|value| value.eq_ignore_ascii_case("swaync"));
    // Claim component ownership before opening persistent stores.
    let connection = connection::Builder::session()
        .build()
        .await
        .context("start bar-daemon D-Bus connection")?;
    // A private reservation serializes store startup without advertising readiness.
    reserve_startup(&connection, component, native_notifications).await?;
    let services = (assembly.build)(state.clone()).await?;
    let engine = services.notification_engine.clone();
    let served = serve(
        assembly,
        state,
        services,
        connection,
        native_notifications,
        shutdown,
    )
    .await;
    close_store(served, engine).await
}

/// Closes the store, however serving ended. The first error is returned.
async fn close_store(
    served: Result<()>,
    engine: Option<Arc<notifications::engine::NotificationEngine>>,
) -> Result<()> {
    let Some(engine) = engine else {
        return served;
    };
    let closed = engine.shutdown().await;
    served.and(closed.context("drain notification store on shutdown"))
}

/// Export the interfaces and claim the names, which is the readiness boundary:
/// the stores and every interface exist before a client can find them.
async fn publish(
    connection: &zbus::Connection,
    component: crate::component::Component,
    native_notifications: bool,
    daemon: BarDaemon,
    engine: Option<Arc<notifications::engine::NotificationEngine>>,
    notifications: &Arc<notifications::service::NotificationService>,
) -> Result<()> {
    connection
        .object_server()
        .at(OBJECT_PATH, daemon)
        .await
        .context("export bar-daemon interface")?;
    if let Some(engine) = engine {
        connection
            .object_server()
            .at(
                notifications::server::OBJECT_PATH,
                notifications::server::NotificationServer::new(engine),
            )
            .await
            .context("export notification server interface")?;
    }
    if component == crate::component::Component::Notifications {
        connection
            .object_server()
            .at(
                OBJECT_PATH,
                notifications::service::InternalNotifications(Arc::clone(notifications)),
            )
            .await?;
    }
    claim_names(connection, component, native_notifications).await
}

/// Serve clients until a stop signal or a failure. The caller closes the stores.
async fn serve(
    assembly: Assembly,
    state: StateStore,
    Services {
        notification_engine,
        notification_service,
    }: Services,
    connection: zbus::Connection,
    native_notifications: bool,
    shutdown: shelllist_daemon_tokio::Shutdown,
) -> Result<()> {
    let component = assembly.component;
    let media = MediaService::default();
    let brightness = crate::brightness::BrightnessService::new(state.clone());
    let api = (assembly.api)(
        state.clone(),
        Arc::clone(&notification_service),
        media.clone(),
        brightness.clone(),
    );
    let daemon = BarDaemon::new(api.serving(component), state.clone());
    let subscriptions = Arc::clone(&daemon.subscriptions);
    if let Err(error) = publish(
        &connection,
        component,
        native_notifications,
        daemon,
        notification_engine,
        &notification_service,
    )
    .await
    {
        subscriptions.shutdown().await;
        return Err(error);
    }
    let tasks = (assembly.spawn)(tasks::Inputs {
        state: state.clone(),
        notifications: notification_service,
        media,
        brightness,
        connection: connection.clone(),
    });

    tracing::info!(
        bus_name = component.bus_name(),
        object_path = OBJECT_PATH,
        "bar-daemon started"
    );
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let mut listener = tokio::spawn(socket::listen(connection, component, async {
        let _ = stopped.await;
    }));
    let (mut result, joined) = tokio::select! {
        () = shutdown.wait() => (Ok(()), false),
        error = tasks.failure() => (Err(error), false),
        error = state.compositor_failure(), if component.owns_stream(crate::protocol::stream::WORKSPACES) => (Err(error), false),
        result = &mut listener => (result.context("join bar socket listener").and_then(|r| r), true),
    };
    let _ = stop.send(());
    if !joined {
        result = result.and(
            listener
                .await
                .context("join bar socket shutdown")
                .and_then(|r| r),
        );
    }
    subscriptions.shutdown().await;
    tasks.shutdown().await;
    result
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_start_still_closes_the_store() {
        let root = tempfile::tempdir().unwrap();
        let history = root.path().join("history.db");
        let open = || {
            notifications::engine::NotificationEngine::persistent(
                StateStore::default(),
                history.clone(),
            )
        };
        let engine = open().await.unwrap();
        let served = Err(anyhow::anyhow!("export refused"));
        let error = close_store(served, Some(engine.clone())).await.unwrap_err();
        assert_eq!(error.to_string(), "export refused");
        // Its lock is free while the old handle still exists.
        open().await.unwrap().shutdown().await.unwrap();

        // The worker of this one has ended, so the next request to it fails.
        let error = close_store(Ok(()), Some(engine)).await.unwrap_err();
        assert_eq!(error.to_string(), "drain notification store on shutdown");
    }
}
