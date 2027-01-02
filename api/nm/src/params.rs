//! What a caller sends with a method.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Secret;

use crate::{
    model::{
        EnterpriseAuth, HotspotSecurity, InterfaceName, NmObjectPath, WepKeyType, WifiBand,
        WifiConnectTarget, WifiProfileUpdate,
    },
    words::words,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetEnabledParams {
    pub enabled: bool,
}

/// Names an operation that was begun on this connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationParams {
    /// The `request_id` of the answer that began it.
    pub request_id: String,
}

/// Names a saved profile, by its UUID or, without one, by its path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivateProfileParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
    /// The path of the device. Without it NetworkManager chooses.
    pub device: Option<String>,
}

/// Names an active connection, by its path or, without one, by the UUID of its profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeactivateParams {
    pub path: Option<String>,
    pub uuid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatisticsWatchParams {
    /// The path of a device or the name of its interface; without it the first device.
    pub device: Option<String>,
    /// 200 to 60 000 milliseconds, otherwise 1000.
    pub interval_ms: Option<u32>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct HotspotStartParams {
    /// Without a name the daemon makes one up.
    pub ssid: Option<String>,
    /// Without one the daemon makes one up, and tells it when the hotspot has started.
    pub passphrase: Option<Secret<String>>,
    pub security: Option<HotspotSecurity>,
    pub band: Option<WifiBand>,
    pub channel: Option<u32>,
    pub hidden: bool,
    pub device: Option<String>,
}

/// Names an active VPN. With neither it is the only one that is active. When there are more,
/// the answer is `Invalid` with the field `uuid` and the rule `Missing`, and all stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnSelectParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnConnectParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
    /// 1 to 300 seconds, otherwise 45.
    pub timeout: Option<u64>,
}

/// The text of a scanned QR code. All of it is a secret, because the passphrase is in it.
#[derive(Debug, Serialize, Deserialize)]
pub struct QrPayloadParams {
    pub payload: Secret<String>,
}

/// As [`QrPayloadParams`].
#[derive(Debug, Serialize, Deserialize)]
pub struct QrConnectParams {
    pub payload: Secret<String>,
    /// `false` keeps the profile only until the connection ends.
    pub remember: Option<bool>,
    pub ifname: Option<InterfaceName>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworksParams {
    /// Take what the daemon knows, and do not ask NetworkManager.
    pub cached: bool,
    pub refresh_cache: bool,
    /// Seconds.
    pub refresh_timeout: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BandStatusParams {
    pub path: NmObjectPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BandSetParams {
    pub path: NmObjectPath,
    pub band: WifiBand,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanParams {
    /// Seconds.
    pub timeout: Option<u64>,
    /// A scan that NetworkManager does not run is a failure, not a warning.
    pub strict: bool,
    pub cache: bool,
    pub ifname: Option<InterfaceName>,
    /// Hidden networks to ask for by name.
    pub ssids: Vec<String>,
}

/// Names a network by `key`, as `wifi.networks` gives it, or describes it in `target`:
/// one of the two. The daemon gives the secrets to NetworkManager and keeps none.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ConnectTargetParams {
    /// `false` keeps the profile only until the connection ends.
    pub remember: Option<bool>,
    pub key: Option<String>,
    pub target: Option<WifiConnectTarget>,
    /// Of the network, or of the login in `enterprise`.
    pub password: Option<Secret<String>>,
    /// Opens the private key that the login names.
    pub private_key_password: Option<Secret<String>>,
    /// Opens the card that the login uses.
    pub pin: Option<Secret<String>>,
    pub wep_key_type: Option<WepKeyType>,
    pub enterprise_identity: Option<String>,
    /// For a network that is named by `key`. A `target` has its own.
    pub enterprise: Option<EnterpriseAuth>,
}

/// What to do with the saved profile at `path`.
#[derive(Debug, Serialize, Deserialize)]
pub enum ProfileOperationParams {
    Details {
        path: NmObjectPath,
    },
    /// Writes **every** field of the settings. Read the details first.
    Update {
        path: NmObjectPath,
        settings: Box<WifiProfileUpdate>,
    },
    /// The answer has the saved secrets.
    RevealSecret {
        path: NmObjectPath,
    },
    Delete {
        path: NmObjectPath,
    },
    /// Disconnects from a network and deletes all its profiles. The network is named by
    /// `key` or `target`, one of the two.
    Forget {
        /// Comes back in the answer, and means nothing to the daemon.
        request_id: String,
        key: Option<String>,
        target: Option<Box<WifiConnectTarget>>,
    },
    SetRemember {
        path: NmObjectPath,
        enabled: bool,
    },
    SetAutoconnect {
        path: NmObjectPath,
        enabled: bool,
    },
    SetCasting {
        path: NmObjectPath,
        enabled: bool,
    },
    SetMacRandomization {
        path: NmObjectPath,
        randomized: bool,
    },
    /// The answer has the passphrase, and the code with it in it.
    Share {
        path: NmObjectPath,
    },
    SetSendHostname {
        path: NmObjectPath,
        enabled: bool,
    },
}

/// The answer to a [`Requested`](crate::events::SecretEvent::Requested) prompt. See
/// [the crate](crate#prompts-for-secrets) on who may answer.
#[derive(Debug, Serialize, Deserialize)]
pub struct SecretProvideParams {
    /// The `request_id` of the prompt.
    pub request_id: String,
    /// NetworkManager is to keep them.
    pub save: bool,
    /// The value for `primary_secret_key` of the prompt.
    pub password: Option<Secret<String>>,
    /// The values for its `secret_keys`.
    pub values: BTreeMap<String, Secret<String>>,
    /// The person does not want to answer. Everything else is ignored.
    pub cancel: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryServicesParams {
    /// For example `_googlecast._tcp`.
    pub service_type: String,
    /// One instance to resolve. Without it all are listed.
    pub name: Option<String>,
    /// 0, or none: every interface.
    pub interface_index: Option<i32>,
    pub family: AddressFamily,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareParams {
    pub mode: PortalMode,
    /// With `Automatic`: the connect that proves it.
    pub connect_request_id: Option<String>,
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimParams {
    pub launch_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteParams {
    pub launch_id: String,
    pub outcome: PortalOutcome,
}

words! {
    AddressFamily { Any = "any", Ipv4 = "ipv4", Ipv6 = "ipv6" }

    /// Why a sign-in page is to be opened.
    PortalMode {
        /// After a connect of this caller, once for each connection.
        Automatic = "automatic",
        /// The person asked for it.
        Manual = "manual",
    }

    /// What became of the browser.
    PortalOutcome {
        Opened = "opened",
        /// Certainly nothing was opened.
        Failed = "failed",
        Uncertain = "uncertain",
    }

    /// How much a record of the log matters, the most first.
    LogLevel {
        Error = "error",
        Warn = "warn",
        Info = "info",
        Debug = "debug",
        Trace = "trace",
    }
}

/// The most records of a page.
pub const MAX_LOG_RECORDS: u32 = 500;

/// Without `after` and `before`: the newest records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsParams {
    /// Milliseconds since 1970. Only records of this time and later.
    pub since_ms: Option<i64>,
    /// This level and those that matter more.
    pub level: LogLevel,
    /// Only records with this text in the target, message or fields. Case is ignored.
    pub contains: Option<String>,
    /// Only records after the one with this id, the oldest of them first: to follow the
    /// log, call again with the [`newest`](crate::replies::LogPage::newest) of the reply.
    pub after: Option<i64>,
    /// Only records before the one with this id: to go back, call again with the first
    /// id. Not together with `after`.
    pub before: Option<i64>,
    /// 1 to [`MAX_LOG_RECORDS`]. The page may have fewer although there are more, because the
    /// daemon also keeps it below 1 MiB.
    pub limit: u32,
}

impl Default for LogsParams {
    fn default() -> Self {
        Self {
            since_ms: None,
            level: LogLevel::Debug,
            contains: None,
            after: None,
            before: None,
            limit: 100,
        }
    }
}
