//! `power-daemon`: its socket, its methods, and its end.
use std::{sync::Arc, time::Duration};

use anyhow::Result;
use bar_api::power::{self as api, PowerSnapshot};
use futures::FutureExt as _;
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, Caller, FrameLimits, FrameListener},
};

use super::{tasks::MonitorTasks, work::Work};
use crate::{component::Component, state::StateStore};

mod battery;
mod operations;
mod profile;
mod sleep;
#[cfg(test)]
mod tests;

/// Longer than every wait of a method for another program, and shorter than the patience of
/// the service manager.
const END: Duration = Duration::from_secs(60);

/// The daemon as its callers meet it.
struct PowerDaemon {
    state: StateStore,
    battery: battery::Battery,
    operations: operations::Operations,
    work: Work,
}

shelllist_daemon_tokio::serve_tables! {
    service: PowerDaemon;
    daemon: api::PowerDaemon;
    tables: [api, api::battery, api::operations, api::profile, api::sleep];
    enter: entered;
    gone: release;
}

impl PowerDaemon {
    fn new(state: StateStore) -> Self {
        let work = Work::default();
        let battery = battery::Battery::new(state.clone());
        let changing = battery.clone();
        let operations = operations::Operations::new(work.clone(), move |change| {
            let battery = changing.clone();
            async move { battery.change(change).await }.boxed()
        });
        Self {
            battery,
            operations,
            state,
            work,
        }
    }

    async fn entered(&self) -> Option<impl Sized + use<>> {
        self.work.begin()
    }

    async fn release(&self, caller: &Caller) {
        self.operations.release(caller.id());
    }

    async fn end(&self) {
        self.work.close();
        self.operations.cancel_all();
        self.work.finish(END).await;
    }
}

impl api::Handler for PowerDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<PowerSnapshot, Never> {
        Ok(self.state.power_snapshot().await)
    }
}

pub(super) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener =
        FrameListener::bind(&crate::paths::runtime_dir()?, api::PowerDaemon::SOCKET).await?;
    let mut state = StateStore::for_component(Component::Power);
    state.native = native;
    let notifications = crate::activity::notifications::service::NotificationService::remote();
    let tasks = MonitorTasks::power(state.clone(), &notifications);
    let daemon = Arc::new(PowerDaemon::new(state));
    tracing::info!(socket = %listener.path().display(), "power-daemon started");
    let served = listener.serve(daemon.clone(), FrameLimits::default(), shutdown.wait());
    let served = served.await;
    daemon.end().await;
    tasks.shutdown().await;
    served
}
