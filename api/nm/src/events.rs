//! The events of the subscriptions, for the daemon to write and for callers to read.
//!
//! A stream is an enum here, and its events are the variants. An event that says what
//! failed has a [`Failure`] in its data; the daemon repeats it as the `error` of the
//! event, and a reader needs only one of the two.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{ApiError, Correlation, ReceivedEvent, WireError, wire};

use crate::{
    API,
    model::{
        ConnectCandidateInfo, ConnectFailureReason, ConnectPhase, ConnectResult,
        ConnectTargetIdentity, ConnectivityStatus, DeviceStatisticsSample, HotspotStartResult,
        NetworkConnectPrompt, NetworkEntry, NetworkHealthEvent, NetworkInventory,
        NetworkSnapshotMetadata, VpnActivationResult, WifiBand, WifiBandSelectionResult,
    },
    refusal::Failure,
    registry::Stream,
    replies::StatusReading,
    words::words,
};

words! {
    /// `phase` in the events of an operation other than a connect.
    Phase {
        Preparing = "preparing",
        Activating = "activating",
        Applying = "applying",
        Complete = "complete",
        Failed = "failed",
        Cancelled = "cancelled",
    }

    /// Why nobody needs to answer a secret prompt any more.
    PromptRetired {
        Expired = "expired",
        /// NetworkManager ended the activation that needed it.
        ActivationFinished = "activation-finished",
    }

    PersistenceOutcome { Stored = "stored", Failed = "failed" }
}

/// `wifi.status`. The whole state every time, so nothing is lost with a lost event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum StatusEvent {
    Subscribed {},
    Changed { status: StatusReading },
}

/// `network.connectivity`, the whole state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum ConnectivityEvent {
    Subscribed {},
    Changed { connectivity: ConnectivityStatus },
}

/// `network.inventory`, the whole state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum InventoryEvent {
    Subscribed {},
    Changed { inventory: NetworkInventory },
}

/// `wifi.networks`: what changed since the last event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum NetworksEvent {
    Subscribed {},
    Changed(NetworksDelta),
}

/// Apply it only to the networks of `base_revision` in the same epoch. If you have other
/// ones, an event was lost: subscribe again, and the first event has all networks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworksDelta {
    pub added: Vec<NetworkEntry>,
    pub removed: Vec<NetworkEntry>,
    pub changed: Vec<NetworkEntry>,
    pub snapshot: NetworkSnapshotMetadata,
    /// `added` has all networks: forget those you have.
    pub initial: bool,
    pub epoch: String,
    pub base_revision: u64,
    pub revision: u64,
}

/// `wifi.scan`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum ScanEvent {
    Subscribed {},
    Status {
        message: String,
    },
    /// The scan goes on, or ends with what is known.
    Warning(Failure),
    Snapshot {
        /// Always false.
        scanning: bool,
        networks_found: usize,
        networks: Vec<NetworkEntry>,
        snapshot: NetworkSnapshotMetadata,
    },
    /// The last event of a scan that worked.
    Complete {
        /// Always false.
        timed_out: bool,
        networks_found: usize,
    },
    Failed(Failed),
    Cancelled(Stopped),
}

/// The end of an operation that failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub phase: Phase,
    #[serde(flatten)]
    pub failure: Failure,
}

impl From<Failure> for Failed {
    fn from(failure: Failure) -> Self {
        let phase = Phase::Failed;
        Self { phase, failure }
    }
}

/// The end of an operation that was cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    pub phase: Phase,
    pub message: Cow<'static, str>,
}

impl From<&'static str> for Stopped {
    fn from(message: &'static str) -> Self {
        Self {
            phase: Phase::Cancelled,
            message: message.into(),
        }
    }
}

/// `wifi.connect`. These events have an `operation_revision`, which grows with each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum ConnectEvent {
    Subscribed {},
    Started {
        phase: ConnectPhase,
        target: ConnectTargetIdentity,
        message: Cow<'static, str>,
    },
    Progress {
        phase: ConnectPhase,
        target: ConnectTargetIdentity,
        message: Cow<'static, str>,
        candidate: Option<ConnectCandidateInfo>,
        /// Why the access point before this one failed.
        previous_reason: Option<ConnectFailureReason>,
    },
    Succeeded {
        phase: ConnectPhase,
        target: ConnectTargetIdentity,
        result: Box<ConnectResult>,
    },
    Failed(Box<ConnectFailed>),
    Cancelled {
        phase: ConnectPhase,
        target: ConnectTargetIdentity,
        message: Cow<'static, str>,
    },
}

/// The end of a connect that failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectFailed {
    pub phase: ConnectPhase,
    pub target: ConnectTargetIdentity,
    pub reason: Option<ConnectFailureReason>,
    #[serde(flatten)]
    pub failure: Failure,
    #[serde(flatten)]
    pub attempt: Attempt,
}

/// How far a connect came that failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Attempt {
    /// NetworkManager was asked. What to ask the person is in the result.
    Tried { result: Box<ConnectResult> },
    /// It ended before that.
    NotTried {
        #[serde(default)]
        recovery_prompt: Option<Box<NetworkConnectPrompt>>,
    },
}

/// `wifi.band`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum BandEvent {
    Subscribed {},
    Started(BandChange),
    Progress(BandChange),
    Succeeded {
        #[serde(flatten)]
        change: BandChange,
        result: WifiBandSelectionResult,
    },
    Failed {
        #[serde(flatten)]
        change: BandChange,
        #[serde(flatten)]
        failure: Failure,
    },
    Cancelled {
        #[serde(flatten)]
        change: BandChange,
        message: String,
        /// `cancelled` and its details, when the change stopped on the way. Without them it
        /// was complete, and stays.
        #[serde(flatten, skip_serializing_if = "Option::is_none")]
        cause: Option<CancelCause>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CancelCause {
    pub code: crate::refusal::ErrorCode,
    pub details: crate::refusal::Details,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BandChange {
    pub phase: Phase,
    /// The saved profile.
    pub path: String,
    pub requested_band: WifiBand,
}

/// `network.statistics`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum StatisticsEvent {
    Subscribed {},
    Started {
        #[serde(flatten)]
        device: WatchedDevice,
        interval_ms: u32,
    },
    Sample {
        #[serde(flatten)]
        device: WatchedDevice,
        statistics: DeviceStatisticsSample,
    },
    Failed {
        #[serde(flatten)]
        device: WatchedDevice,
        #[serde(flatten)]
        failure: Failure,
    },
    /// The only end of a watch that does not fail.
    Cancelled {
        #[serde(flatten)]
        device: WatchedDevice,
        message: Cow<'static, str>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedDevice {
    pub device_path: String,
    pub device_iface: String,
}

/// `hotspot`. The result of `succeeded` has the passphrase, a **secret**, and it goes to
/// the connection that started the hotspot only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum HotspotEvent {
    Subscribed {},
    Started {
        phase: Phase,
    },
    Progress {
        phase: Phase,
    },
    Succeeded {
        phase: Phase,
        result: Box<HotspotStartResult>,
    },
    Failed(Failed),
    Cancelled(Stopped),
}

/// `vpn`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum VpnEvent {
    Subscribed {},
    Started {
        phase: Phase,
        uuid: Option<String>,
        path: Option<String>,
    },
    Progress {
        phase: Phase,
    },
    Succeeded {
        phase: Phase,
        result: Box<VpnActivationResult>,
    },
    Failed(Failed),
    Cancelled(Stopped),
}

/// `wifi.secret`: NetworkManager needs a secret, and a person has to be asked. The events
/// of one prompt have its `request_id`. None of them has a secret. See
/// [the crate](crate#prompts-for-secrets).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum SecretEvent {
    Subscribed {},
    Requested(SecretPrompt),
    /// Close the prompt. Without a reason the person said no, or NetworkManager withdrew
    /// or replaced it.
    Cancelled {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<PromptRetired>,
    },
    /// NetworkManager has the answer. Whether it is right shows the connect.
    Delivered {},
    /// Whether NetworkManager also saved it, when that was asked for.
    Persistence {
        status: PersistenceOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        connection_path: String,
        storage_provider: Cow<'static, str>,
    },
}

/// What to ask, and until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPrompt {
    pub connection_path: String,
    /// For example `802-11-wireless-security`, `802-1x` or `vpn`.
    pub setting_name: String,
    /// What NetworkManager says beside it.
    pub hints: Vec<String>,
    /// The names of the values it wants.
    pub secret_keys: Vec<String>,
    /// The one that `password` of an answer fills.
    pub primary_secret_key: Option<String>,
    /// As NetworkManager gave them; `flag_details` has the same in words.
    pub flags: u32,
    pub flag_details: SecretPromptFlags,
    /// The names come from a VPN plugin, not from a list that this daemon knows.
    pub plugin_defined_secret_names: bool,
    /// An answer may have `save: true`.
    pub save_supported: bool,
    /// An answer must have it.
    pub save_required: bool,
    pub storage_provider: Cow<'static, str>,
    pub migration_required: bool,
    /// What is left of the time to answer.
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPromptFlags {
    pub allow_interaction: bool,
    /// What it had was wrong.
    pub request_new: bool,
    pub user_requested: bool,
    pub wps_pbc: bool,
    pub only_system: bool,
    pub no_errors: bool,
}

/// `network.health`. The name of the event is the `subject` of what it says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum HealthEvent {
    Subscribed {},
    Device { health: Box<NetworkHealthEvent> },
    Connection { health: Box<NetworkHealthEvent> },
    Vpn { health: Box<NetworkHealthEvent> },
}

impl From<NetworkHealthEvent> for HealthEvent {
    fn from(health: NetworkHealthEvent) -> Self {
        use crate::model::HealthSubject;
        let health = Box::new(health);
        match health.subject {
            HealthSubject::Device => Self::Device { health },
            HealthSubject::Connection => Self::Connection { health },
            HealthSubject::Vpn => Self::Vpn { health },
        }
    }
}

/// `daemon.request` and `daemon.subscription`: a cancellation was dealt with. They come
/// without a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "kebab-case")]
pub enum CancellationEvent {
    Cancelled {
        /// There was such a one.
        found: bool,
    },
}

/// Whom an event is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A subscription: the events that bring a state, and `subscribed`.
    Subscription(String),
    /// An operation, a secret prompt, or a transition of `network.health`.
    Request(String),
}

macro_rules! data {
    ($($stream:ident($event:ty)),+ $(,)?) => {
        /// An event of any stream.
        #[derive(Debug, Clone, PartialEq)]
        pub enum Data { $($stream($event)),+ }

        impl Data {
            pub const fn stream(&self) -> Stream {
                match self { $(Self::$stream(_) => Stream::$stream),+ }
            }
            /// The first event of a subscription; none for a stream that takes no subscription.
            pub fn subscribed(stream: Stream) -> Option<Self> {
                Self::read(stream, json!({"event": "subscribed", "data": {}})).ok()
            }
            fn write(&self) -> serde_json::Result<Value> {
                match self { $(Self::$stream(event) => serde_json::to_value(event)),+ }
            }
            fn read(stream: Stream, event: Value) -> serde_json::Result<Self> {
                match stream { $(Stream::$stream => serde_json::from_value(event).map(Self::$stream)),+ }
            }
        }
    };
}

data!(
    WifiStatus(StatusEvent),
    NetworkConnectivity(ConnectivityEvent),
    NetworkInventory(InventoryEvent),
    NetworkStatistics(StatisticsEvent),
    Hotspot(HotspotEvent),
    Vpn(VpnEvent),
    NetworkHealth(HealthEvent),
    WifiNetworks(NetworksEvent),
    WifiScan(ScanEvent),
    WifiConnect(ConnectEvent),
    WifiBand(BandEvent),
    WifiSecret(SecretEvent),
    DaemonRequest(CancellationEvent),
    DaemonSubscription(CancellationEvent),
);

macro_rules! from_event {
    ($($stream:ident($event:ty)),+ $(,)?) => {$(
        impl From<$event> for Data {
            fn from(event: $event) -> Self {
                Self::$stream(event)
            }
        }
    )+};
}

from_event!(
    WifiStatus(StatusEvent),
    NetworkConnectivity(ConnectivityEvent),
    NetworkInventory(InventoryEvent),
    NetworkStatistics(StatisticsEvent),
    Hotspot(HotspotEvent),
    Vpn(VpnEvent),
    NetworkHealth(HealthEvent),
    WifiNetworks(NetworksEvent),
    WifiScan(ScanEvent),
    WifiConnect(ConnectEvent),
    WifiBand(BandEvent),
    WifiSecret(SecretEvent),
);

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub about: About,
    /// Only the events of a connect have one.
    pub operation_revision: Option<u64>,
    pub data: Data,
}

impl Event {
    pub fn new(about: About, data: impl Into<Data>) -> Self {
        Self {
            about,
            operation_revision: None,
            data: data.into(),
        }
    }

    /// What is sent, with sorted keys.
    pub fn into_value(self) -> Value {
        let mut parts = self.data.write().expect("serializable nm-api event");
        let name = parts["event"].take();
        let data = parts["data"].take();
        let error = data.get("code").and_then(Value::as_str).map(|code| {
            let message = data["message"].as_str().unwrap_or("Operation failed");
            ApiError::new(code, message).with_details(data["details"].clone())
        });
        let about = match &self.about {
            About::Subscription(id) => Correlation::Subscription(id),
            About::Request(id) => Correlation::Request(id),
        };
        let stream = self.data.stream().as_str();
        let mut event = wire::Event::new(API, stream, name.as_str().unwrap_or(""), about, data);
        if let Some(error) = error {
            event = event.with_error(error);
        }
        let mut event = event.into_value().expect("serializable nm-api event");
        if let Some(revision) = self.operation_revision {
            event["operation_revision"] = json!(revision);
            event.sort_all_objects();
        }
        event
    }

    /// Reads the `event` of a [`crate::ServerMessage::Event`]. `None` is an event or a
    /// stream of a newer daemon that this version does not know, to be passed over.
    pub fn parse(text: &str) -> Result<Option<Self>, WireError> {
        #[derive(Deserialize)]
        struct Revision {
            operation_revision: Option<u64>,
        }
        let event = ReceivedEvent::parse(API, text)?;
        let known = Stream::parse(&event.stream)
            .filter(|stream| stream.spec().events.contains(&event.event.as_str()));
        let Some(stream) = known else {
            return Ok(None);
        };
        let data: Value = serde_json::from_str(event.data.get())?;
        let data = Data::read(stream, json!({"event": event.event, "data": data}))?;
        let about = match (event.request_id, event.subscription_id) {
            (Some(id), _) => About::Request(id),
            (None, Some(id)) => About::Subscription(id),
            (None, None) => return Err(WireError::Missing("request_id")),
        };
        let Revision { operation_revision } = serde_json::from_str(text)?;
        Ok(Some(Self {
            about,
            operation_revision,
            data,
        }))
    }

    /// Reads the event inside a [`RequestStatus`](crate::replies::RequestStatus).
    pub fn read(event: &Value) -> Result<Option<Self>, WireError> {
        Self::parse(&event.to_string())
    }
}
