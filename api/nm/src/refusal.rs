//! Why a call was refused or an operation failed.
//!
//! A refusal has a `code`, a `message` for people, and `details`. The daemon always puts
//! `operation` and `source` into the details; what else is there depends on the case, and
//! a caller must do without. `transport` is `dbus` also for a call over the socket.
//!
//! The daemons' common code refuses some calls before this daemon sees them, with codes
//! that are not in [`ErrorCode`]: `request-not-found` for the cancellation of something
//! that is not there, and `unsupported-operation`, `request-too-large` and others like it.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use shelllist_daemon_core::ApiError;

use crate::{API, words::words};

/// What is known about a failure beside its message.
pub type Details = Map<String, Value>;

words! {
    /// The code of a refusal of this daemon.
    ErrorCode or Unknown {
        ValidationError = "validation-error",
        NetworkmanagerUnavailable = "networkmanager-unavailable",
        /// What the caller saw is out of date: read again and repeat.
        Conflict = "conflict",
        AuthorizationRequired = "authorization-required",
        NotFound = "not-found",
        Timeout = "timeout",
        /// NetworkManager did not say whether it did what was asked. Read the state before
        /// asking again.
        OutcomeUnknown = "outcome-unknown",
        Cancelled = "cancelled",
        SecretRequired = "secret-required",
        WrongPassword = "wrong-password",
        PasswordUnavailable = "password-unavailable",
        UnsupportedAuth = "unsupported-auth",
        DhcpFailed = "dhcp-failed",
        ActivationFailed = "activation-failed",
        SubprocessFailed = "subprocess-failed",
        InternalError = "internal-error",
        Unknown = "unknown",
    }

    /// `operation` in the details: what the daemon was doing.
    ErrorOperation or Unknown {
        Initialize = "initialize",
        ParseRequest = "parse-request",
        ConnectSystemBus = "connect-system-bus",
        CreateDbusProxy = "create-dbus-proxy",
        Status = "status",
        Connectivity = "connectivity",
        Discovery = "discovery",
        Logs = "logs",
        Inventory = "inventory",
        Statistics = "statistics",
        HotspotOperation = "hotspot-operation",
        VpnOperation = "vpn-operation",
        QrOperation = "qr-operation",
        Networks = "networks",
        BandOperation = "band-operation",
        Scan = "scan",
        Connect = "connect",
        Disconnect = "disconnect",
        ProfileOperation = "profile-operation",
        Subscribe = "subscribe",
        SecretOperation = "secret-operation",
        SerializeResponse = "serialize-response",
        EmitEvent = "emit-event",
        Unknown = "unknown",
    }

    /// `source` in the details: who said no.
    ErrorSource or Internal {
        Validation = "validation",
        Dbus = "dbus",
        Io = "io",
        Subprocess = "subprocess",
        Serialization = "serialization",
        NetworkManager = "network-manager",
        Cancellation = "cancellation",
        Internal = "internal",
    }
}

/// A failure in the data of an event. The event has it a second time as its `error`, for
/// callers that look for one in every event alike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub code: ErrorCode,
    pub message: String,
    pub details: Details,
}

/// The whole text of a refusal, with sorted keys. It has an empty `data`, which readers
/// that expect some do not stumble over.
pub fn refusal(error: ApiError) -> Value {
    let mut envelope = shelllist_daemon_core::error(API, error);
    envelope["data"] = json!({});
    envelope.sort_all_objects();
    envelope
}
