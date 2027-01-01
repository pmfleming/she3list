//! What is under way: device operations, scans, pairing prompts and file transfers.
//!
//! The same record is the answer to the request that began it, the `data` of every event
//! about it, and an entry of [`Requests`]. `event` in it repeats the name of the event.
use std::{borrow::Cow, fmt, sync::Arc};

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::ApiError;

use crate::model::Snapshot;

type Name = Cow<'static, str>;

/// The values of `event`. Not every kind of request has each of them: see
/// [`crate::events::names`].
pub mod event {
    pub const QUEUED: &str = "queued";
    pub const STARTED: &str = "started";
    pub const PROGRESS: &str = "progress";
    pub const COMPLETED: &str = "completed";
    pub const FAILED: &str = "failed";
    pub const CANCELLED: &str = "cancelled";
    pub const REQUESTED: &str = "requested";
    pub const DISPLAY: &str = "display";
    pub const ANSWERED: &str = "answered";
    pub const AUTHORIZATION_REQUESTED: &str = "authorization-requested";

    /// Nothing more comes for this request.
    pub fn is_terminal(event: &str) -> bool {
        matches!(event, COMPLETED | FAILED | CANCELLED)
    }
}

/// How far a [`super::params::DeviceOperation`](crate::params::DeviceOperation) is. An
/// operation passes only those it needs, and ends at the name of its last event.
pub mod stage {
    pub const QUEUED: &str = "queued";
    pub const RUNNING: &str = "running";
    pub const POWERING_ON: &str = "powering-on";
    pub const PAIRING: &str = "pairing";
    pub const TRUSTING: &str = "trusting";
    pub const CONNECTING: &str = "connecting";
    pub const RESOLVING_SERVICES: &str = "resolving-services";
    pub const WAITING_FOR_AUDIO: &str = "waiting-for-audio";
}

/// Something is done with a device. Only its own caller is told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationEvent {
    pub event: Name,
    pub request_id: String,
    /// Grows by one with each change of this operation, from 1.
    pub revision: u64,
    pub device_key: String,
    /// One of [`DeviceOperation::NAMES`](crate::params::DeviceOperation::NAMES).
    pub operation: Name,
    /// `queued`, `running`, or the last event.
    pub state: Name,
    /// One of [`stage`].
    pub stage: Name,
    /// The state after it, once completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Arc<Snapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

/// A search for devices. It belongs to its caller, who alone can stop it; everybody who
/// subscribed is told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanEvent {
    pub event: Name,
    pub request_id: String,
    /// `None`: on every adapter that is on.
    pub adapter_key: Option<String>,
    /// `running`, or the last event.
    pub state: Name,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Arc<Snapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

/// What a prompt asks for or shows: the values of [`PairingEvent::kind`].
pub mod pairing {
    /// Answer with a text of 1 to 16 characters.
    pub const PIN_CODE: &str = "pin-code";
    /// Answer with a number of up to six digits.
    pub const PASSKEY: &str = "passkey";
    /// Does the other device show the same number?
    pub const CONFIRMATION: &str = "confirmation";
    pub const AUTHORIZATION: &str = "authorization";
    /// May the device use `service`?
    pub const SERVICE_AUTHORIZATION: &str = "service-authorization";
    /// To be typed on the other device. Nothing to answer.
    pub const DISPLAY_PIN: &str = "display-pin";
    pub const DISPLAY_PASSKEY: &str = "display-passkey";
}

/// A question of a device that wants to pair, or a number to type there. See the
/// [crate's documentation](crate#pairing) for who is told and who may answer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingEvent {
    pub event: Name,
    pub request_id: String,
    /// One of [`pairing`].
    pub kind: Name,
    pub device_key: String,
    pub response_required: bool,
    /// What to show. Gone from every event that ends the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// How many digits were typed on the other device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entered: Option<u16>,
    /// The UUID of the service that asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Why it ended: `accepted`, `rejected`, `cancelled`, `timeout`, `bluez-cancelled` or
    /// `bluez-unavailable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Name>,
    /// How long the daemon waits for an answer; 0 when there is nothing to answer.
    pub timeout_ms: u64,
}

/// A PIN must not get into a log by way of `{:?}`.
impl fmt::Debug for PairingEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PairingEvent")
            .field("event", &self.event)
            .field("request_id", &self.request_id)
            .field("kind", &self.kind)
            .field("device_key", &self.device_key)
            .field("value", &self.value.as_ref().map(|_| "…"))
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// A file that is sent, or that somebody wants to send here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObexEvent {
    pub event: Name,
    pub request_id: String,
    /// `outgoing` or `incoming`.
    pub direction: Name,
    pub device_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// What obexd says: `queued`, `active`, `suspended`, `complete` or `error`; and from
    /// the daemon `awaiting-authorization` and `cancelled`.
    pub status: String,
    pub transferred: u64,
    pub size: u64,
    /// How long the daemon waits for an answer to an incoming transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

/// What a caller asks for after it lost its connection or some events.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Requests {
    /// Of this caller only.
    pub operations: Operations,
    /// Of every caller.
    pub scans: Active<ScanEvent>,
    /// Every prompt, whoever asks.
    pub pairing: Active<PairingEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Operations {
    pub active: Vec<OperationEvent>,
    /// The last 64 that ended, for five minutes.
    pub recent: Vec<OperationEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Active<T> {
    pub active: Vec<T>,
}

impl<T> Default for Active<T> {
    fn default() -> Self {
        Self { active: Vec::new() }
    }
}
