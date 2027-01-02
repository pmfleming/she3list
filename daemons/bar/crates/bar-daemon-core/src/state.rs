use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use bar_api::{
    activity::{ActivityChanged, location::TimezoneChanged},
    compositor::{
        PreferencesChanged, WorkAreaChanged, displays::DisplaysChanged,
        workspaces::WorkspacesChanged,
    },
    notifications::{active::NotificationActiveChanged, settings::NotificationsChanged},
    power::{
        battery::BatteryChanged,
        profile::PowerProfileChanged,
        sleep::{PowerSleepChanged, SleepPolicyChanged},
    },
    published::Published,
};
use futures::StreamExt as _;
use serde::Serialize;
use serde_json::Value;
use shelllist_daemon_core::{api::Watch, socket::Answer};
use shelllist_daemon_tokio::frames::States;
use std::collections::BTreeMap;
use std::sync::Mutex;
use tokio::sync::RwLock;

mod changes;
mod events;
mod feeds;
mod health;
pub(crate) mod publication;
pub(crate) use changes::Changes;
pub(crate) use events::DomainReceivers;
use events::Source;
pub(crate) use feeds::Stated;

use crate::activity::notifications::model::{NotificationActiveState, NotificationState};
use crate::model::{
    ActivityState, AudioState, BarSnapshot, BatteryState, BrightnessState, MediaState,
    OsdHardwareState, PowerProfileState, PowerSleepState, PreferenceState, SleepOperation,
    TimezoneState, UpdateState, WorkAreaState, WorkspaceState,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DomainEvent {
    pub stream: String,
    /// Shared by every receiver of this publication.
    pub data: Arc<DomainData>,
}

/// One publication's domain data. Subscribers that write it share a single
/// encoding, made by the first of them, outside the snapshot lock.
#[derive(Debug)]
pub(crate) struct DomainData {
    value: Value,
    encoded: std::sync::OnceLock<Arc<serde_json::value::RawValue>>,
    #[cfg(test)]
    pub(crate) encodings: std::sync::atomic::AtomicUsize,
}
impl DomainData {
    pub(crate) fn new(value: Value) -> Arc<Self> {
        Arc::new(Self {
            value,
            encoded: std::sync::OnceLock::new(),
            #[cfg(test)]
            encodings: std::sync::atomic::AtomicUsize::new(0),
        })
    }
    /// The data as JSON text, encoded on first use and shared by all subscribers.
    pub(crate) fn encoded(&self) -> Arc<serde_json::value::RawValue> {
        self.encoded
            .get_or_init(|| {
                #[cfg(test)]
                self.encodings.fetch_add(1, Ordering::Relaxed);
                serde_json::value::to_raw_value(&self.value)
                    .expect("serializable domain data")
                    .into()
            })
            .clone()
    }
}
impl std::ops::Deref for DomainData {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.value
    }
}
impl PartialEq for DomainData {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

/// Subscription-scoped demand belongs to the store, not the worker it gates.
/// Dropping the last token lets an in-flight geometry read be cancelled, and
/// lets demand-driven monitors (OSD hardware) stop polling.
pub(crate) struct Interest(tokio::sync::watch::Sender<usize>);
impl Interest {
    fn register(demand: &tokio::sync::watch::Sender<usize>) -> Self {
        demand.send_modify(|count| *count += 1);
        Self(demand.clone())
    }
}
impl Drop for Interest {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

#[derive(Clone)]
pub(crate) struct StateStore {
    component: Option<crate::component::Component>,
    pub(crate) native: bar_native_api::NativeProviders,
    pub(crate) workspace_lifecycle: Arc<crate::workspace::Service>,
    snapshot: Arc<RwLock<BarSnapshot>>,
    /// Of the streams that still go out as lines of JSON.
    events: Arc<BTreeMap<&'static str, Source>>,
    feeds: Arc<BTreeMap<&'static str, feeds::Feed>>,
    changes: Arc<changes::Counts>,
    failed_monitors: Arc<Mutex<BTreeMap<&'static str, String>>>,
    work_area_demand: tokio::sync::watch::Sender<usize>,
    osd_hardware_demand: tokio::sync::watch::Sender<usize>,
    hyprland_connected: Arc<AtomicBool>,
    compositor_failure: tokio::sync::watch::Sender<Option<shelllist_hyprland::IpcError>>,
    pub(crate) work_area_changed: Arc<tokio::sync::Notify>,
    pub(crate) compositor_changed: Arc<tokio::sync::Notify>,
    pub(crate) display_changed: Arc<tokio::sync::Notify>,
    pub(crate) display_context: Arc<RwLock<crate::display_policy::profiles::Context>>,
}

impl Default for StateStore {
    fn default() -> Self {
        let events = crate::protocol::STREAMS
            .iter()
            .map(|stream| (*stream, Source::new(stream)))
            .collect();
        let feeds = feeds::all();
        let streams = || crate::protocol::STREAMS.iter().chain(feeds.keys()).copied();
        let changes = changes::Counts::of(streams());
        let publications = streams().map(|name| (name, publication::first()));
        let publications = publications.collect();
        Self {
            component: None,
            native: Default::default(),
            workspace_lifecycle: Arc::new(crate::workspace::Service::default()),
            snapshot: Arc::new(RwLock::new(BarSnapshot {
                publications,
                ..Default::default()
            })),
            events: Arc::new(events),
            feeds: Arc::new(feeds),
            changes: Arc::new(changes),
            failed_monitors: Arc::default(),
            work_area_demand: tokio::sync::watch::channel(0).0,
            osd_hardware_demand: tokio::sync::watch::channel(0).0,
            hyprland_connected: Arc::new(AtomicBool::new(false)),
            compositor_failure: tokio::sync::watch::channel(None).0,
            work_area_changed: Arc::new(tokio::sync::Notify::new()),
            compositor_changed: Arc::new(tokio::sync::Notify::new()),
            display_changed: Arc::new(tokio::sync::Notify::new()),
            display_context: Arc::default(),
        }
    }
}

macro_rules! state_updates {
    ($($method:ident($state:ty) => $field:ident, $stream:expr;)*) => {
        $(
            pub(crate) async fn $method(&self, value: $state) {
                self.update(value, $stream, |snapshot| &mut snapshot.$field).await;
            }
        )*
    };
}

impl StateStore {
    pub(crate) fn for_component(component: crate::component::Component) -> Self {
        Self {
            component: Some(component),
            ..Self::default()
        }
    }
    pub(crate) fn component(&self) -> crate::component::Component {
        self.component.unwrap_or(crate::component::Component::Bar)
    }
    pub(crate) fn owns_stream(&self, stream: &str) -> bool {
        self.component.is_none_or(|c| c.owns_stream(stream))
    }
    pub(crate) fn owns_method(&self, method: &str) -> bool {
        self.component.is_none_or(|c| c.owns_method(method))
    }

    /// Read a projection under the snapshot lock without cloning unrelated domains.
    pub(crate) async fn read<T>(&self, project: impl FnOnce(&BarSnapshot) -> T) -> T {
        let snapshot = self.snapshot.read().await;
        if self.failed_monitors.lock().unwrap().is_empty() {
            project(&snapshot)
        } else {
            project(&self.healthy_snapshot(&snapshot))
        }
    }

    #[cfg(test)]
    pub(crate) async fn snapshot(&self) -> BarSnapshot {
        self.healthy_snapshot(&*self.snapshot.read().await)
    }

    /// Receiver registration and initial state share the commit lock. No update
    /// can fall between the initial projection and domain source registration.
    #[cfg(test)]
    pub(crate) async fn snapshot_and_subscribe(&self) -> (BarSnapshot, DomainReceivers) {
        self.snapshot_and_subscribe_domains(crate::protocol::STREAMS)
            .await
    }

    pub(crate) async fn snapshot_and_subscribe_domains(
        &self,
        streams: &[&str],
    ) -> (BarSnapshot, DomainReceivers) {
        let snapshot = self.snapshot.read().await;
        let events = self.subscribe_domains(streams);
        (self.healthy_snapshot(&snapshot), events)
    }

    #[cfg(test)]
    pub(crate) fn subscribe(&self) -> DomainReceivers {
        self.subscribe_domains(crate::protocol::STREAMS)
    }

    /// For what works inside the daemon.
    pub(crate) fn changes(&self, streams: &[&'static str]) -> Changes {
        self.changes.listen(streams)
    }

    /// The state of a stream as its callers get it.
    pub(crate) async fn published<W: Stated>(&self) -> Published<W::Value> {
        self.published_in::<W>(&*self.snapshot.read().await)
    }

    /// What `activity-daemon` has, all at one moment.
    pub(crate) async fn activity_snapshot(&self) -> bar_api::activity::ActivitySnapshot {
        let snapshot = self.snapshot.read().await;
        bar_api::activity::ActivitySnapshot {
            activity: self.published_in::<ActivityChanged>(&snapshot),
            timezone: self.published_in::<TimezoneChanged>(&snapshot),
        }
    }

    /// What `compositor-daemon` has, all at one moment.
    pub(crate) async fn compositor_snapshot(&self) -> bar_api::compositor::CompositorSnapshot {
        let snapshot = self.snapshot.read().await;
        bar_api::compositor::CompositorSnapshot {
            workspaces: self.published_in::<WorkspacesChanged>(&snapshot),
            work_area: self.published_in::<WorkAreaChanged>(&snapshot),
            preferences: self.published_in::<PreferencesChanged>(&snapshot),
            displays: self.published_in::<DisplaysChanged>(&snapshot),
        }
    }

    /// What `notification-daemon` has, all at one moment.
    pub(crate) async fn notification_snapshot(
        &self,
    ) -> bar_api::notifications::NotificationSnapshot {
        let snapshot = self.snapshot.read().await;
        bar_api::notifications::NotificationSnapshot {
            notifications: self.published_in::<NotificationsChanged>(&snapshot),
            active: self.published_in::<NotificationActiveChanged>(&snapshot),
        }
    }

    /// What `power-daemon` has, all at one moment.
    pub(crate) async fn power_snapshot(&self) -> bar_api::power::PowerSnapshot {
        let snapshot = self.snapshot.read().await;
        bar_api::power::PowerSnapshot {
            battery: self.published_in::<BatteryChanged>(&snapshot),
            power_profile: self.published_in::<PowerProfileChanged>(&snapshot),
            power_sleep: self.published_in::<PowerSleepChanged>(&snapshot),
            sleep_policy: self.published_in::<SleepPolicyChanged>(&snapshot),
        }
    }

    fn published_in<W: Stated>(&self, snapshot: &BarSnapshot) -> Published<W::Value> {
        let failures = self.failed_monitors.lock().unwrap();
        let failed = failures.get(W::NAME).map(String::as_str);
        feeds::published::<W>(snapshot, &snapshot.publications[W::NAME], failed)
    }

    /// For who watches a stream. No change can fall between the state and what follows it,
    /// because both are taken under the lock that every change needs.
    pub(crate) async fn watch<W: Stated>(&self) -> Answer<States<W>, W::Refused> {
        self.watch_while::<W>(()).await
    }

    /// The same, with something that is there for as long as somebody watches.
    async fn watch_while<W: Stated>(
        &self,
        held: impl Send + Sync + 'static,
    ) -> Answer<States<W>, W::Refused> {
        let snapshot = self.snapshot.read().await;
        let changes = self.feeds[W::NAME].listen().map(move |change| {
            let _held = &held;
            change
        });
        States::with(&self.published_in::<W>(&snapshot), changes)
    }

    /// The daemon only looks for the work areas while somebody watches them.
    pub(crate) async fn watch_work_area(
        &self,
    ) -> Answer<States<WorkAreaChanged>, <WorkAreaChanged as Watch>::Refused> {
        self.watch_while(Interest::register(&self.work_area_demand))
            .await
    }

    pub(crate) fn subscribe_domains(&self, streams: &[&str]) -> DomainReceivers {
        DomainReceivers(
            streams
                .iter()
                .map(|stream| self.events[stream].subscribe())
                .collect(),
        )
    }

    fn unhealthy(&self, stream: &str, data: &mut Value) {
        if let Some(reason) = self.failed_monitors.lock().unwrap().get(stream) {
            data["available"] = Value::Bool(false);
            data["error"] = Value::String(reason.clone());
        }
    }

    /// Preserve effect receipts verbatim, but capture any live-state observation
    /// separately, under the publication lock. Never stamp the earlier receipt.
    pub(crate) async fn reconcile_reply(&self, response: Value) -> Value {
        if response["ok"] != true {
            return response;
        }
        self.read(|snapshot| crate::protocol::read_wire::reconcile_reply(response, snapshot))
            .await
    }

    pub(crate) fn fence_reply(&self, mut response: Value) -> Value {
        if self.failed_monitors.lock().unwrap().is_empty() {
            return response;
        }
        if let Some(data) = response.get_mut("data") {
            for stream in bar_api::stream::all() {
                if let Some(value) = data.get_mut(stream.snapshot_key) {
                    self.unhealthy(stream.name, value);
                }
                if let Some(value) = data
                    .get_mut("snapshot")
                    .and_then(|snapshot| snapshot.get_mut(stream.snapshot_key))
                {
                    self.unhealthy(stream.name, value);
                }
            }
        }
        response
    }

    fn healthy_snapshot(&self, snapshot: &BarSnapshot) -> BarSnapshot {
        if self.failed_monitors.lock().unwrap().is_empty() {
            return snapshot.clone();
        }
        let mut healthy = snapshot.clone();
        for (stream, reason) in &*self.failed_monitors.lock().unwrap() {
            health::fail(&mut healthy, stream, reason);
        }
        healthy
    }

    /// Sticky until daemon restart. Never blindly restart a policy engine after
    /// a panic: effects/inhibitors may have unknown outcomes. Other domains live.
    pub(crate) async fn monitor_failed(&self, name: &str, streams: &[&'static str], reason: &str) {
        let mut snapshot = self.snapshot.write().await;
        {
            let mut failures = self.failed_monitors.lock().unwrap();
            for stream in streams {
                failures.insert(
                    stream,
                    format!("{name} monitor {reason}; restart daemon to recover"),
                );
            }
        }
        for stream in streams {
            self.publish(&mut snapshot, stream);
        }
        tracing::error!(
            monitor = name,
            available = false,
            reason,
            "bar monitor stopped"
        );
    }

    state_updates! {
        update_theme(crate::theme::ThemeRoles) => theme, crate::protocol::stream::THEME;
        update_activity(ActivityState) => activity, crate::protocol::stream::ACTIVITY;
        update_workspaces(WorkspaceState) => workspaces, crate::protocol::stream::WORKSPACES;
        update_work_area(WorkAreaState) => workarea, crate::protocol::stream::WORKAREA;
        update_preferences(PreferenceState) => compositor, crate::protocol::stream::COMPOSITOR;
        update_timezone(TimezoneState) => timezone, crate::protocol::stream::TIMEZONE;
        update_updates(UpdateState) => updates, crate::protocol::stream::UPDATES;
        update_notification_active(NotificationActiveState) => notification_active, crate::protocol::stream::NOTIFICATION_ACTIVE;
        update_notifications(NotificationState) => notifications, crate::protocol::stream::NOTIFICATIONS;
        update_power_profile(PowerProfileState) => power_profile, crate::protocol::stream::POWER_PROFILE;
        update_display_policy(crate::display_policy::DisplayPolicyState) => display_policy, crate::protocol::stream::DISPLAY_POLICY;
        update_osd_hardware(OsdHardwareState) => osd_hardware, crate::protocol::stream::OSD_HARDWARE;
        update_battery(BatteryState) => battery, crate::protocol::stream::BATTERY;
        update_brightness(BrightnessState) => brightness, crate::protocol::stream::BRIGHTNESS;
        update_audio(AudioState) => audio, crate::protocol::stream::AUDIO;
        update_media(MediaState) => media, crate::protocol::stream::MEDIA;
    }

    /// The Updates catalog changed without changing the worker's current state.
    /// A `Changed` signal from the update owner may also change history that
    /// this snapshot does not carry, so it always publishes, but exactly once.
    pub(crate) async fn replace_updates(&self, value: UpdateState) {
        let mut snapshot = self.snapshot.write().await;
        snapshot.updates = value;
        self.publish(&mut snapshot, crate::protocol::stream::UPDATES);
    }

    /// Lid ownership is independently observed; policy I/O must not overwrite it.
    pub(crate) async fn update_sleep_policy(
        &self,
        mut value: crate::sleep_policy::SleepPolicyState,
    ) {
        let mut snapshot = self.snapshot.write().await;
        value.lid = snapshot.sleep_policy.lid.clone();
        value.critical_battery = snapshot.sleep_policy.critical_battery.clone();
        if snapshot.sleep_policy != value {
            snapshot.sleep_policy = value;
            self.publish(&mut snapshot, crate::protocol::stream::SLEEP_POLICY);
        }
    }

    pub(crate) async fn update_critical_battery(
        &self,
        state: crate::sleep_policy::critical::State,
    ) {
        self.update_policy_part(state, |s| &mut s.critical_battery)
            .await;
    }

    pub(crate) async fn update_lid(&self, lid: bar_api::power::sleep::LidState) {
        self.update_policy_part(lid, |s| &mut s.lid).await;
    }

    async fn update_policy_part<T: PartialEq>(
        &self,
        value: T,
        field: impl FnOnce(&mut crate::sleep_policy::SleepPolicyState) -> &mut T,
    ) {
        let mut snapshot = self.snapshot.write().await;
        let current = field(&mut snapshot.sleep_policy);
        if *current != value {
            *current = value;
            self.publish(&mut snapshot, crate::protocol::stream::SLEEP_POLICY);
        }
    }

    pub(crate) fn hyprland_connected(&self) -> bool {
        self.hyprland_connected.load(Ordering::Relaxed)
    }

    pub(crate) fn compositor_failed(&self, error: shelllist_hyprland::IpcError) {
        self.compositor_failure.send_if_modified(|current| {
            if current.is_some() {
                false
            } else {
                *current = Some(error);
                true
            }
        });
    }

    pub(crate) async fn compositor_failure(&self) -> anyhow::Error {
        let mut errors = self.compositor_failure.subscribe();
        loop {
            if let Some(error) = errors.borrow_and_update().clone() {
                return error.into();
            }
            if errors.changed().await.is_err() {
                return anyhow::anyhow!("compositor failure channel closed");
            }
        }
    }

    pub(crate) fn set_hyprland_connected(&self, connected: bool) {
        self.hyprland_connected.store(connected, Ordering::Relaxed);
        // Every connection transition invalidates caches, even if several
        // transitions coalesce and the final connectivity value is unchanged.
        self.work_area_changed.notify_one();
        self.compositor_changed.notify_one();
    }

    /// Demand held for as long as a subscription to these streams lives.
    pub(crate) fn stream_interests(&self, streams: &[String]) -> Vec<Interest> {
        let subscribed = |name: &str| streams.iter().any(|stream| stream == name);
        let mut interests = Vec::new();

        if subscribed(crate::protocol::stream::OSD_HARDWARE) {
            interests.push(self.osd_hardware_interest());
        }
        interests
    }

    pub(crate) fn work_area_demand(&self) -> tokio::sync::watch::Receiver<usize> {
        self.work_area_demand.subscribe()
    }
    pub(crate) fn osd_hardware_interest(&self) -> Interest {
        Interest::register(&self.osd_hardware_demand)
    }
    pub(crate) fn osd_hardware_demand(&self) -> tokio::sync::watch::Receiver<usize> {
        self.osd_hardware_demand.subscribe()
    }

    pub(crate) async fn update_power_sleep(&self, value: PowerSleepState) {
        self.commit_power_sleep(Some(value), false, None, None)
            .await;
    }

    pub(crate) async fn update_power_sleep_if_unchanged(
        &self,
        value: PowerSleepState,
        expected: &PowerSleepState,
    ) -> bool {
        self.commit_power_sleep(Some(value), false, None, Some(expected))
            .await
    }

    pub(crate) async fn record_sleep_operation(&self, operation: SleepOperation) {
        let mut snapshot = self.snapshot.write().await;
        if snapshot.power_sleep.operation == operation {
            return;
        }
        snapshot.power_sleep.operation = operation;
        self.publish(&mut snapshot, crate::protocol::stream::POWER_SLEEP);
    }

    pub(crate) async fn record_resume(&self) {
        self.commit_power_sleep(None, true, Some(false), None).await;
    }

    pub(crate) async fn record_sleep_preparation(&self, preparing: bool) {
        self.commit_power_sleep(None, false, Some(preparing), None)
            .await;
    }

    async fn commit_power_sleep(
        &self,
        value: Option<PowerSleepState>,
        resumed: bool,
        preparing: Option<bool>,
        expected: Option<&PowerSleepState>,
    ) -> bool {
        let mut snapshot = self.snapshot.write().await;
        let current = &mut snapshot.power_sleep;
        if expected.is_some_and(|expected| expected != current) {
            return false;
        }
        let mut next = value.unwrap_or_else(|| current.clone());
        next.resume_generation = current.resume_generation.saturating_add(u64::from(resumed));
        next.operation = current.operation.clone();
        if let Some(preparing) = preparing {
            next.preparing_for_sleep = preparing;
        }
        if *current == next {
            return true;
        }
        *current = next;
        self.publish(&mut snapshot, crate::protocol::stream::POWER_SLEEP);
        true
    }

    async fn update<T, F>(&self, value: T, stream: &str, field: F)
    where
        T: PartialEq + Serialize,
        F: for<'a> FnOnce(&'a mut BarSnapshot) -> &'a mut T,
    {
        let mut snapshot = self.snapshot.write().await;
        let current = field(&mut snapshot);
        if *current == value {
            return;
        }
        *current = value;
        self.publish(&mut snapshot, stream);
    }

    // Called under the snapshot write lock: subscription and commit order agree.
    // The projection is taken here; its text is encoded later, once, by the
    // first subscriber that writes it.
    fn publish(&self, snapshot: &mut BarSnapshot, stream: &str) {
        let publication = snapshot.publications.get_mut(stream);
        let publication = publication.expect("registered publication");
        publication.revision += 1;
        self.changes.count(stream);
        if let Some(feed) = self.feeds.get(stream) {
            let publication = publication.clone();
            let failures = self.failed_monitors.lock().unwrap();
            let failed = failures.get(stream).map(String::as_str);
            feed.tell(snapshot, &publication, failed);
            return;
        }
        let source = &self.events[stream];
        // With no receiver (subscriptions register under this lock) nobody
        // can observe the data, so it is not even projected.
        if !source.has_receivers() {
            source.skip();
            return;
        }
        let mut data = crate::protocol::read_wire::initial_stream_data(stream, snapshot);
        self.unhealthy(stream, &mut data);
        source.send(DomainEvent {
            stream: stream.into(),
            data: DomainData::new(data),
        });
    }
}

#[cfg(test)]
mod publication_tests;

#[cfg(test)]
mod tests {
    use tokio::time::{Duration, timeout};

    use super::StateStore;

    #[tokio::test]
    async fn sleep_policy_refresh_cannot_overwrite_independent_lid_ownership() {
        let store = StateStore::default();
        let stale = store.snapshot().await.sleep_policy;
        let lid = bar_api::power::sleep::LidState {
            closed: Some(false),
            available: true,
            managed: false,
            error: Some("session inactive".into()),
        };
        timeout(Duration::from_millis(50), store.update_lid(lid.clone()))
            .await
            .unwrap();
        store.update_sleep_policy(stale).await;
        assert_eq!(store.snapshot().await.sleep_policy.lid, lid);
    }

    #[tokio::test]
    async fn slow_telemetry_cannot_overwrite_newer_sleep_state() {
        let store = StateStore::default();
        let before = store.snapshot().await.power_sleep;
        store.record_sleep_preparation(true).await;
        assert!(
            !store
                .update_power_sleep_if_unchanged(before.clone(), &before)
                .await
        );
        assert!(store.snapshot().await.power_sleep.preparing_for_sleep);
        let asleep = store.snapshot().await.power_sleep;
        store.record_resume().await;
        assert!(
            !store
                .update_power_sleep_if_unchanged(asleep.clone(), &asleep)
                .await
        );
        let resumed = store.snapshot().await.power_sleep;
        assert!(!resumed.preparing_for_sleep);
        assert_eq!(resumed.resume_generation, 1);
        let mut inhibited = resumed.clone();
        inhibited.keep_awake = true;
        store.update_power_sleep(inhibited.clone()).await;
        assert!(
            !store
                .update_power_sleep_if_unchanged(resumed.clone(), &resumed)
                .await
        );
        assert!(
            store
                .update_power_sleep_if_unchanged(inhibited.clone(), &inhibited)
                .await
        );
        assert_eq!(store.snapshot().await.power_sleep, inhibited);
        store
            .update_power_sleep(crate::model::PowerSleepState::default())
            .await;
        assert_eq!(store.snapshot().await.power_sleep.resume_generation, 1);
        store.record_resume().await;
        assert_eq!(store.snapshot().await.power_sleep.resume_generation, 2);
    }
}
