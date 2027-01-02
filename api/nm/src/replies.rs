//! What the daemon answers, where it is not a type of [`crate::model`] alone.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Secret;

use crate::{
    clock::{Epoch, Revision},
    events::ConnectProgress,
    model::{
        NetworkEntry, NetworkSnapshotMetadata, WepKeyType, WifiProfileDetails, WifiProfileSecret,
        WifiSharePayload, WifiStatus,
    },
    params::{LogLevel, PortalMode, PortalOutcome},
    words::words,
};

/// The name of a state. Within one epoch a higher revision is newer. The epoch changes
/// when the daemon starts again, and then the state is new whatever its revision; when it
/// changes for another reason, `previous_epoch` names the one before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub epoch: Epoch,
    pub revision: Revision,
    pub previous_epoch: Option<Epoch>,
}

/// The Wi-Fi status as it was seen once. The same seen twice has the same `at`, whether a
/// method or the stream told it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observed {
    pub at: Publication,
    pub what: StatusReading,
}

/// The Wi-Fi status, or that there is none now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StatusReading {
    Available(Box<WifiStatus>),
    /// NetworkManager does not answer. That is **not** the same as Wi-Fi being off.
    Unavailable,
}

impl Observed {
    pub fn status(&self) -> Option<&WifiStatus> {
        match &self.what {
            StatusReading::Available(status) => Some(status),
            StatusReading::Unavailable => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworksReply {
    pub networks: Vec<NetworkEntry>,
    pub snapshot: NetworkSnapshotMetadata,
}

words! {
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
        /// A [`Persistence`](crate::events::SecretEvent::Persistence) follows.
        Pending = "pending",
        NotStarted = "not_started",
    }
    /// What an operation does.
    OperationKind {
        Connect = "connect",
        Scan = "scan",
        Band = "band",
        Statistics = "statistics",
        Hotspot = "hotspot",
        Vpn = "vpn",
    }
    ForgetStatus {
        Forgotten = "forgotten",
        /// Some profiles could not be deleted.
        Partial = "partial",
        Failed = "failed",
        NotSaved = "not-saved",
        /// Still connected, so nothing was deleted. Ask again.
        DisconnectPending = "disconnect-pending",
        /// A connect to it still runs, so nothing was deleted. Ask again.
        CancellationPending = "cancellation-pending",
    }
}

/// An operation runs. How it goes on, to its end, comes after this answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    pub request_id: String,
}

/// [`Started`] with the device that is watched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatisticsStarted {
    pub request_id: String,
    pub device_path: String,
    pub device_iface: String,
    pub interval_ms: u32,
}

/// Where an operation is. Only the connection that began it gets more than `Unknown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RequestStatus {
    Running {
        kind: OperationKind,
        elapsed_ms: u64,
        /// Grows with everything that a connect tells of itself. It compares two looks at
        /// this operation, and nothing else.
        revision: Revision,
        /// What a connect told last. Other operations have none here; watch them.
        last: Option<Box<ConnectProgress>>,
        /// Somebody cancelled it, or it has had its time, and it lets go. `false` for a connect
        /// that ends because NetworkManager went away before that.
        cancellation_requested: bool,
        /// Its time was over before anybody cancelled it.
        timed_out: bool,
    },
    /// Only a connect is remembered when it ended, for five minutes.
    Finished {
        revision: Revision,
        outcome: Box<ConnectProgress>,
    },
    /// Never begun, ended, or not of this caller.
    Unknown,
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

/// A QR code as a picture, for the caller that sent its text.
#[derive(Debug, Serialize, Deserialize)]
pub struct QrImage {
    pub ssid: String,
    pub qr_payload: Secret<String>,
    pub qr_svg: Secret<String>,
    pub password: Option<Secret<String>>,
}

/// A sign-in page that may be opened once, until it expires.
///
/// The daemon also keeps it in a file, see `daemons/nm/src/portal/ledger.rs`. A change here
/// is a change of that file.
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
    /// With `Launch`.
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
}

/// The part of the daemon that answers NetworkManager when it needs a secret. All but
/// `registered` is the same for every daemon of this version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretCapabilities {
    /// NetworkManager knows this daemon and will ask it.
    pub registered: bool,
    pub agent_path: Cow<'static, str>,
    pub storage: SecretStorage,
}

/// Who keeps the secrets of a saved profile. The daemon keeps none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStorage {
    pub provider: Cow<'static, str>,
    pub persistence_supported: bool,
    pub default_save: bool,
}

/// What `wifi.profile.operation` answers depends on the operation.
#[derive(Debug, Serialize, Deserialize)]
pub enum ProfileReply {
    Forgotten(ForgetResult),
    Details(Box<WifiProfileDetails>),
    /// To `RevealSecret`.
    Secret(WifiProfileSecret),
    Share(WifiSharePayload),
    /// To all others. `message` says what was done.
    Done {
        message: Cow<'static, str>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetResult {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage {
    pub records: Vec<LogRecord>,
    /// There are more records in the direction that was asked for: before the first one
    /// here, or after the last one when the call had `after`.
    pub more: bool,
    /// The id of the newest record that the daemon looked at for this page, whether it
    /// matched or not; 0 without any. To follow the log, call again with it as `after`.
    /// Less than the `after` of the call: the log has been started anew, and so have its ids.
    pub newest: i64,
}

/// It may name networks, access points and pages. It has no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fields: Vec<LogField>,
    /// The record is too long for a page: `message` is cut, or `fields` left out.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogField {
    pub name: String,
    /// A text stands as it is, everything else as it would be printed.
    pub value: LogValue,
}

/// Apart, so that a text `1` and the number are printed as what they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogValue {
    Text(String),
    Other(String),
}
