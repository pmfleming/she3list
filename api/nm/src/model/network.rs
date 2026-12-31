//! Devices, connections of every type, VPNs, the hotspot, transfer counters and how far
//! the connection reaches.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{
    ActivateStatus, ActiveState, ConnectionKind, ConnectivityState, DeactivateStatus, DeviceKind,
    DeviceState, DisconnectStatus, HotspotStartStatus, HotspotStopStatus, NetworkManagerState,
    RadioStatus, TypedReason, VpnConnectStatus, VpnState, WifiBand, WifiMode,
};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkInventory {
    pub networking_enabled: bool,
    pub primary_connection: Option<String>,
    pub activating_connection: Option<String>,
    pub devices: Vec<NetworkDeviceSummary>,
    pub connections: Vec<NetworkConnectionSummary>,
    pub active_connections: Vec<ActiveConnectionSummary>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkDeviceSummary {
    pub path: String,
    pub interface: String,
    pub ip_interface: Option<String>,
    pub device_type: u32,
    pub type_name: DeviceKind,
    pub state: u32,
    pub state_name: DeviceState,
    pub state_reason: TypedReason,
    pub managed: bool,
    pub autoconnect: bool,
    pub driver: Option<String>,
    pub firmware_version: Option<String>,
    pub hw_address: Option<String>,
    pub mtu: Option<u32>,
    /// Physical link presence for wired-capable devices.
    pub carrier: Option<bool>,
    /// Negotiated wired link speed in Mb/s, when the device reports one.
    pub speed_mbps: Option<u32>,
    pub active_connection: Option<String>,
    pub available_connections: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkConnectionSummary {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub type_name: ConnectionKind,
    pub autoconnect: bool,
    pub autoconnect_priority: i32,
    pub timestamp_ms: Option<u64>,
    pub interface_name: Option<String>,
    pub permissions: Vec<String>,
    pub available_devices: Vec<String>,
    pub active_connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ActiveConnectionSummary {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub state: u32,
    pub state_name: ActiveState,
    pub state_flags: u32,
    pub vpn: bool,
    pub default4: bool,
    pub default6: bool,
    pub profile_path: Option<String>,
    pub specific_object: Option<String>,
    pub devices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct VpnProfileSummary {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub type_name: ConnectionKind,
    /// NetworkManager VPN plugin service, e.g. `org.freedesktop.NetworkManager.openvpn`.
    pub service_type: Option<String>,
    /// Short plugin name derived from `service_type`, or `wireguard`.
    pub plugin: Option<String>,
    pub autoconnect: bool,
    pub timestamp_ms: Option<u64>,
    pub permissions: Vec<String>,
    /// True when activating this profile will need a SecretAgent prompt.
    pub requires_secrets: bool,
    /// Plugin secret names this profile references, for prompt labelling.
    pub secret_names: Vec<String>,
    pub active_connection: Option<String>,
    pub state: Option<u32>,
    pub state_name: Option<ActiveState>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct VpnActiveStatus {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub service_type: Option<String>,
    pub plugin: Option<String>,
    /// Login banner returned by the VPN plugin, when it sends one.
    pub banner: Option<String>,
    /// VPN-specific state; absent for WireGuard, which has no VPN plugin.
    pub vpn_state: Option<u32>,
    pub vpn_state_name: Option<VpnState>,
    pub reason: Option<TypedReason>,
    pub active_state: u32,
    pub active_state_name: ActiveState,
    pub profile_path: Option<String>,
    /// The connection this VPN runs over.
    pub specific_object: Option<String>,
    pub devices: Vec<String>,
    pub activated_at_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub default4: bool,
    pub default6: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct VpnStatus {
    pub active: Vec<VpnActiveStatus>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct VpnActivationResult {
    pub status: VpnConnectStatus,
    pub message: String,
    pub vpn: VpnActiveStatus,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct VpnDisconnectResult {
    pub status: DisconnectStatus,
    pub message: String,
    pub id: Option<String>,
    pub uuid: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotspotUnavailableReason {
    NoWifiDevice,
    ApModeUnsupported,
    WifiDisabled,
    DeviceBusy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotspotSecurity {
    /// WPA2-Personal; the widest-compatibility secure option.
    WpaPsk,
    /// WPA3-Personal.
    Sae,
}

#[derive(Debug, Clone, Serialize, PartialEq, Deserialize)]
pub struct HotspotCapabilities {
    pub supported: bool,
    pub unsupported_reason: Option<HotspotUnavailableReason>,
    pub message: String,
    pub devices: Vec<HotspotDevice>,
    pub recommended_device: Option<String>,
    pub supported_security: Vec<HotspotSecurity>,
    pub supported_bands: Vec<WifiBand>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Deserialize)]
pub struct HotspotDevice {
    pub path: String,
    pub interface: String,
    /// True when the driver advertises NM_WIFI_DEVICE_CAP_AP.
    pub ap_capable: bool,
    /// True while the device already carries an active connection.
    pub in_use: bool,
    pub state: u32,
    pub state_name: DeviceState,
    pub mode: WifiMode,
    pub bands: Vec<WifiBand>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Deserialize)]
pub struct HotspotStatus {
    pub active: bool,
    pub device_path: Option<String>,
    pub device_iface: Option<String>,
    pub ssid: Option<String>,
    pub ssid_hex: Option<String>,
    pub band: Option<WifiBand>,
    pub channel: Option<u32>,
    pub security: Option<HotspotSecurity>,
    pub hidden: bool,
    pub profile_path: Option<String>,
    pub active_connection: Option<String>,
    pub state: Option<u32>,
    pub state_name: Option<ActiveState>,
    /// Present only when the caller started this hotspot in the current daemon
    /// session; NetworkManager does not hand secrets back for a running profile.
    pub share: Option<HotspotShare>,
}

#[derive(Clone, Serialize, PartialEq, Deserialize)]
#[serde(remote = "Self")]
pub struct HotspotShare {
    pub ssid: String,
    pub auth_type: Cow<'static, str>,
    pub hidden: bool,
    pub qr_payload: String,
}

#[derive(Clone, Serialize, PartialEq, Deserialize)]
#[serde(remote = "Self")]
pub struct HotspotStartResult {
    pub status: HotspotStartStatus,
    pub message: String,
    /// True when the daemon generated the passphrase because none was supplied.
    pub generated_passphrase: bool,
    /// True when the daemon generated the SSID because none was supplied.
    pub generated_ssid: bool,
    pub passphrase: String,
    pub hotspot: HotspotStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Deserialize)]
pub struct HotspotStopResult {
    pub status: HotspotStopStatus,
    pub message: String,
    pub ssid: Option<String>,
    pub device_iface: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceStatisticsSample {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Derived from the previous sample; absent on the first sample and after a
    /// NetworkManager counter reset.
    pub rx_bytes_per_second: Option<f64>,
    pub tx_bytes_per_second: Option<f64>,
    /// Milliseconds between this sample and the previous one.
    pub interval_ms: u64,
    pub sampled_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkStateSummary {
    pub state: u32,
    pub state_name: NetworkManagerState,
    pub networking_enabled: bool,
    pub radios: RadioStatus,
    pub connectivity: ConnectivityStatus,
    pub connectivity_check_uri: Option<String>,
    pub connectivity_check_enabled: bool,
    pub primary_connection: Option<ActiveConnectionSummary>,
    pub primary_connection_type: Option<String>,
    pub activating_connection: Option<ActiveConnectionSummary>,
    pub default4: Option<String>,
    pub default6: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ProfileActivationResult {
    pub status: ActivateStatus,
    pub profile_path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub type_name: ConnectionKind,
    pub active_connection: Option<String>,
    pub device: Option<String>,
    pub state: u32,
    pub state_name: ActiveState,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct NetworkDeactivateResult {
    pub status: DeactivateStatus,
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConnectivityStatus {
    pub code: u32,
    pub state: ConnectivityState,
    pub captive_portal: bool,
    pub full: bool,
    /// NetworkManager's connectivity-check URI, so a portal flow opens the same
    /// URL NetworkManager probed instead of guessing one.
    pub check_uri: Option<String>,
    pub check_enabled: bool,
    pub check_available: bool,
    /// Identity of the connection the portal verdict applies to. Boxed so the
    /// portal context does not inflate every value that embeds connectivity.
    pub primary_connection: Option<Box<PrimaryConnectionIdentity>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PrimaryConnectionIdentity {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub type_name: Option<String>,
    pub device_iface: Option<String>,
}

crate::quiet::quiet! {
    HotspotShare {}
    HotspotStartResult {}
}
