//! The state: the radio, the adapters, the devices and the policies.
//!
//! Three sets are closed and written as enums, [`RssiKind`], [`DisconnectReason`] and
//! [`crate::audio::EndpointKind`]: another value of these needs a new version. All other
//! names that the daemon chooses are strings, so that an older caller can read a newer
//! daemon.
//!
//! [`ManagementPolicy`], [`Battery`] and [`Service`] are also stored: the daemon keeps
//! them in its own files, so it must go on reading what an older version of itself wrote.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Which state this is. It comes with every state the daemon publishes, and with the
/// refusals that say there is none, so that an old answer cannot replace a newer one.
///
/// The snapshot that a change answers with has none: it was read for that answer and may
/// be older than what the stream already said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watermark {
    /// A name for this run of the daemon.
    pub epoch: String,
    /// Grows by one with each other state, up to 2^53 - 1. Readers may miss some.
    pub revision: u64,
    /// The epoch that this one follows, when its numbers ran out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_epoch: Option<String>,
}

/// A point-in-time bt-api view; cached presentation data is distinguished from live state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub radio: RadioState,
    pub management: ManagementPolicy,
    pub adapters: Vec<Adapter>,
    pub devices: Vec<Device>,
}

/// Adapter power combined with Linux soft/hard rfkill state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RadioState {
    pub available: bool,
    pub operational: bool,
    pub powered: bool,
    pub adapter_count: usize,
    pub rfkill_present: bool,
    pub soft_blocked: bool,
    pub hard_blocked: bool,
}

/// BlueZ adapter properties addressed by a stable opaque key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Adapter {
    pub key: String,
    pub name: String,
    pub alias: String,
    pub address: String,
    pub address_type: String,
    pub powered: bool,
    pub discovering: bool,
    pub discoverable: bool,
    pub pairable: bool,
    pub discoverable_timeout: u32,
    pub pairable_timeout: u32,
    pub modalias: Option<String>,
}

/// A device's identity, connection state, presentation, policy and permitted actions.
/// The component structures are flattened when serialized for bt-api v1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub key: String,
    pub adapter_key: String,
    #[serde(flatten)]
    pub identity: DeviceIdentity,
    #[serde(flatten)]
    pub state: DeviceState,
    #[serde(flatten)]
    pub services: DeviceServices,
    #[serde(flatten)]
    pub presentation: DevicePresentation,
    pub policy: DevicePolicy,
    pub capabilities: DeviceCapabilities,
}

/// Display and transport identity; clients should address operations using `Device::key`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceIdentity {
    pub name: String,
    pub alias: String,
    pub remote_name: Option<String>,
    pub device_type: String,
    pub address: String,
    pub address_type: String,
    pub icon: Option<String>,
    pub modalias: Option<String>,
}

/// Observed BlueZ connection and security properties; absent optional values are unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceState {
    pub paired: bool,
    pub bonded: Option<bool>,
    pub connected: bool,
    pub trusted: bool,
    pub blocked: bool,
    pub wake_allowed: Option<bool>,
    pub legacy_pairing: bool,
    /// Last reported disconnect in this BlueZ generation, not a current-state inference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_disconnect: Option<DeviceDisconnect>,
}

/// Stable BlueZ disconnect categories; unknown future reasons remain unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisconnectReason {
    Unknown,
    Timeout,
    Local,
    Remote,
    Authentication,
    Suspend,
}

/// Session-local diagnostic report, not an inference about current connectivity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDisconnect {
    pub reason: DisconnectReason,
    /// Bounded plain text from BlueZ; not a trusted identity or proof of multipoint switching.
    pub message: String,
    pub observed_at_ms: u64,
}

/// Advertised service UUIDs and labels, with an explicit service-resolution flag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceServices {
    pub services_resolved: bool,
    pub uuids: Vec<String>,
    pub services: Vec<Service>,
}

/// RSSI units: classic connected RSSI is relative to the golden receive range,
/// not absolute dBm and therefore cannot be converted to a strength percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RssiKind {
    #[serde(rename = "dbm")]
    Dbm,
    #[serde(rename = "bredr-relative")]
    BrEdrRelative,
}

/// UI metadata with freshness flags so remembered batteries and RSSI are not presented as live.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicePresentation {
    pub icon_id: String,
    pub battery: Vec<Battery>,
    pub battery_live: bool,
    pub battery_last_known: bool,
    pub components: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_pair: Option<FastPairFeatures>,
    /// Live noise control from whichever vendor channel reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noise_control: Option<NoiseControl>,
    pub rssi: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rssi_kind: Option<RssiKind>,
    pub signal_strength: Option<u8>,
    /// Coarse 1–3 bar quality for either RSSI unit; null without a reading.
    pub signal_level: Option<u8>,
    pub signal_live: bool,
    pub present: bool,
    pub last_seen_ms: Option<u64>,
}

/// An advertised UUID and its human-readable Bluetooth service label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub uuid: String,
    pub label: String,
}

/// A component battery reading, including provenance and optional charging information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battery {
    pub id: String,
    pub label: String,
    pub component: String,
    pub percentage: u8,
    /// None means the source (e.g. BlueZ Battery1) does not report charging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging: Option<bool>,
    pub source: String,
    pub confidence: String,
}

/// Observed Fast Pair capabilities and live control prerequisites.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FastPairFeatures {
    pub model_id: Option<String>,
    /// Untrusted advertisement hints, not proof of ownership or seeker support.
    pub advertised_capabilities: Option<FastPairAdvertisementCapabilities>,
    pub ble_address: Option<String>,
    /// Live Message Stream and operator policy permit controls; ANC needs no account key.
    pub controls_available: bool,
    /// Audio Switch commands additionally require an account key and session nonce.
    pub authenticated_controls: bool,
    pub account_key_available: bool,
    pub provisioning_available: bool,
    pub provisioning_reason: Option<String>,
    pub trusted_model_name: Option<String>,
    pub multipoint: Option<FastPairMultipoint>,
    pub noise_control: Option<FastPairNoiseControl>,
    pub last_switch: Option<FastPairSwitchEvent>,
    pub audio_switch_seeker_supported: bool,
}

/// GFPS 3.3.1 capability-map hints. Unknown bits are intentionally not exposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPairAdvertisementCapabilities {
    pub le_audio_sharing: bool,
    pub factory_new: bool,
}

/// The most recent provider-reported audio switch and its observation time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPairSwitchEvent {
    pub reason: String,
    pub target: String,
    pub target_name: Option<String>,
    pub observed_at_ms: u64,
}

/// Multipoint support, configurability and current state reported by Audio Switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPairMultipoint {
    pub version: u16,
    pub supported: bool,
    pub configurable: bool,
    pub enabled: bool,
    pub audio_switch_enabled: bool,
}

/// Provider-advertised ANC modes; supported and settable modes may differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPairNoiseControl {
    pub version: u8,
    pub available_modes: Vec<String>,
    pub settable_modes: Vec<String>,
    pub active_mode: Option<String>,
}

/// Vendor-neutral noise control; `source` names the channel that set-noise-control uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseControl {
    pub source: String,
    pub available_modes: Vec<String>,
    pub settable_modes: Vec<String>,
    pub active_mode: Option<String>,
}

/// Actions currently offered to clients, with reasons for unavailable operations.
/// These are UI hints: backends revalidate state before performing an action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub can_pair: bool,
    pub can_connect: bool,
    pub can_disconnect: bool,
    pub can_remove: bool,
    pub can_trust: bool,
    pub can_block: bool,
    pub can_wake: bool,
    pub can_rename: bool,
    pub can_send_file: bool,
    pub can_provision_fast_pair: bool,
    pub can_set_multipoint: bool,
    pub can_set_noise_control: bool,
    pub unsupported_reasons: BTreeMap<String, String>,
}

/// What the daemon does by itself with every device. Also a file, `management-policy.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagementPolicy {
    pub version: u8,
    /// What to do with the power when the daemon starts: one of
    /// [`LaunchState`](crate::params::LaunchState).
    pub launch_state: String,
    pub reconnect_on_resume: bool,
    pub trust_after_pair: bool,
    /// Empty when no adapter is preferred.
    pub preferred_adapter_key: String,
    pub show_blocked_devices: bool,
    pub show_recent_devices: bool,
}

impl ManagementPolicy {
    pub const VERSION: u8 = 1;
}

impl Default for ManagementPolicy {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            launch_state: "remember".into(),
            reconnect_on_resume: true,
            trust_after_pair: true,
            preferred_adapter_key: String::new(),
            show_blocked_devices: false,
            show_recent_devices: false,
        }
    }
}

/// What the daemon does by itself with one device: its own settings, and the global ones
/// where it has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicePolicy {
    pub reconnect_on_resume: bool,
    pub trust_after_pair: bool,
    pub power_on_connect: bool,
    pub wait_for_services: bool,
    pub fast_pair_controls_enabled: bool,
    /// One of [`AudioRoute`](crate::params::AudioRoute).
    pub audio_route_on_connect: String,
    pub preferred_audio_profile_key: Option<String>,
}
