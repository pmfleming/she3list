//! What a caller sends with a method.
//!
//! A type here refuses fields that it does not know. The text of a refusal names the type
//! and its number of fields (`expected struct SetEnabledParams with 1 element`), so the
//! name of a struct and the order of its fields are a part of the wire: where the name
//! was changed, `expecting` holds the old one.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    model::{
        EnterpriseAuth, HotspotSecurity, InterfaceName, NmObjectPath, WepKeyType, WifiBand,
        WifiConnectTarget, WifiProfileUpdate,
    },
    quiet::{Nameless, Outside, quiet},
    words::words,
};

/// For the methods without parameters. They can also be left out: an empty text counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmptyParams {}

/// For `wifi.secret.capabilities`, which has none either.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretCapabilitiesParams {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetEnabledParams {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestStatusParams {
    /// The `request_id` of the reply that started the operation.
    pub request_id: String,
}

/// Names a saved profile, by its UUID or, without one, by its path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivateProfileParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
    /// The path of the device. Without it NetworkManager chooses.
    pub device: Option<String>,
}

/// Names an active connection, by its path or, without one, by the UUID of its profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeactivateParams {
    pub path: Option<String>,
    pub uuid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatisticsWatchParams {
    /// The path of a device or the name of its interface; without it the first device.
    pub device: Option<String>,
    /// 200 to 60 000 milliseconds, otherwise 1000.
    pub interval_ms: Option<u32>,
}

/// The passphrase is a **secret**: it goes from the caller to the daemon and from there
/// to NetworkManager.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", default, deny_unknown_fields)]
pub struct HotspotStartParams {
    /// Without a name the daemon makes one up.
    pub ssid: Option<String>,
    /// Without one the daemon makes one up. The `succeeded` event tells it.
    pub passphrase: Option<String>,
    pub security: Option<HotspotSecurity>,
    pub band: Option<WifiBand>,
    pub channel: Option<u32>,
    pub hidden: bool,
    pub device: Option<String>,
}

/// Names an active VPN. With neither, the only one there is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VpnSelectParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VpnConnectParams {
    pub uuid: Option<String>,
    pub path: Option<String>,
    /// 1 to 300 seconds, otherwise 45.
    pub timeout: Option<u64>,
}

/// The text of a scanned QR code. It is a **secret**, because the passphrase is in it; the
/// daemon does not log it and names it in no refusal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct QrPayloadParams {
    pub payload: String,
}

/// As [`QrPayloadParams`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct QrConnectParams {
    pub payload: String,
    /// `false` keeps the profile only until the connection ends.
    #[serde(default)]
    pub remember: Option<bool>,
    #[serde(default)]
    pub ifname: Option<InterfaceName>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworksParams {
    /// Take what the daemon knows, and do not ask NetworkManager.
    pub cached: bool,
    pub refresh_cache: bool,
    /// Seconds.
    pub refresh_timeout: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandStatusParams {
    pub path: NmObjectPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandSetParams {
    pub path: NmObjectPath,
    pub band: WifiBand,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, expecting = "struct DbusScanParams")]
pub struct ScanParams {
    /// Seconds.
    pub timeout: Option<u64>,
    /// A scan that NetworkManager does not run is a failure, not a warning.
    pub strict: bool,
    pub cache: bool,
    pub ifname: Option<InterfaceName>,
    /// Hidden networks to ask for by name.
    #[serde(alias = "ssid")]
    pub ssids: Vec<String>,
}

/// Names a network by `key`, as `wifi.networks` gives it, or describes it in `target`:
/// one of the two. The password and those in `enterprise` are **secrets**: they go from
/// the caller to the daemon and from there to NetworkManager.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(
    remote = "Self",
    deny_unknown_fields,
    expecting = "struct DbusConnectTargetParams"
)]
pub struct ConnectTargetParams {
    /// `false` keeps the profile only until the connection ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember: Option<bool>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub target: Option<WifiConnectTarget>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub wep_key_type: Option<WepKeyType>,
    #[serde(default)]
    pub enterprise_identity: Option<String>,
    #[serde(default)]
    pub enterprise: Option<EnterpriseAuth>,
}

/// What to do with the saved profile at `path`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    remote = "Self",
    tag = "operation",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum ProfileOperationParams {
    Details {
        path: NmObjectPath,
    },
    /// Writes **every** field of the settings. Read the details first.
    Update {
        path: NmObjectPath,
        settings: Box<WifiProfileUpdate>,
    },
    /// The reply has the saved secrets as text.
    RevealSecret {
        path: NmObjectPath,
    },
    Delete {
        path: NmObjectPath,
    },
    /// Disconnects from a network and deletes all its profiles. The network is named by
    /// `key` or `target`, one of the two.
    Forget {
        #[serde(default)]
        request_id: String,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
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
    /// The reply has the passphrase as text and in a QR code.
    Share {
        path: NmObjectPath,
    },
    SetSendHostname {
        path: NmObjectPath,
        enabled: bool,
    },
}

/// The answer to a `requested` event of the stream `wifi.secret`. The password and the
/// values are **secrets**: they go from the caller to the daemon and from there to
/// NetworkManager. See [the crate](crate#prompts-for-secrets) on who may answer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct SecretProvideParams {
    /// The `request_id` of the event.
    pub request_id: String,
    /// NetworkManager is to keep them. Left out it is `true`.
    #[serde(default = "save")]
    pub save: bool,
    /// The value for `primary_secret_key` of the event.
    #[serde(default)]
    pub password: Option<String>,
    /// The values for its `secret_keys`.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// The person does not want to answer. Everything else is ignored.
    #[serde(default)]
    pub cancel: bool,
}

fn save() -> bool {
    true
}

quiet! {
    HotspotStartParams { "ssid", "security", "band", "channel", "hidden", "device" }
    QrPayloadParams {}
    QrConnectParams { "remember", "ifname" }
    ConnectTargetParams { "remember", "key", "target", "wep_key_type" }
    SecretProvideParams { "request_id", "save", "cancel" }
}

/// A text or a number in the place of the whole object may be the object as text, with its
/// secrets, and so may the name of an unknown field. The settings and the target in it are quiet
/// themselves.
impl<'de> Deserialize<'de> for ProfileOperationParams {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::deserialize(Outside(from)).map_err(Nameless::into_inner)
    }
}
impl Serialize for ProfileOperationParams {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, to)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryServicesParams {
    /// For example `_googlecast._tcp`.
    pub service_type: String,
    /// One instance to resolve. Without it all are listed.
    #[serde(default)]
    pub name: Option<String>,
    /// 0, or none: every interface.
    #[serde(default)]
    pub interface_index: Option<i32>,
    #[serde(default)]
    pub family: AddressFamily,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AddressFamily {
    #[default]
    Any,
    Ipv4,
    Ipv6,
}

/// Why a sign-in page is to be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortalMode {
    /// After a connect of this caller, once for each connection.
    Automatic,
    /// The person asked for it.
    Manual,
}

/// What became of the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortalOutcome {
    Opened,
    /// Certainly nothing was opened.
    Failed,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareParams {
    pub mode: PortalMode,
    /// With `automatic`: the connect that proves it.
    #[serde(default)]
    pub connect_request_id: Option<String>,
    #[serde(default)]
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimParams {
    pub launch_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteParams {
    pub launch_id: String,
    pub outcome: PortalOutcome,
}

words! {
    /// The kind of parameters a method takes, as the list of methods names it.
    ParameterKind {
        Empty = "empty",
        PortalPrepare = "portal-prepare",
        PortalClaim = "portal-claim",
        PortalComplete = "portal-complete",
        Enabled = "enabled",
        ActivateProfile = "activate-profile",
        Deactivate = "deactivate",
        StatisticsWatch = "statistics-watch",
        HotspotStart = "hotspot-start",
        VpnSelect = "vpn-select",
        VpnConnect = "vpn-connect",
        QrPayload = "qr-payload",
        QrConnect = "qr-connect",
        Networks = "networks",
        BandStatus = "band-status",
        BandSet = "band-set",
        Scan = "scan",
        ConnectTarget = "connect-target",
        ProfileOperation = "profile-operation",
        SecretCapabilities = "secret-capabilities",
        SecretProvide = "secret-provide",
        DiscoveryServices = "discovery-services",
        RequestStatus = "request-status",
        Logs = "logs",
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
#[serde(default, deny_unknown_fields)]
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
