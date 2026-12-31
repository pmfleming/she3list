use std::sync::Arc;

pub(crate) use crate::protocol::{decode_request, error, success, unsupported_method};
use crate::{
    activity::{ActivityService, notifications::service::NotificationService},
    component::Component,
    media::MediaService,
    protocol,
    state::StateStore,
};
use bar_api::{SnapshotParams, displays, power, status, stream};
use serde_json::Value;

macro_rules! request {
    ($params:expr, $request:ty, $method:literal) => {
        match super::decode_request::<$request>($params, $method) {
            Ok(request) => request,
            Err(response) => return response,
        }
    };
}

/// Serves a method that a module of `bar-api` declares.
macro_rules! answer {
    ($module:path, $handler:expr, $method:expr, $params:expr) => {{
        use $module as module;
        match module::Request::decode($method, $params) {
            Ok(request) => protocol::answer(request.dispatch($handler, None).await),
            Err(error) => protocol::refuse($method, error),
        }
    }};
}

mod activity;
mod battery;
mod display;
mod effects;
mod notifications;
mod sleep;
#[cfg(test)]
mod tests;
mod updates;

pub(crate) use self::battery::apply_policy;
use self::{
    activity::ActivityApi, battery::BatteryApi, effects::DesktopEffects,
    notifications::NotificationApi,
};

#[cfg(test)]
pub(crate) const BUS_NAME: &str = "org.laufan.BarStatusDaemon";
pub(crate) use bar_api::{INTERFACE, OBJECT_PATH};

pub(crate) struct ApiService {
    state: StateStore,
    /// The owner this process serves; `None` serves every owner's methods
    /// (in-process tests).
    owner: Option<Component>,
    activity: Option<ActivityApi>,
    battery: BatteryApi,
    effects: DesktopEffects,
    notifications: NotificationApi,
}

impl ApiService {
    pub(crate) fn new(
        state: StateStore,
        activity: impl Into<Option<Arc<ActivityService>>>,
        notifications: Arc<NotificationService>,
        media: MediaService,
        brightness: crate::brightness::BrightnessService,
    ) -> Self {
        Self {
            activity: activity
                .into()
                .map(|activity| ActivityApi::new(state.clone(), activity)),
            battery: BatteryApi::new(state.clone()),
            effects: DesktopEffects::new(state.clone(), media, brightness),
            notifications: NotificationApi::new(notifications),
            owner: None,
            state,
        }
    }

    pub(crate) fn without_audio(
        state: StateStore,
        activity: Option<Arc<ActivityService>>,
        notifications: Arc<NotificationService>,
        media: MediaService,
        brightness: crate::brightness::BrightnessService,
    ) -> Self {
        Self {
            activity: activity.map(|activity| ActivityApi::new(state.clone(), activity)),
            battery: BatteryApi::new(state.clone()),
            effects: DesktopEffects::without_audio(state.clone(), media, brightness),
            notifications: NotificationApi::new(notifications),
            owner: None,
            state,
        }
    }

    pub(crate) fn serving(mut self, owner: Component) -> Self {
        self.owner = Some(owner);
        self
    }

    async fn snapshot(&self, params: Value) -> Value {
        static REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let snapshot_requests_total =
            REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let started = std::time::Instant::now();
        let streams = serde_json::from_value(params).map(|params: SnapshotParams| params.streams);
        let result = match &streams {
            Ok(streams) => self.project_snapshot(streams.as_deref()).await,
            Err(_) => None,
        }
        .unwrap_or_else(|| {
            bar_api::replies::error(
                bar_api::replies::ErrorCode::ValidationError,
                bar_api::snapshot::INVALID_STREAMS,
            )
        });
        tracing::debug!(
            snapshot_requests_total,
            ?streams,
            latency_us = started.elapsed().as_micros() as u64,
            payload_bytes = result.to_string().len(),
            "bar snapshot request"
        );
        result
    }

    /// `None` for a stream that this daemon does not have.
    async fn project_snapshot(&self, streams: Option<&[String]>) -> Option<Value> {
        let streams: Vec<_> = match streams {
            Some(names) => {
                let owned = |name: &&String| self.state.owns_stream(name);
                let find = |name| Some(name).filter(owned).and_then(|name| stream::find(name));
                names.iter().map(find).collect::<Option<_>>()?
            }
            None => {
                let owned = |stream: &&stream::Stream| self.state.owns_stream(stream.name);
                stream::all().filter(owned).collect()
            }
        };
        let project = |snapshot: &_| {
            let states = streams.iter();
            bar_api::snapshot::reply(
                states.map(|stream| (*stream, protocol::read_wire::project(stream, snapshot))),
            )
        };
        Some(self.state.read(project).await)
    }

    /// Serves a method as `owner`; methods owned elsewhere are unsupported.
    async fn dispatch_for(&self, owner: Component, method: &str, params: Value) -> Value {
        let response = match Route::find(owner, method) {
            Some(route) => self.answer(route, method, params).await,
            None => unsupported_method(method),
        };
        // Cached projections already captured health + publication atomically.
        // Never overlay a later failure onto an older stamped read.
        if matches!(method, "bar.snapshot" | "theme.resolve") {
            response
        } else {
            self.state
                .reconcile_reply(self.state.fence_reply(response))
                .await
        }
    }

    /// Serves a method as this process's owner.
    pub(crate) async fn dispatch(&self, method: &str, params: Value) -> Value {
        let owner = self
            .owner
            .unwrap_or_else(|| Component::method_owner(method));
        self.dispatch_for(owner, method, params).await
    }

    pub(crate) async fn dispatch_power(&self, method: &str, params: Value) -> Value {
        self.dispatch_for(Component::Power, method, params).await
    }

    async fn answer(&self, route: Route, method: &str, params: Value) -> Value {
        match route {
            Route::Snapshot => self.snapshot(params).await,
            Route::Status => answer!(status, &self.effects, method, params),
            Route::RefreshUpdates => self.effects.updates_refresh().await,
            Route::Updates => updates::dispatch(method, params).await,
            Route::Battery => answer!(power::battery, &self.battery, method, params),
            Route::PowerProfile => answer!(power::profile, &self.effects, method, params),
            Route::Sleep => {
                answer!(power::sleep, &sleep::SleepApi(&self.state), method, params)
            }
            Route::FocusWorkspace => self.effects.focus_workspace(params).await,
            Route::Workspace => {
                self.state
                    .workspace_lifecycle
                    .dispatch(method, params)
                    .await
            }
            Route::Displays => display::answer(&self.state, method, params).await,
            Route::Activity => match self.activity.as_ref() {
                Some(activity) => activity.dispatch(method, params).await,
                None => unsupported_method(method),
            },
            Route::Notifications => self.notifications.dispatch(method, params).await,
        }
    }
}

/// Who serves a method inside a daemon.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Route {
    Snapshot,
    Status,
    RefreshUpdates,
    Updates,
    Battery,
    PowerProfile,
    Sleep,
    FocusWorkspace,
    Workspace,
    Displays,
    Activity,
    Notifications,
}

impl Route {
    /// `None` for what the daemon `owner` does not answer. This only looks: a method
    /// without parameters acts whenever it is sent, so a test must not send it.
    pub(crate) fn find(owner: Component, method: &str) -> Option<Self> {
        let is = |table: &[&str]| table.contains(&method);
        Some(match owner {
            _ if method == "bar.snapshot" => Self::Snapshot,
            Component::Bar if is(status::METHODS) => Self::Status,
            Component::Bar if method == "updates.refresh" => Self::RefreshUpdates,
            Component::Bar if is(updates::METHODS) => Self::Updates,
            Component::Power if is(power::battery::METHODS) => Self::Battery,
            Component::Power if is(power::profile::METHODS) => Self::PowerProfile,
            Component::Power if is(power::sleep::METHODS) => Self::Sleep,
            Component::Compositor if method == "workspace.focus" => Self::FocusWorkspace,
            Component::Compositor if method.starts_with("workspace.") => Self::Workspace,
            Component::Compositor if is(displays::METHODS) => Self::Displays,
            Component::Activity if is(bar_api::activity::METHODS) => Self::Activity,
            Component::Notifications if is(bar_api::notifications::METHODS) => Self::Notifications,
            _ => return None,
        })
    }
}
