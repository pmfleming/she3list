//! `compositor-daemon`: its socket, its methods, and its end. It belongs to one session of the
//! compositor, and ends with it.
use std::{sync::Arc, time::Duration};

use anyhow::Result;
use bar_api::compositor::{
    self as api, CompositorSnapshot,
    displays::{
        self, DisplayPolicy, DisplayPolicyState, NotChanged, focus,
        layout::{Preview, Token},
        profiles,
    },
    workspaces::{
        self, Close, CloseRecord, Command, Create, Done, FocusRequest, Here, Lease, Lookup,
        NotDone, Placement, Recorded, Reservation,
    },
};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, FrameLimits, FrameListener, States},
};

use super::{tasks::MonitorTasks, work::Work};
use crate::{
    activity::refusal::refused,
    display_policy::{self, LayoutAction, published},
    state::StateStore,
    workspace::Service,
};

#[cfg(test)]
mod tests;

/// Longer than every wait of a method for the compositor.
const END: Duration = Duration::from_secs(60);

/// The daemon as its callers meet it.
struct CompositorDaemon {
    state: StateStore,
    work: Work,
}

shelllist_daemon_tokio::serve_tables! {
    service: CompositorDaemon;
    daemon: api::CompositorDaemon;
    tables: [api, api::workspaces, api::displays];
    enter: entered;
}

impl CompositorDaemon {
    fn new(state: StateStore) -> Self {
        let work = state.workspace_lifecycle.work.clone();
        Self { state, work }
    }

    async fn entered(&self) -> Option<impl Sized + use<>> {
        self.work.begin()
    }

    /// A change of the workspaces. It is done, and told, also when its caller does not wait.
    async fn workspaces<T, F>(&self, change: impl FnOnce(Arc<Service>) -> F) -> Answer<T, NotDone>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let service = Arc::clone(&self.state.workspace_lifecycle);
        self.work.change(change(service)).await
    }

    /// The same for the displays. It answers the state that it led to.
    async fn displays<F>(
        &self,
        change: impl FnOnce(StateStore) -> F,
    ) -> Answer<DisplayPolicyState, NotChanged>
    where
        F: Future<Output = Result<display_policy::DisplayPolicyState>> + Send + 'static,
    {
        let changed = self.work.change(change(self.state.clone())).await;
        changed.map(published)
    }

    async fn layout(&self, action: LayoutAction) -> Answer<DisplayPolicyState, NotChanged> {
        let change = |state| async move { display_policy::layout_action(action, &state).await };
        self.displays(change).await
    }

    async fn focus_rules(
        &self,
        values: Option<focus::Values>,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        let change = |state| async move { display_policy::focus::action(values, &state).await };
        self.displays(change).await
    }
}

impl api::Handler for CompositorDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<CompositorSnapshot, Never> {
        Ok(self.state.compositor_snapshot().await)
    }

    async fn work_area_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<api::WorkAreaChanged>, Never> {
        self.state.watch_work_area().await
    }

    async fn preferences_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<api::PreferencesChanged>, Never> {
        self.state.watch().await
    }
}

impl workspaces::Handler for CompositorDaemon {
    type Caller = Asker;

    async fn focus(&self, request: FocusRequest, _: Asker) -> Answer<(), NotDone> {
        self.workspaces(|it| async move { it.focus(&request).await })
            .await
    }

    async fn run(&self, command: Command, _: Asker) -> Answer<Done, NotDone> {
        self.workspaces(|it| async move { it.command(command).await })
            .await
    }

    async fn context(&self, monitor: Option<String>, _: Asker) -> Answer<Here, NotDone> {
        let here = self.state.workspace_lifecycle.context(monitor.as_deref());
        here.await.map_err(refused)
    }

    async fn create(&self, request: Create, _: Asker) -> Answer<Reservation, NotDone> {
        self.workspaces(|it| async move { it.create(request).await })
            .await
    }

    async fn close(&self, request: Close, _: Asker) -> Answer<CloseRecord, NotDone> {
        self.workspaces(|it| async move { it.close(request).await })
            .await
    }

    async fn place(&self, request: Placement, _: Asker) -> Answer<(), NotDone> {
        self.workspaces(|it| async move { it.place(request).await })
            .await
    }

    async fn release(&self, lease: Lease, _: Asker) -> Answer<(), NotDone> {
        self.workspaces(|it| async move { it.release(lease).await })
            .await
    }

    async fn operation(&self, query: Lookup, _: Asker) -> Answer<Recorded, NotDone> {
        let recorded = self.state.workspace_lifecycle.operation(&query).await;
        recorded.map_err(refused)
    }

    async fn workspaces_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<workspaces::WorkspacesChanged>, Never> {
        self.state.watch().await
    }
}

impl displays::Handler for CompositorDaemon {
    type Caller = Asker;

    async fn set_policy(
        &self,
        policy: DisplayPolicy,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.displays(|state| async move { display_policy::set(policy, &state).await })
            .await
    }

    async fn set_focus(
        &self,
        values: focus::Values,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.focus_rules(Some(values)).await
    }

    async fn reset_focus(&self, (): (), _: Asker) -> Answer<DisplayPolicyState, NotChanged> {
        self.focus_rules(None).await
    }

    async fn edit_profiles(
        &self,
        request: profiles::Request,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.displays(|state| async move { display_policy::profile_action(request, &state).await })
            .await
    }

    async fn preview_layout(
        &self,
        preview: Preview,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.layout(LayoutAction::Preview(preview)).await
    }

    async fn confirm_layout(
        &self,
        token: Token,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.layout(LayoutAction::Confirm(token.id)).await
    }

    async fn revert_layout(
        &self,
        token: Token,
        _: Asker,
    ) -> Answer<DisplayPolicyState, NotChanged> {
        self.layout(LayoutAction::Revert(token.id)).await
    }

    async fn displays_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<displays::DisplaysChanged>, Never> {
        self.state.watch().await
    }
}

/// Why the daemon ends by itself. The user manager starts it again.
async fn failed(state: &StateStore, tasks: &MonitorTasks) -> anyhow::Error {
    tokio::select! {
        biased;
        // The next daemon is for the next session. A monitor that ended with the session says
        // less.
        error = state.compositor_failure() => error,
        error = tasks.failure() => error,
    }
}

pub(crate) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener =
        FrameListener::bind(&crate::paths::runtime_dir()?, api::CompositorDaemon::SOCKET).await?;
    let state = StateStore::with(native);
    let tasks = MonitorTasks::compositor(state.clone());
    let daemon = Arc::new(CompositorDaemon::new(state.clone()));
    tracing::info!(socket = %listener.path().display(), "compositor-daemon started");
    let mut failure = None;
    let stop = async {
        tokio::select! {
            () = shutdown.wait() => {}
            error = failed(&state, &tasks) => failure = Some(error),
        }
    };
    let served = listener
        .serve(daemon.clone(), FrameLimits::default(), stop)
        .await;
    daemon.work.finish(END).await;
    tasks.shutdown().await;
    failure.map_or(served, Err)
}
