//! What the daemon answers, where it is not a type of [`crate::model`] alone.
use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::{Map, Value, json};

use crate::{
    model::{
        NetworkEntry, NetworkSnapshotMetadata, WepKeyType, WifiProfileDetails, WifiProfileSecret,
        WifiSharePayload, WifiStatus,
    },
    params::{LogLevel, PortalMode, PortalOutcome},
    quiet::quiet,
    registry::Stream,
    words::words,
};

/// The name of a state. Within one epoch a higher revision is newer. The epoch changes
/// when the daemon starts again, and then the state is new whatever its revision; when it
/// changes for another reason, `previous_epoch` names the one before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub epoch: String,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_epoch: Option<String>,
}

/// The Wi-Fi status, or that there is none now because NetworkManager does not answer.
/// That is **not** the same as Wi-Fi being off.
///
/// On the wire it is one object, with `available` and `_publication` among the fields of
/// the status.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusReading {
    Available {
        status: Box<WifiStatus>,
        publication: Publication,
    },
    Unavailable {
        publication: Publication,
    },
}

const PUBLICATION: &str = "_publication";

impl StatusReading {
    pub fn publication(&self) -> &Publication {
        match self {
            Self::Available { publication, .. } | Self::Unavailable { publication } => publication,
        }
    }

    pub fn status(&self) -> Option<&WifiStatus> {
        match self {
            Self::Available { status, .. } => Some(status),
            Self::Unavailable { .. } => None,
        }
    }
}

impl Serialize for StatusReading {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(rename = "_publication")]
            publication: &'a Publication,
            available: bool,
            #[serde(flatten)]
            status: Option<&'a WifiStatus>,
        }
        Wire {
            publication: self.publication(),
            available: self.status().is_some(),
            status: self.status(),
        }
        .serialize(to)
    }
}

impl<'de> Deserialize<'de> for StatusReading {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut fields = Map::<String, Value>::deserialize(from)?;
        let publication = fields
            .remove(PUBLICATION)
            .ok_or_else(|| D::Error::missing_field(PUBLICATION))?;
        let publication = Publication::deserialize(publication).map_err(D::Error::custom)?;
        match fields.remove("available") {
            Some(Value::Bool(true)) => {
                let status = WifiStatus::deserialize(Value::Object(fields));
                Ok(Self::Available {
                    status: Box::new(status.map_err(D::Error::custom)?),
                    publication,
                })
            }
            Some(Value::Bool(false)) => Ok(Self::Unavailable { publication }),
            _ => Err(D::Error::missing_field("available")),
        }
    }
}

/// `wifi.networks`: the whole body, with two fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworksReply {
    pub networks: Vec<NetworkEntry>,
    pub snapshot: NetworkSnapshotMetadata,
}

words! {
    StartedStatus { Started = "started" }
    CancelledKind { Operation = "operation", Subscription = "subscription" }
    PortalChoice {
        Launch = "launch",
        /// The page was already opened for this connection.
        Suppressed = "suppressed",
    }
    WifiQrAuth { Open = "open", Wpa = "wpa", Sae = "sae", Wep = "wep" }
    SecretAnswer {
        /// Handed to NetworkManager.
        Accepted = "accepted",
        /// NetworkManager is told that the person said no.
        Cancelled = "cancelled",
        /// Nobody waits for it: answered by another, expired, or never asked.
        Unavailable = "unavailable",
    }
    PersistenceStatus {
        NotRequested = "not_requested",
        /// A `persistence` event follows.
        Pending = "pending",
        NotStarted = "not_started",
    }
    DoneStatus { Ok = "ok" }
}

/// An operation runs. Its events have the `request_id`, and go to the connection that
/// started it if it subscribed to the stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    pub status: StartedStatus,
    pub request_id: String,
    pub stream: Stream,
    pub message: Cow<'static, str>,
}

/// [`Started`] with the device that is watched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatisticsStarted {
    #[serde(flatten)]
    pub started: Started,
    pub device_path: String,
    pub device_iface: String,
    pub interval_ms: u32,
}

/// Where an operation is. Only the connection that started it gets more than `unknown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RequestStatus {
    Running {
        request_id: String,
        stream: Stream,
        elapsed_ms: u64,
        /// The last event of a connect, whole: read it with
        /// [`Event::read`](crate::events::Event::read). Other operations have none.
        event: Option<Value>,
        operation_revision: u64,
        cancellation_requested: bool,
        timed_out: bool,
    },
    /// Only a connect is remembered when it ended, for a while.
    Finished {
        request_id: String,
        stream: Stream,
        event: Value,
        operation_revision: u64,
    },
    /// Never started, ended, or not of this caller.
    Unknown { request_id: String },
}

/// What a scanned QR code says. The passphrase in it is not repeated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiQr {
    pub ssid: String,
    pub ssid_bytes: Vec<u8>,
    pub ssid_hex: String,
    pub auth: WifiQrAuth,
    /// The `T:` of the code as it is written there.
    pub auth_token: String,
    pub hidden: bool,
    pub has_password: bool,
    /// Whether a WEP secret is the key itself or a phrase.
    pub wep_key_type: Option<WepKeyType>,
}

/// A QR code as a picture. The payload, the picture and the password are **secrets**: they
/// go from the daemon to the caller that sent the payload.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct QrImage {
    /// Always true; what cannot be shared is refused.
    pub shareable: bool,
    pub ssid: String,
    pub qr_payload: String,
    pub qr_svg: String,
    pub password: Option<String>,
}

quiet! { QrImage {} }

/// A sign-in page that may be opened once, until it expires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalIntent {
    pub launch_id: String,
    /// Names the connection the page is for.
    pub episode: String,
    pub url: String,
    pub reason: PortalMode,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalDecision {
    pub decision: PortalChoice,
    /// With `launch`.
    pub intent: Option<PortalIntent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalClaimed {
    pub intent: PortalIntent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalCompleted {
    pub launch_id: String,
    pub outcome: PortalOutcome,
}

/// What became of an answer to a secret prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretProvided {
    pub status: SecretAnswer,
    pub request_id: String,
    pub accepted: bool,
    pub save_requested: bool,
    pub persistence_status: PersistenceStatus,
    pub message: Cow<'static, str>,
}

/// The part of the daemon that answers NetworkManager when it needs a secret. All but
/// `registered` is the same for every daemon of this version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretCapabilities {
    /// NetworkManager knows this daemon and will ask it.
    pub registered: bool,
    pub agent_path: Cow<'static, str>,
    pub keyring: SecretKeyring,
    pub storage: SecretStorage,
    pub events: SecretEvents,
    pub message: Cow<'static, str>,
}

/// What the daemon did with a keyring once. It does nothing with one now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretKeyring {
    pub available: bool,
    pub persistence_supported: bool,
    pub default_save: bool,
    pub prompt_handling: Cow<'static, str>,
    pub prompt_policy: Cow<'static, str>,
    pub deprecated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStorage {
    pub provider: Cow<'static, str>,
    pub persistence_supported: bool,
    pub default_save: bool,
    pub confirmation: Cow<'static, str>,
    pub temporary_saved_profile: Cow<'static, str>,
    pub legacy_agent_owned: Cow<'static, str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretEvents {
    pub stream: Stream,
    pub implemented: bool,
    pub persistence_outcomes: bool,
}

/// What `wifi.profile.operation` answers depends on the operation, and nothing in the
/// answer names it: a caller knows what it asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProfileReply {
    Forgotten(ForgetResult),
    Details(Box<WifiProfileDetails>),
    /// To `reveal-secret`. It has a **secret**.
    Secret(WifiProfileSecret),
    /// To `share`. It has a **secret**.
    Share(WifiSharePayload),
    /// To all others.
    Done {
        status: DoneStatus,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgetStatus {
    Forgotten,
    /// Some profiles could not be deleted.
    Partial,
    Failed,
    NotSaved,
    /// Still connected, so nothing was deleted. Ask again.
    DisconnectPending,
    /// A connect to it still runs, so nothing was deleted. Ask again.
    CancellationPending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetResult {
    /// Always `forget`.
    pub operation: Cow<'static, str>,
    pub status: ForgetStatus,
    pub request_id: String,
    pub ssid: String,
    pub message: String,
    pub was_active: bool,
    pub disconnected: bool,
    pub profiles_found: usize,
    pub deleted_profiles: Vec<ForgetProfile>,
    pub failed_profiles: Vec<ForgetProfileFailure>,
    pub cancelled_connect_requests: Vec<String>,
    pub pending_connect_requests: Vec<String>,
    pub warnings: Vec<String>,
    pub portal_session_reset: bool,
    pub portal_note: Cow<'static, str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetProfile {
    pub id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetProfileFailure {
    pub id: String,
    pub path: String,
    pub message: String,
}

/// A page of the daemon's log, oldest record first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogPage {
    pub records: Vec<LogRecord>,
    /// There are more records in the direction that was asked for: before the first one
    /// here, or after the last one when the call had `after`.
    pub more: bool,
    /// The id of the newest record that the daemon looked at for this page, whether it
    /// matched or not; 0 without any. To follow the log, call again with it as `after`.
    /// Less than the `after` of the call: the log has been started anew, and so have its ids.
    #[serde(default)]
    pub newest: i64,
}

/// It may name networks, access points and pages. It has no secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogRecord {
    /// Grows with every record. `before` and `after` of a call name one.
    pub id: i64,
    pub timestamp_ms: i64,
    /// When the daemon that wrote it started, which tells restarts apart.
    pub run_ms: i64,
    pub level: LogLevel,
    /// The module that said it.
    pub target: String,
    pub message: String,
    pub fields: Value,
    /// The record is too long for a page: `message` is cut, or `fields` left out.
    pub cut: bool,
}

/// To a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
    pub streams: Vec<Stream>,
}

/// To the cancellation of a subscription or an operation. The operation may still end in
/// another way: see [the crate](crate#cancelling).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancelled {
    /// The id that was given.
    pub cancelled: String,
    pub kind: CancelledKind,
    pub cancellation_requested: bool,
}

/// The whole text of a reply, with sorted keys.
pub fn success(body: impl Serialize) -> Value {
    shelllist_daemon_core::success(crate::API, json!(body))
}
