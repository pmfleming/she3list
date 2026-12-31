use std::sync::Arc;

pub(crate) use crate::protocol::{decode_request, error, success, unsupported_method};
use crate::{
    activity::{ActivityService, notifications::service::NotificationService},
    component::Component,
    media::MediaService,
    protocol,
    state::StateStore,
};
use bar_api::{SnapshotParams, status, stream};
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
mod audio;
mod battery;
mod effects;
mod notifications;
mod sleep;
#[cfg(test)]
mod tests;
mod updates;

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

    async fn theme(&self, method: &str, params: Value) -> Value {
        let request = match decode_request::<crate::theme::ThemeRequest>(params, method) {
            Ok(request) => request,
            Err(error) => return error,
        };
        let roles = match request.resolve() {
            Ok(roles) => roles,
            Err(message) => return error("validation-error", message),
        };
        let response = crate::theme::reply(&roles);
        if method == "theme.configure" {
            self.state.update_theme(roles).await;
        }
        response
    }

    /// Serves a method as `owner`; methods owned elsewhere are unsupported.
    async fn dispatch_for(&self, owner: Component, method: &str, params: Value) -> Value {
        let response = match (method, owner) {
            ("bar.snapshot", _) => self.snapshot(params).await,
            (_, Component::Bar) => self.route_bar(method, params).await,
            (_, Component::Power) => self.route_power(method, params).await,
            (_, Component::Compositor) => self.route_compositor(method, params).await,
            (_, Component::Activity) => match self.activity.as_ref() {
                Some(activity) if Component::method_owner(method) == Component::Activity => {
                    activity.dispatch(method, params).await
                }
                _ => unsupported_method(method),
            },
            (_, Component::Notifications) => {
                if Component::method_owner(method) == Component::Notifications {
                    self.notifications.dispatch(method, params).await
                } else {
                    unsupported_method(method)
                }
            }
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

    async fn route_bar(&self, method: &str, params: Value) -> Value {
        match method {
            method if status::Method::parse(method).is_some() => {
                answer!(status, &self.effects, method, params)
            }
            "theme.configure" | "theme.resolve" => self.theme(method, params).await,
            method if protocol::audio_wire::Method::parse(method).is_some() => {
                audio::dispatch(self, method, params).await
            }
            "brightness.adjust" => self.effects.brightness_adjust(params).await,
            "brightness.set" => self.effects.brightness_set(params).await,
            "updates.refresh" => self.effects.updates_refresh().await,
            "updates.getOverview"
            | "updates.readLog"
            | "updates.queryHistory"
            | "updates.listGenerations"
            | "updates.getGeneration"
            | "updates.getPackagePolicy"
            | "updates.setPackagePolicy"
            | "updates.runAction" => updates::dispatch(method, params).await,
            _ => unsupported_method(method),
        }
    }

    async fn route_power(&self, method: &str, params: Value) -> Value {
        match method {
            method if method.starts_with("battery.") => self.battery.dispatch(method, params).await,
            "powerProfile.set" => self.effects.power_profile_set(params).await,
            "powerProfile.resumeAutomatic" => self.effects.power_profile_resume_automatic().await,
            "powerProfile.setBatteryAware" => {
                self.effects.power_profile_set_battery_aware(params).await
            }
            "powerProfile.setActionEnabled" => {
                self.effects.power_profile_set_action_enabled(params).await
            }
            method if method.starts_with("powerSleep.") => {
                sleep::dispatch(&self.state, method, params).await
            }
            _ => unsupported_method(method),
        }
    }

    async fn route_compositor(&self, method: &str, params: Value) -> Value {
        match method {
            "workspace.focus" => self.effects.focus_workspace(params).await,
            method if method.starts_with("workspace.") => {
                self.state
                    .workspace_lifecycle
                    .dispatch(method, params)
                    .await
            }
            "displayProfiles.set" => crate::protocol::display_wire::reply(
                crate::display_policy::profile_action(params, &self.state).await,
                crate::protocol::display_wire::Failure::Layout,
            ),
            "displayPolicy.set" => self.effects.display_policy_set(params).await,
            "displayFocus.set" | "displayFocus.reset" => {
                self.effects.display_focus(method, params).await
            }
            "displayLayout.preview" | "displayLayout.confirm" | "displayLayout.revert" => {
                self.effects.display_layout(method, params).await
            }
            _ => unsupported_method(method),
        }
    }
}
