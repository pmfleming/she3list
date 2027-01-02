//! What the methods take.
//!
//! A key must not be empty nor longer than [`MOST_KEY_BYTES`](crate::MOST_KEY_BYTES), here and
//! everywhere. A name has at most [`MOST_NAME_BYTES`](crate::MOST_NAME_BYTES) and no NUL. The
//! daemon refuses a parameter that breaks a rule before it does anything.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Secret;

use crate::model::{AudioRoute, LaunchState, NoiseMode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPowered {
    /// `None`: the whole radio, with the soft switch of the kernel.
    pub adapter_key: Option<String>,
    pub powered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartScan {
    /// `None`: every adapter that is on.
    pub adapter_key: Option<String>,
    /// From one second to one minute. What is outside counts as the nearer of the two.
    pub timeout_ms: u64,
}

/// A quarter of a minute, on every adapter that is on.
impl Default for StartScan {
    fn default() -> Self {
        Self {
            adapter_key: None,
            timeout_ms: 15_000,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopScan {
    /// `None`: all that were begun on this connection.
    pub request_id: Option<String>,
}

/// One setting of an adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdapterOperation {
    /// Not empty.
    SetAlias(String),
    SetDiscoverable(bool),
    SetPairable(bool),
    /// In seconds; 0 is for ever.
    SetDiscoverableTimeout(u32),
    /// In seconds; 0 is for ever.
    SetPairableTimeout(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterOperationParams {
    pub key: String,
    pub operation: AdapterOperation,
}

/// Several settings of one adapter at once. They are checked all together before the first
/// is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterUpdate {
    pub key: String,
    pub changes: AdapterChanges,
}

/// In the order in which they are written. What is `None` stays as it is, and one of them has
/// to be there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterChanges {
    /// Not empty.
    pub alias: Option<String>,
    /// In seconds; 0 is for ever.
    pub discoverable_timeout: Option<u32>,
    /// In seconds; 0 is for ever.
    pub pairable_timeout: Option<u32>,
}

/// What can be done with a device. What is `None`, the policy of the device decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceOperation {
    /// It waits for the services as the policy says.
    Pair {
        power_on: Option<bool>,
        /// Whether the device is trusted from then on is chosen here, and is no setting of the
        /// device. `None`: as the settings for every device say.
        trust_after_pair: Option<bool>,
        /// In hexadecimal: the two coordinates of the point. With it, the device also has to
        /// take an account key of Fast Pair.
        fast_pair_anti_spoofing_public_key: Option<String>,
    },
    Connect {
        power_on: Option<bool>,
        /// Trusts a paired device first. `false` takes nothing away.
        trust: bool,
        wait_for_services: Option<bool>,
    },
    Disconnect,
    /// Its account key goes from the keyring first. If it has one and the keyring is locked or
    /// away, it is refused and nothing is changed.
    Remove,
    SetTrusted(bool),
    SetBlocked(bool),
    SetWakeAllowed(bool),
    /// Not empty.
    SetAlias(String),
    ResetAlias,
    /// Gives the device an account key. It waits for the keyring, as long as the minute after
    /// the pairing lasts.
    ProvisionFastPair {
        /// In hexadecimal. `None`: the one of the daemon's catalogue.
        anti_spoofing_public_key: Option<String>,
    },
    SetMultipoint(bool),
    /// One of `settable_modes` of the device.
    SetNoiseControl(NoiseMode),
}

/// A [`DeviceOperation`] without what it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceOperationKind {
    Pair,
    Connect,
    Disconnect,
    Remove,
    SetTrusted,
    SetBlocked,
    SetWakeAllowed,
    SetAlias,
    ResetAlias,
    ProvisionFastPair,
    SetMultipoint,
    SetNoiseControl,
}

impl DeviceOperation {
    /// Pairing with nothing more said about it.
    pub const PAIR: Self = Self::Pair {
        power_on: None,
        trust_after_pair: None,
        fast_pair_anti_spoofing_public_key: None,
    };
    /// Connecting with nothing more said about it.
    pub const CONNECT: Self = Self::Connect {
        power_on: None,
        trust: false,
        wait_for_services: None,
    };

    #[must_use]
    pub const fn kind(&self) -> DeviceOperationKind {
        use DeviceOperationKind as Kind;
        match self {
            Self::Pair { .. } => Kind::Pair,
            Self::Connect { .. } => Kind::Connect,
            Self::Disconnect => Kind::Disconnect,
            Self::Remove => Kind::Remove,
            Self::SetTrusted(_) => Kind::SetTrusted,
            Self::SetBlocked(_) => Kind::SetBlocked,
            Self::SetWakeAllowed(_) => Kind::SetWakeAllowed,
            Self::SetAlias(_) => Kind::SetAlias,
            Self::ResetAlias => Kind::ResetAlias,
            Self::ProvisionFastPair { .. } => Kind::ProvisionFastPair,
            Self::SetMultipoint(_) => Kind::SetMultipoint,
            Self::SetNoiseControl(_) => Kind::SetNoiseControl,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceOperationParams {
    pub key: String,
    pub operation: DeviceOperation,
}

/// Settings for every device. What is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagementChange {
    pub launch_state: Option<LaunchState>,
    pub reconnect_on_resume: Option<bool>,
    pub trust_after_pair: Option<bool>,
    /// Empty for none.
    pub preferred_adapter_key: Option<String>,
    pub show_blocked_devices: Option<bool>,
    pub show_recent_devices: Option<bool>,
}

/// `Some(None)` takes the device's own setting back, so that the global one or the default
/// holds.
type Override<T> = Option<Option<T>>;

/// Settings for one device. What is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePolicyChange {
    pub reconnect_on_resume: Override<bool>,
    pub power_on_connect: Override<bool>,
    pub wait_for_services: Override<bool>,
    pub fast_pair_controls_enabled: Override<bool>,
    pub audio_route_on_connect: Override<AudioRoute>,
    /// Not empty.
    pub preferred_audio_profile_key: Override<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePolicyUpdate {
    pub key: String,
    pub changes: DevicePolicyChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendFile {
    pub device_key: String,
    /// The whole path of a file that the daemon can read.
    pub path: String,
}

/// An answer to a [`File`](crate::requests::File) that somebody wants to send here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAnswer {
    pub request_id: String,
    pub accept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetProfile {
    pub device_key: String,
    pub profile_key: String,
    /// Also when the device connects the next time.
    pub remember: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDefault {
    pub device_key: String,
    pub endpoint_key: String,
}

/// Something that was begun before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestParams {
    pub request_id: String,
}

/// An answer to a [`Prompt`](crate::requests::Prompt).
#[derive(Debug, Serialize, Deserialize)]
pub struct PairingAnswer {
    pub request_id: String,
    pub accept: bool,
    /// For the two kinds that ask for one: a PIN has 1 to 16 bytes and no control
    /// characters, a passkey 1 to 6 digits. If it is wrong, the prompt still waits.
    pub value: Option<Secret<String>>,
}
