use std::sync::Arc;

use anyhow::{Context, Result};
use zbus::connection;

use crate::{
    api::{ApiService, OBJECT_PATH},
    media::MediaService,
    state::StateStore,
};

use self::{subscriptions::BarDaemon, tasks::MonitorTasks};

mod activity;
mod notifications;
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

async fn claim_name(
    connection: &zbus::Connection,
    component: crate::component::Component,
) -> Result<()> {
    use zbus::fdo::{RequestNameFlags, RequestNameReply};
    let name = component.bus_name();
    let reply = connection
        .request_name_with_flags(name, RequestNameFlags::DO_NOT_QUEUE)
        .await
        .with_context(|| format!("claim exclusive {name} before initializing persistent stores"))?;
    anyhow::ensure!(
        reply == RequestNameReply::PrimaryOwner,
        "another daemon owns {name}; stop it before starting {}",
        component.name()
    );
    Ok(())
}

async fn reserve_startup(
    connection: &zbus::Connection,
    component: crate::component::Component,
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
    let name = component.bus_name();
    anyhow::ensure!(
        !bus.name_has_owner(name.try_into()?).await?,
        "another daemon owns {name}"
    );
    Ok(())
}

type ApiFactory = fn(StateStore, MediaService, crate::brightness::BrightnessService) -> ApiService;
type Spawn = fn(tasks::Inputs) -> MonitorTasks;
struct Assembly {
    component: crate::component::Component,
    api: ApiFactory,
    spawn: Spawn,
}
pub(crate) async fn run_component(
    component: crate::component::Component,
    native: bar_native_api::NativeProviders,
) -> Result<()> {
    use crate::component::Component;
    match component {
        Component::Power => return power::run(native).await,
        Component::Activity => return activity::run(native).await,
        Component::Notifications => return notifications::run(native).await,
        _ => {}
    }
    let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
    let (api, spawn): (ApiFactory, Spawn) = match component {
        Component::Bar => (ApiService::new, MonitorTasks::bar),
        Component::Compositor => (ApiService::without_audio, MonitorTasks::compositor),
        _ => unreachable!("it runs by itself"),
    };
    run(
        Assembly {
            component,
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
    // Claim component ownership before opening persistent stores.
    let connection = connection::Builder::session()
        .build()
        .await
        .context("start bar-daemon D-Bus connection")?;
    // A private reservation serializes store startup without advertising readiness.
    reserve_startup(&connection, component).await?;
    serve(assembly, state, connection, shutdown).await
}

/// Export the interface and claim the name, which is the readiness boundary.
async fn publish(
    connection: &zbus::Connection,
    component: crate::component::Component,
    daemon: BarDaemon,
) -> Result<()> {
    connection
        .object_server()
        .at(OBJECT_PATH, daemon)
        .await
        .context("export bar-daemon interface")?;
    claim_name(connection, component).await
}

/// Serve clients until a stop signal or a failure.
async fn serve(
    assembly: Assembly,
    state: StateStore,
    connection: zbus::Connection,
    shutdown: shelllist_daemon_tokio::Shutdown,
) -> Result<()> {
    let component = assembly.component;
    let media = MediaService::default();
    let brightness = crate::brightness::BrightnessService::new(state.clone());
    let api = (assembly.api)(state.clone(), media.clone(), brightness.clone());
    let daemon = BarDaemon::new(api.serving(component), state.clone());
    let subscriptions = Arc::clone(&daemon.subscriptions);
    if let Err(error) = publish(&connection, component, daemon).await {
        subscriptions.shutdown().await;
        return Err(error);
    }
    let tasks = (assembly.spawn)(tasks::Inputs {
        state: state.clone(),
        media,
        brightness,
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
