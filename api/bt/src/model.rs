//! The state: the radio, the adapters, the devices and the policies.
//!
//! [`ManagementPolicy`], [`Battery`] and [`Service`] are also stored: the daemon keeps them as
//! JSON in its own files, and must go on reading what it wrote. A change of a name there is a
//! change of its state.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// What the daemon knows now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bluetooth {
    /// Grows with each other state of this run of the daemon. Readers may miss some. The
    /// [`Snapshot`] that a change answers with has none: it was read for that answer, and may
    /// be older than what the stream already said.
    pub revision: u64,
    pub seen: Seen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Seen {
    /// The daemon has only just started, and has not asked yet.
    Loading,
    There(Arc<Snapshot>),
    /// BlueZ is not there, or does not answer. The daemon goes on looking for it.
    Away,
}

/// A point-in-time view; cached presentation data is distinguished from live state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub radio: RadioState,
    pub keyring: Keyring,
    /// So many devices were just paired and wait for the keyring: none is given a key before
    /// that is open. Each waits for no longer than the minute after its pairing. While the
    /// keyring is locked, [`OpenKeyring`](crate::bluetooth::OpenKeyring) lets its owner open it.
    pub keys_waiting: usize,
    pub management: ManagementPolicy,
    pub adapters: Vec<Adapter>,
    pub devices: Vec<Device>,
    /// Devices that were paired once and that BlueZ does not have any more. They are in no other
    /// list.
    pub left_over: Vec<LeftOver>,
}

/// What the daemon still has of a device that BlueZ does not have any more: it was removed while
/// the daemon did not run, or BlueZ has lost its list, or its adapter is not there, or it was just
/// removed, and the daemon is still making sure or waits for the keyring to let the key go.
/// The daemon keeps it until the device is paired again, or until somebody removes it with
/// [`Remove`](crate::params::DeviceOperation::Remove), which deletes the key too. Until then the
/// daemon deletes nothing of it by itself, unless BlueZ said that the device was removed.
///
/// A device has no name here: its name is with BlueZ, and the daemon does not write it down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOver {
    /// As [`Device::key`], for `Remove`. Nothing else can be done with it.
    pub key: String,
    /// As [`Adapter::key`]. If its adapter is not there, none in [`Snapshot::adapters`] has it.
    pub adapter_key: String,
    pub address: String,
    pub icon: Option<String>,
    pub device_type: String,
    /// The keyring has an account key of Fast Pair for it, or may have one.
    pub has_key: bool,
}

/// The Secret Service of the session, where the account keys of Fast Pair are. Without it
/// everything else works, and what needs such a key waits for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Keyring {
    /// No program of the session has one, or it does not answer.
    #[default]
    Away,
    /// It is there, and its owner has to open it. The daemon never asks for that by itself:
    /// [`OpenKeyring`](crate::bluetooth::OpenKeyring) does.
    Locked,
    Open,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub key: String,
    pub adapter_key: String,
    pub identity: DeviceIdentity,
    pub state: DeviceState,
    pub services: DeviceServices,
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
    pub last_disconnect: Option<DeviceDisconnect>,
}

/// Stable BlueZ disconnect categories; unknown future reasons remain unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    Dbm,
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
    pub model_id: Option<String>,
    pub fast_pair: Option<FastPairFeatures>,
    /// Live noise control from whichever vendor channel reports it.
    pub noise_control: Option<NoiseControl>,
    pub rssi: Option<i16>,
    pub rssi_kind: Option<RssiKind>,
    pub signal_strength: Option<u8>,
    /// Coarse 1–3 bar quality for either RSSI unit; `None` without a reading.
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
    #[serde(default)]
    pub charging: Option<bool>,
    pub source: String,
    pub confidence: String,
}

/// Observed Fast Pair capabilities and live control prerequisites.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FastPairFeatures {
    /// Public: it is the same for all earphones of one model.
    pub model_id: Option<String>,
    /// Untrusted advertisement hints, not proof of ownership or seeker support.
    pub advertised_capabilities: Option<FastPairAdvertisementCapabilities>,
    pub ble_address: Option<String>,
    /// Live Message Stream and operator policy permit controls; ANC needs no account key.
    pub controls_available: bool,
    /// Audio Switch commands additionally require an account key and session nonce.
    pub authenticated_controls: bool,
    pub provisioning: Provisioning,
    pub trusted_model_name: Option<String>,
    pub multipoint: Option<FastPairMultipoint>,
    pub noise_control: Option<FastPairNoiseControl>,
    pub last_switch: Option<FastPairSwitchEvent>,
    pub audio_switch_seeker_supported: bool,
}

/// Whether the device can be given an account key, and if not, what is in the way. The first
/// of these that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provisioning {
    /// It has one, and the keyring has it too.
    Done,
    /// The keyring has more than one for it, and none is used. Remove the device and pair it
    /// again: that deletes all of them.
    SeveralKeys,
    /// The keyring is open, and the key of this device in it is locked by itself.
    KeyLocked,
    /// The daemon does not know whether the device has one. It can be told once the keyring is
    /// there.
    KeyringAway,
    /// The same, once its owner has opened the keyring.
    KeyringLocked,
    /// `fast-pair-models.json` says nothing of this model.
    NoMetadata,
    /// Only within a minute after the device was paired. Pair it again.
    NotJustPaired,
    Possible,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoiseMode {
    Transparent,
    Adaptive,
    Off,
    NoiseCancelling,
}

/// Provider-advertised ANC modes; supported and settable modes may differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPairNoiseControl {
    pub version: u8,
    pub available_modes: Vec<NoiseMode>,
    pub settable_modes: Vec<NoiseMode>,
    pub active_mode: Option<NoiseMode>,
}

/// Vendor-neutral noise control; `source` names the channel that
/// [`SetNoiseControl`](crate::params::DeviceOperation::SetNoiseControl) uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseControl {
    pub source: String,
    pub available_modes: Vec<NoiseMode>,
    pub settable_modes: Vec<NoiseMode>,
    pub active_mode: Option<NoiseMode>,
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
    pub unsupported: Vec<Unsupported>,
}

/// Something that cannot be done with a device now, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unsupported {
    /// It is paired already.
    Pair,
    /// It is connected already.
    Connect,
    /// It is not connected.
    Disconnect,
    /// BlueZ has no such switch for this device.
    Wake,
    /// It has to be paired first.
    SendFile,
    /// See [`FastPairFeatures::provisioning`].
    ProvisionFastPair,
    /// It has none that can be set, or there is no account key for it.
    SetMultipoint,
    /// It has none, or its controls are switched off.
    SetNoiseControl,
}

/// What to do with the power when the daemon starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchState {
    /// As it was when the daemon last saw it.
    #[default]
    Remember,
    Enable,
    Disable,
}

/// What to do with the sound when a device connects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioRoute {
    #[default]
    Keep,
    Switch,
}

/// What the daemon does by itself with every device. Also a file, `management-policy.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagementPolicy {
    pub version: u8,
    pub launch_state: LaunchState,
    pub reconnect_on_resume: bool,
    /// For a pairing that does not say it itself. Later it changes nothing.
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
            launch_state: LaunchState::Remember,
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
    pub power_on_connect: bool,
    pub wait_for_services: bool,
    pub fast_pair_controls_enabled: bool,
    pub audio_route_on_connect: AudioRoute,
    pub preferred_audio_profile_key: Option<String>,
}
