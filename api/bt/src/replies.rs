//! What the daemon answers: the body of a reply, or why it refused.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{ApiError, ApiIdentity, WireError};

use crate::{
    API, audio,
    model::{Snapshot, Watermark},
    requests::{ObexEvent, OperationEvent, Requests, ScanEvent},
};

/// The body of every reply. The variants with a name have one field; the others say more
/// beside it, and their type is the whole body.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Described {
        registry: Value,
    },
    State(StateReply),
    /// After a change. It has no [`Watermark`].
    Changed {
        snapshot: Arc<Snapshot>,
    },
    Scan(ScanReply),
    Adapter(AdapterReply),
    Obex {
        obex: ObexCapabilities,
    },
    Transfer {
        transfer: ObexEvent,
    },
    Authorization {
        authorization: ObexAnswered,
    },
    Audio(AudioReply),
    AudioChanged(AudioChangeReply),
    Requests {
        requests: Requests,
    },
    Status {
        operation_status: OperationEvent,
    },
    Operation {
        operation: OperationEvent,
    },
    Paired {
        result: PairingAnswered,
    },
    Subscribed(Subscribed),
    Cancelled(Cancelled),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateReply {
    pub snapshot: Arc<Snapshot>,
    pub state: Watermark,
}

/// A search that began, or that some were stopped. A search is stopped by the same method
/// and by a cancelled request alike, and both answer with the second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ScanReply {
    Started {
        scan: Box<ScanEvent>,
        snapshot: Arc<Snapshot>,
    },
    Stopped {
        /// The request that was named; `None` when all of the caller were meant.
        stopped: Option<String>,
        snapshot: Arc<Snapshot>,
    },
}

/// The reply is `ok` also when nothing was written: see each of the outcomes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterReply {
    pub adapter_batch: AdapterBatch,
    /// Missing when it could not be read; then `snapshot_error` says why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Arc<Snapshot>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterBatch {
    pub key: String,
    pub outcomes: Vec<Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_error: Option<ApiError>,
}

/// One setting of [`AdapterChanges`](crate::params::AdapterChanges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub field: String,
    pub value: Setting,
    pub state: OutcomeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Setting {
    Text(String),
    Number(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutcomeState {
    Applied,
    /// It was refused, or its answer was lost. It may have been written.
    Unknown,
    /// One before it did not end well.
    NotAttempted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObexCapabilities {
    pub available: bool,
    pub outgoing_object_push: bool,
    /// Whether the daemon asks its callers about files that come in. It does not, unless
    /// its environment says so.
    pub incoming_authorization: bool,
    pub transfer_progress: bool,
    pub cancellation: bool,
    /// Why there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObexAnswered {
    pub request_id: String,
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingAnswered {
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioReply {
    pub audio_devices: Vec<audio::Device>,
    pub state: Watermark,
}

/// The change was made, whatever else is said here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioChangeReply {
    /// Missing when they could not be read again; then `refresh_error` says why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_devices: Option<Vec<audio::Device>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<ApiError>,
    /// Only when the profile was to be remembered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_outcome: Option<ProfileOutcome>,
    /// Only for a new default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_route_outcome: Option<audio::DefaultRouteOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileOutcome {
    pub applied: bool,
    pub remembered: bool,
    pub persistence_error: Option<String>,
}

/// The answer to a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
    pub streams: Vec<String>,
}

/// The answer to a cancelled request. A cancelled scan is answered with
/// [`ScanReply::Stopped`] instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancelled {
    pub cancelled: String,
    pub kind: RequestKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    Subscription,
    Operation,
    ObexOutgoing,
    /// An incoming file. No caller of today can cancel one: the daemon does it only for
    /// callers without a name, and both the socket and D-Bus give them one.
    ObexTransfer,
}

/// Why the daemon refused. The framework around it adds codes of its own:
/// `request-too-large`, `rejected-before-dispatch`, `owner-required` and `outcome-unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Timeout,
    DeviceUnavailable,
    Rejected,
    BluezUnavailable,
    ValidationError,
    OperationFailed,
    /// In the published contract, and said by the client of the QML shell when it finds no
    /// daemon. The daemon itself does not say it.
    DaemonUnavailable,
    DeviceBusy,
    /// Some of the settings may have been written. Read them before trying again.
    AdapterOutcomeUnknown,
    RequestNotFound,
    UnsupportedMethod,
    UnsupportedStream,
    AudioUnavailable,
    AudioEndpointUnavailable,
    AudioProfileUnavailable,
    AudioOperationFailed,
    /// The daemon has only just started.
    SnapshotLoading,
    /// Too many operations of this caller, or of all.
    OperationUnavailable,
    SubscriptionUnavailable,
    ScanStartFailed,
    ScanStopFailed,
    ObexStartFailed,
    ObexTransferFailed,
    ObexResponseRejected,
    PairingResponseRejected,
}

impl ErrorCode {
    /// The first 14 are in the published contract, in this order.
    pub const ALL: &[Self] = &[
        Self::Timeout,
        Self::DeviceUnavailable,
        Self::Rejected,
        Self::BluezUnavailable,
        Self::ValidationError,
        Self::OperationFailed,
        Self::DaemonUnavailable,
        Self::DeviceBusy,
        Self::AdapterOutcomeUnknown,
        Self::RequestNotFound,
        Self::UnsupportedMethod,
        Self::UnsupportedStream,
        Self::AudioUnavailable,
        Self::AudioEndpointUnavailable,
        Self::AudioProfileUnavailable,
        Self::AudioOperationFailed,
        Self::SnapshotLoading,
        Self::OperationUnavailable,
        Self::SubscriptionUnavailable,
        Self::ScanStartFailed,
        Self::ScanStopFailed,
        Self::ObexStartFailed,
        Self::ObexTransferFailed,
        Self::ObexResponseRejected,
        Self::PairingResponseRejected,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::DeviceUnavailable => "device-unavailable",
            Self::Rejected => "rejected",
            Self::BluezUnavailable => "bluez-unavailable",
            Self::ValidationError => "validation-error",
            Self::OperationFailed => "operation-failed",
            Self::DaemonUnavailable => "daemon-unavailable",
            Self::DeviceBusy => "device-busy",
            Self::AdapterOutcomeUnknown => "adapter-outcome-unknown",
            Self::RequestNotFound => "request-not-found",
            Self::UnsupportedMethod => "unsupported-method",
            Self::UnsupportedStream => "unsupported-stream",
            Self::AudioUnavailable => "audio-unavailable",
            Self::AudioEndpointUnavailable => "audio-endpoint-unavailable",
            Self::AudioProfileUnavailable => "audio-profile-unavailable",
            Self::AudioOperationFailed => "audio-operation-failed",
            Self::SnapshotLoading => "snapshot-loading",
            Self::OperationUnavailable => "operation-unavailable",
            Self::SubscriptionUnavailable => "subscription-unavailable",
            Self::ScanStartFailed => "scan-start-failed",
            Self::ScanStopFailed => "scan-stop-failed",
            Self::ObexStartFailed => "obex-start-failed",
            Self::ObexTransferFailed => "obex-transfer-failed",
            Self::ObexResponseRejected => "obex-response-rejected",
            Self::PairingResponseRejected => "pairing-response-rejected",
        }
    }

    /// Whether the same request may work later. `None` where the published contract does
    /// not say.
    ///
    /// The daemon writes `retryable` only into the refusals that come from BlueZ; from
    /// another it is missing, also where it is known here.
    pub const fn retryable(self) -> Option<bool> {
        match self {
            Self::Timeout
            | Self::DeviceUnavailable
            | Self::BluezUnavailable
            | Self::DaemonUnavailable
            | Self::DeviceBusy
            | Self::AudioUnavailable
            | Self::AudioEndpointUnavailable => Some(true),
            Self::Rejected
            | Self::ValidationError
            | Self::OperationFailed
            | Self::AdapterOutcomeUnknown
            | Self::RequestNotFound
            | Self::UnsupportedMethod
            | Self::UnsupportedStream => Some(false),
            _ => None,
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == code)
    }

    /// The refusal without `retryable`.
    pub fn error(self, message: impl Into<String>) -> ApiError {
        ApiError::new(self.as_str(), message)
    }
}

/// A refusal. The two methods that give a state also say which state it was that there is
/// none, so that a late refusal does not take a newer state away.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub error: ApiError,
    pub state: Option<Box<Watermark>>,
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        Self { error, state: None }
    }
}

impl Refusal {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        code.error(message).into()
    }

    /// Reads a reply that [`crate::read_body`] gave a [`WireError::Refused`] for.
    /// `None` is a reply that is no refusal.
    ///
    /// # Errors
    /// The text is not a reply of this daemon.
    pub fn parse(reply: &str) -> Result<Option<Self>, WireError> {
        #[derive(Deserialize)]
        struct Data {
            state: Option<Box<Watermark>>,
        }
        #[derive(Deserialize)]
        struct Written {
            protocol: String,
            version: u32,
            data: Option<Data>,
            error: Option<ApiError>,
        }
        let written: Written = serde_json::from_str(reply)?;
        if ApiIdentity::new(crate::NAME, written.version) != API || written.protocol != crate::NAME
        {
            return Err(WireError::OtherApi {
                protocol: written.protocol,
                version: written.version,
            });
        }
        Ok(written.error.map(|error| Self {
            error,
            state: written.data.and_then(|data| data.state),
        }))
    }
}

/// What is sent for a reply, with sorted keys.
pub fn success(reply: impl Into<Reply>) -> Value {
    let body = serde_json::to_value(reply.into()).expect("serializable bt-api reply");
    shelllist_daemon_core::success(API, body)
}

/// What is sent for a refusal, with sorted keys.
pub fn refused(refusal: impl Into<Refusal>) -> Value {
    let Refusal { error, state } = refusal.into();
    let mut reply = shelllist_daemon_core::error(API, error);
    if let Some(state) = state {
        reply["data"] = json!({ "state": state });
        reply.sort_all_objects();
    }
    reply
}

/// What is sent for either.
pub fn answer(answer: Result<Reply, Refusal>) -> Value {
    match answer {
        Ok(reply) => success(reply),
        Err(refusal) => refused(refusal),
    }
}

macro_rules! bodies {
    ($($body:ident => $variant:ident),+ $(,)?) => {
        $(impl From<$body> for Reply {
            fn from(body: $body) -> Self {
                Self::$variant(body)
            }
        })+
    };
}

bodies! {
    StateReply => State,
    ScanReply => Scan,
    AdapterReply => Adapter,
    AudioReply => Audio,
    AudioChangeReply => AudioChanged,
    Subscribed => Subscribed,
    Cancelled => Cancelled,
}
