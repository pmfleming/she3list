//! What the messages talk about: networks, saved profiles, the state of the link, and
//! the values a caller sends back. How the daemon works them out stays in the daemon.
use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

mod discovery;
mod health;
mod identity;
mod network;
mod outcomes;
pub mod prompts;
pub mod reason;
mod states;
mod wire_v1;

pub use discovery::*;
pub use health::*;
pub use identity::{Bssid, InterfaceName, InvalidName, NmObjectPath, Ssid};
pub use network::*;
pub use outcomes::*;
pub use prompts::HiddenPrompt;
pub use reason::{ReasonCategory, TypedReason};
pub use states::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectFailureReason {
    SecretRequired,
    WrongPassword,
    PasswordUnavailable,
    AuthorizationRequired,
    UnsupportedAuth,
    ValidationError,
    NotFound,
    Timeout,
    DhcpFailed,
    ActivationFailed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectEnginePath {
    AlreadyActive,
    Dbus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectPhase {
    Starting,
    TryingAccessPoint,
    CheckingActive,
    ActivatingSavedProfile,
    CreatingProfile,
    Rescanning,
    Verifying,
    RetryingAlternative,
    Connected,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectCandidateInfo {
    pub attempt: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bssid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strength: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectAttemptSummary {
    pub attempt: usize,
    pub status: AttemptStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ConnectFailureReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bssid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<u32>,
    pub duration_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectTargetIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network_key: Option<String>,
    pub ssid: String,
    pub ssid_bytes: Vec<u8>,
    pub ssid_hex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_iface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_point_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bssid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkSnapshotSource {
    Cache,
    NetworkManager,
    Scan,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkSnapshotMetadata {
    pub source: NetworkSnapshotSource,
    pub updated_at_ms: u64,
    pub age_ms: u64,
    pub stale: bool,
    pub scanning: bool,
    pub refresh_requested: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_prompt: Option<NetworkConnectPrompt>,
    pub status: ConnectStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ConnectFailureReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<ConnectEnginePath>,
    pub ssid: String,
    pub message: String,
    pub connectivity: Option<ConnectivityStatus>,
    /// The activation this success proved. NetworkManager usually probes for a
    /// portal after the link is up, so a later verdict is matched against this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_connection: Option<Box<PrimaryConnectionIdentity>>,
    pub suggest_open_portal: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<ConnectAttemptSummary>,
    #[serde(default)]
    pub fallback_used: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DisconnectResult {
    pub status: DisconnectStatus,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WifiPowerResult {
    pub enabled: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RadioStatus {
    pub wireless_enabled: bool,
    pub wireless_hardware_enabled: bool,
    pub wireless_available: bool,
    pub wwan_enabled: bool,
    pub wwan_hardware_enabled: bool,
    pub wwan_available: bool,
    pub airplane_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RadioPowerResult {
    pub radios: RadioStatus,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WifiStatus {
    pub hidden_prompt: HiddenPrompt,
    pub enabled: bool,
    pub radios: RadioStatus,
    pub active: bool,
    pub device_iface: Option<String>,
    pub device_path: Option<String>,
    pub active_connection_path: Option<String>,
    pub access_point: Option<AccessPoint>,
    pub network: Option<NetworkEntry>,
    pub profile: Option<SavedWifiConnection>,
    pub connectivity: Option<ConnectivityStatus>,
    pub ip4: Option<IpStatus>,
    pub ip6: Option<IpStatus>,
    pub wireless: Option<WirelessStatus>,
    pub metered: Option<MeteredStatus>,
    pub active_since_ms: Option<u64>,
    /// Device and active-connection transition detail for the active link.
    pub link: Option<LinkStateStatus>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct LinkStateStatus {
    pub device_state: u32,
    pub device_state_name: DeviceState,
    pub device_state_reason: TypedReason,
    pub active_connection_state: Option<u32>,
    pub active_connection_state_name: Option<ActiveState>,
    pub active_connection_state_flags: Option<u32>,
    /// True while this active connection is NetworkManager's primary connection.
    pub primary: bool,
    pub default4: bool,
    pub default6: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectionDetails {
    pub ip4: Option<IpStatus>,
    #[serde(default)]
    pub ip6: Option<IpStatus>,
    pub wireless: Option<WirelessStatus>,
    pub metered: Option<MeteredStatus>,
    pub active_since_ms: Option<u64>,
    pub updated_at_ms: u64,
}

/// Address-family-neutral wire shape; the containing `ip4`/`ip6` field selects
/// the family. Both families retain the legacy first-address fields.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
pub struct IpStatus {
    /// First active address; kept beside `addresses` for existing clients.
    pub address: Option<String>,
    /// Prefix length of `address`.
    pub prefix: Option<u32>,
    #[serde(default)]
    pub addresses: Vec<IpAddressEntry>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub searches: Vec<String>,
    #[serde(default)]
    pub routes: Vec<IpRouteEntry>,
    pub dhcp_lease: Option<DhcpLeaseStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct IpAddressEntry {
    pub address: String,
    pub prefix: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct IpRouteEntry {
    pub dest: String,
    pub prefix: u32,
    pub next_hop: Option<String>,
    pub metric: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DhcpLeaseStatus {
    pub server_identifier: Option<String>,
    pub domain_name: Option<String>,
    pub lease_time_seconds: Option<u64>,
    pub expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WirelessStatus {
    /// NetworkManager's single current wireless bitrate, when exposed by the device.
    pub bitrate_mbps: Option<u32>,
    /// Directional transmit bitrate measured directly via nl80211 when available.
    pub tx_bitrate_mbps: Option<f64>,
    /// Directional receive bitrate measured directly via nl80211 when available.
    pub rx_bitrate_mbps: Option<f64>,
    pub mac_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct MeteredStatus {
    pub code: u32,
    pub state: String,
    pub metered: Option<bool>,
    pub guessed: bool,
}

#[derive(PartialEq, Eq, Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WepKeyType {
    Key,
    Phrase,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(remote = "Self")]
pub struct WifiSharePayload {
    pub status: ShareStatus,
    pub shareable: bool,
    pub reason: Option<String>,
    pub path: String,
    pub id: String,
    pub ssid: String,
    pub auth_type: Option<String>,
    pub qr_payload: Option<String>,
    pub qr_svg: Option<String>,
    pub password: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SavedWifiConnection {
    pub path: String,
    pub id: String,
    /// Human-readable display form of the SSID. This may be lossy for non-UTF-8 SSIDs.
    pub ssid: String,
    /// Exact SSID bytes used for identity/matching.
    pub ssid_bytes: Vec<u8>,
    /// Native retention state; absent when the backend cannot verify it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember: Option<bool>,
    pub autoconnect: bool,
    /// Whether this profile explicitly permits mDNS discovery used by casting devices.
    /// Inherited policy is reported as disabled, matching the required host mdns=0
    /// default. This is saved policy, not proof of live resolver/firewall/application state.
    #[serde(default)]
    pub casting_enabled: bool,
    #[serde(default)]
    pub privacy: ProfilePrivacy,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ProfilePrivacy {
    pub mac_address_policy: String,
    pub randomized_mac: bool,
    pub send_hostname: bool,
}

impl Default for ProfilePrivacy {
    fn default() -> Self {
        Self {
            mac_address_policy: "default".to_string(),
            randomized_mac: false,
            send_hostname: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum WifiBand {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "2.4")]
    Ghz2_4,
    #[serde(rename = "5")]
    Ghz5,
    #[serde(rename = "6")]
    Ghz6,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WifiBandStatus {
    pub path: String,
    pub id: String,
    pub ssid: String,
    pub device_iface: String,
    pub current: WifiBand,
    pub selected: WifiBand,
    pub available: Vec<WifiBand>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WifiBandSelectionResult {
    pub status: BandSelectionStatus,
    pub changed: bool,
    pub band: WifiBandStatus,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct WifiProfileDetails {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub ssid: String,
    /// Optimistic-concurrency token for this profile's current settings.
    /// Pass it back as `expected_version` to reject a stale overwrite.
    pub version: String,
    pub autoconnect: bool,
    pub autoconnect_priority: i32,
    pub metered: String,
    pub hidden: bool,
    pub mac_address_policy: String,
    /// Exact cloned MAC when the policy is a literal address rather than a keyword.
    pub cloned_mac_address: Option<String>,
    /// Restricts the profile to one adapter by permanent MAC.
    pub mac_address: Option<String>,
    /// Restricts the profile to one access point.
    pub bssid: Option<String>,
    pub mtu: Option<u32>,
    pub mode: String,
    pub band: WifiBand,
    pub channel: Option<u32>,
    pub send_hostname: bool,
    pub casting_enabled: bool,
    pub permissions: Vec<String>,
    pub firewall_zone: Option<String>,
    /// Secondary connection UUIDs, typically a VPN started with this profile.
    pub secondaries: Vec<String>,
    pub security_type: String,
    pub enterprise: Option<ProfileEnterpriseSettings>,
    pub ipv4: ProfileIpSettings,
    pub ipv6: ProfileIpSettings,
}

/// NetworkManager secret storage flags, rendered as named booleans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct SecretFlags {
    pub code: u32,
    pub agent_owned: bool,
    pub not_saved: bool,
    pub not_required: bool,
}

/// Complete existing 802.1X configuration for a saved profile. Secret values
/// are never included here; only their storage flags are.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
pub struct ProfileEnterpriseSettings {
    pub eap: Vec<String>,
    pub identity: Option<String>,
    pub anonymous_identity: Option<String>,
    pub domain_suffix_match: Option<String>,
    pub domain_match: Option<String>,
    pub subject_match: Option<String>,
    pub altsubject_matches: Vec<String>,
    pub ca_cert: Option<String>,
    pub ca_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase2_ca_path: Option<String>,
    pub system_ca_certs: bool,
    pub client_cert: Option<String>,
    pub private_key: Option<String>,
    pub phase1_peapver: Option<String>,
    pub phase1_peaplabel: Option<String>,
    pub phase1_fast_provisioning: Option<String>,
    pub phase1_auth_flags: Option<u32>,
    pub phase2_auth: Option<String>,
    pub phase2_autheap: Option<String>,
    pub phase2_ca_cert: Option<String>,
    pub phase2_client_cert: Option<String>,
    pub phase2_private_key: Option<String>,
    pub phase2_domain_suffix_match: Option<String>,
    pub phase2_subject_match: Option<String>,
    pub phase2_altsubject_matches: Vec<String>,
    pub pac_file: Option<String>,
    pub password_flags: SecretFlags,
    pub private_key_password_flags: SecretFlags,
    pub phase2_private_key_password_flags: SecretFlags,
    pub ca_cert_password_flags: SecretFlags,
    pub client_cert_password_flags: SecretFlags,
    pub pin_flags: SecretFlags,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ProfileIpSettings {
    pub method: String,
    pub addresses: Vec<TargetIpAddress>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub routes: Vec<TargetIpRoute>,
    pub ignore_auto_dns: bool,
    pub ignore_auto_routes: bool,
    pub never_default: bool,
    /// False means this address family must succeed for the connection to activate.
    pub may_fail: bool,
    pub dns_search: Vec<String>,
    pub route_metric: Option<i64>,
    pub dhcp_hostname: Option<String>,
    /// IPv4 only.
    pub dhcp_client_id: Option<String>,
    /// IPv4 duplicate-address-detection timeout in milliseconds; -1 is the default.
    pub dad_timeout: Option<i32>,
    /// IPv6 only: -1 unknown, 0 disabled, 1 prefer public, 2 prefer temporary.
    pub ip6_privacy: Option<i32>,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(remote = "Self")]
pub struct WifiProfileSecret {
    pub path: String,
    pub available: bool,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setting_name: Option<String>,
    pub secret_keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_secret_key: Option<String>,
    /// Named secret values for multi-field WEP and 802.1X profile editors.
    pub values: BTreeMap<String, String>,
    /// Compatibility alias for the primary secret value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

#[derive(Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(remote = "Self", default, deny_unknown_fields)]
pub struct WifiProfileUpdate {
    pub autoconnect: bool,
    pub metered: String,
    pub hidden: bool,
    pub mac_address_policy: String,
    pub send_hostname: bool,
    pub ipv4: TargetIpSettings,
    pub ipv6: TargetIpSettings,
    /// Compatibility input for replacing the profile's primary secret.
    pub password: Option<String>,
    /// Named replacements for supported security-setting secrets.
    pub secrets: BTreeMap<String, String>,
    /// Rejects the update when the profile changed since this token was read.
    pub expected_version: Option<String>,
    pub advanced: WifiProfileAdvancedUpdate,
}

/// Advanced profile fields. Every field is optional; `None` leaves the saved
/// value untouched, and an explicit `Some(None)`-style clear uses an empty
/// string or zero as documented per field.
#[derive(Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(remote = "Self", default, deny_unknown_fields)]
pub struct WifiProfileAdvancedUpdate {
    pub autoconnect_priority: Option<i32>,
    /// Empty string clears the restriction.
    pub bssid: Option<String>,
    /// Empty string clears the adapter restriction.
    pub mac_address: Option<String>,
    /// Exact cloned MAC; overrides `mac_address_policy` when set.
    pub cloned_mac_address: Option<String>,
    /// Zero restores NetworkManager's automatic MTU.
    pub mtu: Option<u32>,
    pub mode: Option<String>,
    pub band: Option<WifiBand>,
    /// Zero clears the channel lock.
    pub channel: Option<u32>,
    /// Empty list makes the profile available to every user.
    pub permissions: Option<Vec<String>>,
    /// Saves resolve-only/disabled mDNS and reapplies only that field on active devices.
    pub casting_enabled: Option<bool>,
    /// Empty string restores the default firewall zone.
    pub firewall_zone: Option<String>,
    pub secondaries: Option<Vec<String>>,
    pub ipv4_dhcp_client_id: Option<String>,
    pub ipv4_dhcp_hostname: Option<String>,
    /// Seconds; -1 restores NetworkManager's default duplicate-address detection.
    pub ipv4_dad_timeout: Option<i32>,
    pub ipv4_never_default: Option<bool>,
    pub ipv6_never_default: Option<bool>,
    pub ipv4_ignore_auto_routes: Option<bool>,
    pub ipv6_ignore_auto_routes: Option<bool>,
    /// False marks the address family required for the connection to succeed.
    pub ipv4_may_fail: Option<bool>,
    pub ipv6_may_fail: Option<bool>,
    /// NetworkManager ip6-privacy: -1 unknown, 0 disabled, 1 prefer public, 2 prefer temporary.
    pub ipv6_privacy: Option<i32>,
    pub enterprise: Option<ProfileEnterpriseUpdate>,
}

/// 802.1X fields a frontend can round-trip. Secret values move through the
/// existing `secrets` map, never through this structure.
#[derive(Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(remote = "Self", default, deny_unknown_fields)]
pub struct ProfileEnterpriseUpdate {
    pub eap: Option<Vec<String>>,
    pub identity: Option<String>,
    pub anonymous_identity: Option<String>,
    pub domain_suffix_match: Option<String>,
    pub domain_match: Option<String>,
    pub subject_match: Option<String>,
    pub altsubject_matches: Option<Vec<String>>,
    pub ca_cert: Option<String>,
    pub ca_path: Option<String>,
    pub phase2_ca_path: Option<String>,
    pub system_ca_certs: Option<bool>,
    pub client_cert: Option<String>,
    pub private_key: Option<String>,
    pub phase1_peapver: Option<String>,
    pub phase1_peaplabel: Option<String>,
    pub phase1_fast_provisioning: Option<String>,
    pub phase1_auth_flags: Option<u32>,
    pub phase2_auth: Option<String>,
    pub phase2_autheap: Option<String>,
    pub phase2_ca_cert: Option<String>,
    pub phase2_client_cert: Option<String>,
    pub phase2_private_key: Option<String>,
    pub phase2_domain_suffix_match: Option<String>,
    pub phase2_subject_match: Option<String>,
    pub phase2_altsubject_matches: Option<Vec<String>>,
    pub pac_file: Option<String>,
    pub password_flags: Option<u32>,
    pub private_key_password_flags: Option<u32>,
    pub phase2_private_key_password_flags: Option<u32>,
    pub ca_cert_password_flags: Option<u32>,
    pub client_cert_password_flags: Option<u32>,
    pub pin_flags: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Security {
    Open,
    Owe,
    OweTransition,
    Wpa,
    Wpa2Or3,
    Wep,
    Enterprise,
    Other(String),
}

impl Security {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Open => "--",
            Self::Owe => "OWE",
            Self::OweTransition => "OWE-TM",
            Self::Wpa => "WPA",
            Self::Wpa2Or3 => "WPA2/3",
            Self::Wep => "WEP",
            Self::Enterprise => "Enterprise",
            Self::Other(value) => value,
        }
    }
}

impl Default for Security {
    fn default() -> Self {
        Self::Other(String::new())
    }
}

impl std::fmt::Display for Security {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Security {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Security {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "--" | "open" | "none" => Self::Open,
            "OWE" | "owe" => Self::Owe,
            "OWE-TM" | "owe-tm" => Self::OweTransition,
            "WPA" => Self::Wpa,
            "WPA2/3" => Self::Wpa2Or3,
            "WEP" | "wep" => Self::Wep,
            "Enterprise" => Self::Enterprise,
            _ => Self::Other(value),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecurityClass {
    Open,
    EnhancedOpen,
    Legacy,
    Personal,
    Enterprise,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WifiConnectTarget {
    pub ssid: Ssid,
    pub ap_path: Option<NmObjectPath>,
    pub bssid: Option<Bssid>,
    pub ifname: Option<InterfaceName>,
    pub device_path: Option<NmObjectPath>,
    /// Optional NetworkManager connection id requested by the frontend.
    pub connection_name: Option<String>,
    /// Restrict a newly-created connection to the current user when supported.
    pub private: bool,
    pub hidden: bool,
    pub security: Option<Security>,
    /// NetworkManager key-management hint for hidden or ambiguous targets.
    pub key_mgmt: Option<String>,
    /// Optional structured 802.1X/EAP credentials for enterprise Wi-Fi creation.
    pub enterprise: Option<EnterpriseAuth>,
    /// Optional profile/IP settings to apply when creating cloned/new profiles.
    pub profile: TargetProfileSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionReadiness {
    Ready,
    NeedsPassword,
    NeedsEnterpriseCredentials,
    Unsupported { reason: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkCapabilities {
    pub readiness: ConnectionReadiness,
    pub has_profile: bool,
    pub can_share_qr: bool,
}

impl NetworkCapabilities {
    fn v1_readiness(&self) -> (bool, bool, bool, bool, bool, bool, bool, Option<&str>) {
        match &self.readiness {
            ConnectionReadiness::Ready => (true, true, false, false, false, false, true, None),
            ConnectionReadiness::NeedsPassword => {
                (true, false, true, true, false, false, true, None)
            }
            ConnectionReadiness::NeedsEnterpriseCredentials => {
                (true, false, false, false, true, true, true, None)
            }
            ConnectionReadiness::Unsupported { reason } => (
                false,
                false,
                false,
                false,
                false,
                false,
                false,
                reason.as_deref(),
            ),
        }
    }
}

#[derive(Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(remote = "Self", default)]
pub struct EnterpriseAuth {
    /// NetworkManager 802.1X EAP methods, e.g. ["peap"], ["ttls"], ["tls"], ["pwd"].
    pub eap: Vec<String>,
    pub identity: Option<String>,
    pub anonymous_identity: Option<String>,
    pub password: Option<String>,
    pub phase2_auth: Option<String>,
    pub ca_cert: Option<String>,
    pub ca_path: Option<String>,
    pub domain_suffix_match: Option<String>,
    pub subject_match: Option<String>,
    pub altsubject_matches: Vec<String>,
    pub openssl_ciphers: Option<String>,
    pub phase1_peapver: Option<String>,
    pub phase1_peaplabel: Option<String>,
    pub phase1_fast_provisioning: Option<String>,
    pub client_cert: Option<String>,
    pub private_key: Option<String>,
    pub private_key_password: Option<String>,
    pub pin: Option<String>,
    pub pac_file: Option<String>,
    /// Optional override for unusual hidden-network cases. Visible APs derive this from AP flags.
    pub key_mgmt: Option<String>,
    pub system_ca_certs: Option<bool>,
    pub password_flags: Option<u32>,
    pub private_key_password_flags: Option<u32>,
    pub pin_flags: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TargetProfileSettings {
    /// False creates a volatile profile without changing any saved profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remember: Option<bool>,
    pub autoconnect: Option<bool>,
    pub autoconnect_priority: Option<i32>,
    pub metered: Option<String>,
    pub cloned_mac_address: Option<String>,
    pub send_hostname: Option<bool>,
    pub ipv4: Option<TargetIpSettings>,
    pub ipv6: Option<TargetIpSettings>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TargetIpSettings {
    pub method: Option<String>,
    pub addresses: Vec<TargetIpAddress>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub routes: Vec<TargetIpRoute>,
    pub route_metric: Option<i64>,
    pub ignore_auto_dns: Option<bool>,
    pub dns_search: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TargetIpAddress {
    pub address: String,
    pub prefix: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TargetIpRoute {
    pub dest: String,
    pub prefix: u32,
    pub next_hop: Option<String>,
    pub metric: Option<u32>,
    pub table: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthKind {
    SavedProfile,
    Open,
    Owe,
    WpaPersonal,
    Wep,
    WpaEnterprise,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAuth {
    pub kind: AuthKind,
    pub key_management: Vec<String>,
    pub required_fields: Vec<String>,
    pub optional_fields: Vec<String>,
    pub note: Option<String>,
}

impl NetworkAuth {
    pub fn new(
        kind: AuthKind,
        key_management: Vec<String>,
        required_fields: Vec<String>,
        optional_fields: Vec<String>,
        note: Option<String>,
    ) -> Self {
        Self {
            kind,
            key_management,
            required_fields,
            optional_fields,
            note,
        }
    }

    pub fn supported(&self) -> bool {
        self.kind != AuthKind::Unsupported
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PromptKind {
    None,
    Password,
    Enterprise,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkConnectPrompt {
    pub kind: PromptKind,
    pub required_fields: Vec<String>,
    pub optional_fields: Vec<String>,
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enterprise_defaults: Option<EnterpriseAuth>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkShareHint {
    pub shareable: bool,
    pub reason: Option<String>,
    #[serde(default)]
    pub requires_profile_secret_check: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_payload: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkPortalHint {
    pub auto_open_on_connect: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkEntry {
    #[serde(flatten)]
    pub access_point: AccessPoint,
    pub security_class: SecurityClass,
    /// Stable frontend selection key.
    pub key: String,
    /// Exact APs in this group; `access_point` is the preferred AP.
    #[serde(default)]
    pub access_points: Vec<AccessPoint>,
    pub primary_profile: Option<SavedWifiConnection>,
    pub profiles: Vec<SavedWifiConnection>,
    pub capabilities: NetworkCapabilities,
    pub auth: NetworkAuth,
    pub connect_prompt: NetworkConnectPrompt,
    pub share: NetworkShareHint,
    pub portal_hint: NetworkPortalHint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connection: Option<ConnectionDetails>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
pub struct AccessPoint {
    /// Human-readable display form of the SSID. This may be lossy for non-UTF-8 SSIDs.
    pub ssid: String,
    /// Exact SSID bytes used for identity/matching. Empty only for legacy cache records.
    #[serde(default)]
    pub ssid_bytes: Vec<u8>,
    pub active: bool,
    pub security: Security,
    pub strength: u8,
    pub frequency: u32,
    #[serde(default)]
    pub channel: u32,
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub max_bitrate_mbps: u32,
    #[serde(default)]
    pub bandwidth_mhz: u32,
    #[serde(default)]
    pub ssid_hex: String,
    #[serde(default)]
    pub wpa_flags_label: String,
    #[serde(default)]
    pub rsn_flags_label: String,
    pub bssid: String,
    pub last_seen: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_age_ms: Option<u64>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub device_path: String,
    #[serde(default)]
    pub device_iface: String,
    #[serde(default)]
    pub flags: u32,
    #[serde(default)]
    pub wpa_flags: u32,
    #[serde(default)]
    pub rsn_flags: u32,
}

impl AccessPoint {
    pub fn ssid_bytes(&self) -> Cow<'_, [u8]> {
        ssid_bytes_or_display(&self.ssid_bytes, &self.ssid)
    }
}

fn ssid_bytes_or_display<'a>(ssid_bytes: &'a [u8], display_ssid: &'a str) -> Cow<'a, [u8]> {
    if ssid_bytes.is_empty() {
        Cow::Borrowed(display_ssid.as_bytes())
    } else {
        Cow::Borrowed(ssid_bytes)
    }
}

crate::quiet::quiet! {
    EnterpriseAuth {}
    ProfileEnterpriseUpdate {}
    WifiProfileAdvancedUpdate {
        "autoconnect_priority", "bssid", "mtu", "mode", "band", "channel", "casting_enabled",
        "firewall_zone", "secondaries", "ipv4_dad_timeout", "ipv4_never_default", "ipv6_never_default",
        "ipv4_ignore_auto_routes", "ipv6_ignore_auto_routes", "ipv4_may_fail", "ipv6_may_fail", "ipv6_privacy",
    }
    WifiProfileSecret {}
    WifiProfileUpdate { "autoconnect", "metered", "hidden", "mac_address_policy", "send_hostname", "ipv4", "ipv6", "expected_version", "advanced" }
    WifiSharePayload {}
}
