//! What a caller sends with each method.
//!
//! The daemon refuses wrong parameters in its own words and in an order of its own, and
//! callers show these texts. So the types here are read by hand and not by what `serde`
//! derives:
//!
//! * A list, a text or `null` in place of the parameters has no fields: the answer is that
//!   the first field is missing.
//! * A field that a method does not know is passed over, except where the type says
//!   otherwise.
//! * Some parameters are looked at only when the daemon gets to them: see [`Param`].
use std::fmt::{self, Display};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

/// Why a parameter was refused, in the words that the caller gets.
pub type Refused = String;

/// A parameter that the daemon looks at when it gets to it, and not before.
///
/// Reading it never fails. If it is wrong, the daemon still first looks for the device,
/// and what comes back may be that the device has gone, or a `failed` event of an operation
/// that began. A caller makes one with `into()` and cannot make a wrong one.
#[derive(Debug, Clone, PartialEq)]
pub struct Param<T>(Result<T, Refused>);

impl<T> Param<T> {
    /// # Errors
    /// Why the parameter that came is refused.
    pub fn get(&self) -> Result<&T, &str> {
        self.0.as_ref().map_err(String::as_str)
    }
}

impl<T> From<T> for Param<T> {
    fn from(value: T) -> Self {
        Self(Ok(value))
    }
}

impl<T: Default> Default for Param<T> {
    fn default() -> Self {
        Self(Ok(T::default()))
    }
}

impl<T: Serialize> Serialize for Param<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Ok(value) => value.serialize(serializer),
            Err(refused) => Err(serde::ser::Error::custom(refused)),
        }
    }
}

/// The message as it is. `serde_json` looks for a place at the end of a message and writes
/// it again in its own way; with one that says nothing it leaves the text before it alone,
/// even when that text ends with the name a caller chose.
fn refuse<E: de::Error>(refused: impl Display) -> E {
    E::custom(format_args!("{refused} at line 0 column 0"))
}

macro_rules! read_with {
    ($($type:ty: $read:expr;)+) => {
        $(impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                $read(&Value::deserialize(deserializer)?).map_err(refuse)
            }
        })+
    };
}

fn wrong(expected: &str, name: &str) -> Refused {
    format!("missing or invalid {expected} parameter '{name}'")
}

fn wrong_optional(expected: &str, name: &str) -> Refused {
    format!("invalid optional {expected} parameter '{name}'")
}

/// A text that is not empty.
fn text(params: &Value, name: &str) -> Result<String, Refused> {
    match params.get(name).and_then(Value::as_str) {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(wrong("string", name)),
    }
}

fn flag(params: &Value, name: &str) -> Result<bool, Refused> {
    let value = params.get(name).and_then(Value::as_bool);
    value.ok_or_else(|| wrong("boolean", name))
}

fn number(params: &Value, name: &str) -> Result<u32, Refused> {
    let value = params.get(name).and_then(Value::as_u64);
    let value = value.and_then(|value| u32::try_from(value).ok());
    value.ok_or_else(|| wrong("unsigned integer", name))
}

/// `null` is the same as nothing.
fn optional_text(params: &Value, name: &str) -> Result<Option<String>, Refused> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.is_empty() => Ok(Some(value.clone())),
        _ => Err(wrong_optional("string", name)),
    }
}

/// `null` is the same as nothing.
fn optional_flag(params: &Value, name: &str) -> Result<Option<bool>, Refused> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        _ => Err(wrong_optional("boolean", name)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetPowered {
    /// `None`: the whole radio, with the soft switch of the kernel.
    pub adapter_key: Option<String>,
    pub powered: bool,
}

impl SetPowered {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            adapter_key: optional_text(params, "adapter_key")?,
            powered: flag(params, "powered")?,
        })
    }
}

/// Starts a search, or stops searches of this caller. On the wire `enabled` tells which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanParams {
    Start {
        /// `None`: every adapter that is on.
        adapter_key: Option<String>,
        /// The daemon takes at least one second and at most one minute.
        timeout_ms: u64,
    },
    Stop {
        /// `None`: all of this caller.
        request_id: Option<String>,
    },
}

impl ScanParams {
    pub const DEFAULT_TIMEOUT_MS: u64 = 15_000;

    fn read(params: &Value) -> Result<Self, Refused> {
        let enabled = match params.get("enabled") {
            None => true,
            Some(Value::Bool(enabled)) => *enabled,
            Some(_) => return Err(wrong_optional("boolean", "enabled")),
        };
        if !enabled {
            let request_id = optional_text(params, "request_id")?;
            return Ok(Self::Stop { request_id });
        }
        Ok(Self::Start {
            adapter_key: optional_text(params, "adapter_key")?,
            timeout_ms: match params.get("timeout_ms") {
                None => Self::DEFAULT_TIMEOUT_MS,
                Some(value) => value
                    .as_u64()
                    .ok_or_else(|| wrong_optional("unsigned integer", "timeout_ms"))?,
            },
        })
    }
}

impl Serialize for ScanParams {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(untagged)]
        enum Written<'a> {
            Start {
                adapter_key: &'a Option<String>,
                enabled: bool,
                timeout_ms: u64,
            },
            Stop {
                enabled: bool,
                request_id: &'a Option<String>,
            },
        }
        let written = match self {
            Self::Start {
                adapter_key,
                timeout_ms,
            } => Written::Start {
                adapter_key,
                enabled: true,
                timeout_ms: *timeout_ms,
            },
            Self::Stop { request_id } => Written::Stop {
                enabled: false,
                request_id,
            },
        };
        written.serialize(serializer)
    }
}

/// Declares the operations of an adapter or a device: their names, and the parameters that
/// each looks at when it gets to them.
macro_rules! operations {
    (
        $(#[$about:meta])* $name:ident, $target:literal;
        $($(#[$note:meta])* $variant:ident = $wire:literal {
            $($(#[$hint:meta])* $field:ident: $type:ty = $read:ident,)*
        })+
    ) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Serialize)]
        #[serde(tag = "operation")]
        pub enum $name {
            $($(#[$note])* #[serde(rename = $wire)] $variant {
                $($(#[$hint])* $field: Param<$type>,)*
            },)+
        }

        impl $name {
            /// What `operation` can be.
            pub const NAMES: &'static [&'static str] = &[$($wire),+];

            pub const fn name(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => $wire),+
                }
            }

            fn read(params: &Value) -> Result<Self, Refused> {
                let name = text(params, "operation")?;
                match name.as_str() {
                    $($wire => Ok(Self::$variant {
                        $($field: Param($read(params, stringify!($field))),)*
                    }),)+
                    _ => Err(format!(
                        "unsupported Bluetooth {} operation: {name}", $target
                    )),
                }
            }
        }

        impl Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.name())
            }
        }
    };
}

operations! {
    /// One setting of an adapter.
    AdapterOperation, "adapter";
    SetAlias = "set-alias" { alias: String = text, }
    SetDiscoverable = "set-discoverable" { discoverable: bool = flag, }
    SetPairable = "set-pairable" { pairable: bool = flag, }
    SetDiscoverableTimeout = "set-discoverable-timeout" {
        /// In seconds; 0 is for ever.
        timeout: u32 = number,
    }
    SetPairableTimeout = "set-pairable-timeout" {
        /// In seconds; 0 is for ever.
        timeout: u32 = number,
    }
}

operations! {
    /// What can be done with a device. What a caller leaves out, the policy of the device
    /// decides. A wrong parameter ends the operation with a `failed` event.
    DeviceOperation, "device";
    /// It waits for the services as the policy says; `wait_for_services`, which the
    /// published contract has here, does nothing.
    Pair = "pair" {
        power_on: Option<bool> = optional_flag,
        trust_after_pair: Option<bool> = optional_flag,
        fast_pair_anti_spoofing_public_key: Option<String> = optional_text,
    }
    Connect = "connect" {
        power_on: Option<bool> = optional_flag,
        /// Left out, it is not trusted.
        trust: Option<bool> = optional_flag,
        wait_for_services: Option<bool> = optional_flag,
    }
    Disconnect = "disconnect" {}
    Remove = "remove" {}
    SetTrusted = "set-trusted" { trusted: bool = flag, }
    SetBlocked = "set-blocked" { blocked: bool = flag, }
    SetWakeAllowed = "set-wake-allowed" { wake_allowed: bool = flag, }
    SetAlias = "set-alias" { alias: String = text, }
    ResetAlias = "reset-alias" {}
    ProvisionFastPair = "provision-fast-pair" {
        /// Left out, the daemon takes the one of its catalogue.
        anti_spoofing_public_key: Option<String> = optional_text,
    }
    SetMultipoint = "set-multipoint" { enabled: bool = flag, }
    SetNoiseControl = "set-noise-control" {
        /// One of `settable_modes` of the device.
        mode: String = text,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AdapterOperationParams {
    pub key: String,
    #[serde(flatten)]
    pub operation: AdapterOperation,
}

impl AdapterOperationParams {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            key: text(params, "key")?,
            operation: AdapterOperation::read(params)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceOperationParams {
    pub key: String,
    #[serde(flatten)]
    pub operation: DeviceOperation,
}

impl DeviceOperationParams {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            key: text(params, "key")?,
            operation: DeviceOperation::read(params)?,
        })
    }
}

/// Several settings of one adapter at once. They are checked all together before the first
/// is written; a field that the daemon does not know refuses them all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdapterUpdate {
    pub key: String,
    pub changes: AdapterChanges,
}

/// In the order in which they are written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AdapterChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discoverable_timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pairable_timeout: Option<u32>,
}

impl AdapterUpdate {
    fn read(params: &Value) -> Result<Self, Refused> {
        let key = text(params, "key")?;
        let object = params.as_object().ok_or("expected adapter update object")?;
        if object.keys().any(|key| key != "key" && key != "changes") {
            return Err("unknown adapter update parameter".into());
        }
        let changes = object.get("changes").ok_or("missing adapter changes")?;
        let fields = changes
            .as_object()
            .ok_or("expected adapter changes object")?;
        if fields.is_empty() {
            return Err("adapter changes must not be empty".into());
        }
        let known = ["alias", "discoverable_timeout", "pairable_timeout"];
        if fields.keys().any(|field| !known.contains(&field.as_str())) {
            return Err("unknown adapter setting".into());
        }
        let timeout = |name| {
            let sent = fields.contains_key(name);
            sent.then(|| number(changes, name)).transpose()
        };
        Ok(Self {
            key,
            changes: AdapterChanges {
                alias: fields
                    .contains_key("alias")
                    .then(|| text(changes, "alias"))
                    .transpose()?,
                discoverable_timeout: timeout("discoverable_timeout")?,
                pairable_timeout: timeout("pairable_timeout")?,
            },
        })
    }
}

/// What to do with the power when the daemon starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchState {
    /// As it was when the daemon last saw it.
    Remember,
    Enable,
    Disable,
}

impl LaunchState {
    pub const ALL: &[Self] = &[Self::Remember, Self::Enable, Self::Disable];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Remember => "remember",
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == name)
    }
}

/// What to do with the sound when a device connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioRoute {
    Keep,
    Switch,
}

impl AudioRoute {
    pub const ALL: &[Self] = &[Self::Keep, Self::Switch];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Switch => "switch",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == name)
    }
}

/// The fields of an object with sorted names, whatever `serde_json` keeps: of two wrong
/// ones, the daemon has always named the first of these.
fn sorted(object: &serde_json::Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut fields = object.iter().collect::<Vec<_>>();
    fields.sort_unstable_by_key(|(name, _)| *name);
    fields
}

/// Settings for every device. What is left out stays as it is; a field that the daemon does
/// not know refuses them all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ManagementChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_state: Option<LaunchState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_on_resume: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_after_pair: Option<bool>,
    /// Empty for none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_adapter_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_blocked_devices: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_recent_devices: Option<bool>,
}

impl ManagementChange {
    fn read(params: &Value) -> Result<Self, Refused> {
        let object = params
            .as_object()
            .ok_or("management update must be an object")?;
        let mut change = Self::default();
        for (name, value) in sorted(object) {
            let target = match name.as_str() {
                "launch_state" => {
                    let value = value.as_str().ok_or("launch_state must be a string")?;
                    let state = LaunchState::parse(value)
                        .ok_or("launch_state must be remember, enable, or disable")?;
                    change.launch_state = Some(state);
                    continue;
                }
                "preferred_adapter_key" => {
                    let value = value
                        .as_str()
                        .ok_or("preferred_adapter_key must be a string")?;
                    change.preferred_adapter_key = Some(value.to_owned());
                    continue;
                }
                "reconnect_on_resume" => &mut change.reconnect_on_resume,
                "trust_after_pair" => &mut change.trust_after_pair,
                "show_blocked_devices" => &mut change.show_blocked_devices,
                "show_recent_devices" => &mut change.show_recent_devices,
                _ => return Err(format!("unsupported management setting '{name}'")),
            };
            let value = value
                .as_bool()
                .ok_or_else(|| format!("{name} must be a boolean"))?;
            *target = Some(value);
        }
        Ok(change)
    }
}

/// The daemon looks at the settings only once BlueZ is there.
impl<'de> Deserialize<'de> for Param<ManagementChange> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let params = Value::deserialize(deserializer)?;
        Ok(Self(ManagementChange::read(&params)))
    }
}

/// `Some(None)`, on the wire `null`, takes the device's own setting back, so that the
/// global one or the default holds.
type Override<T> = Option<Option<T>>;

/// Settings for one device. What is left out stays as it is; a field that the daemon does
/// not know refuses them all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DevicePolicyChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_on_resume: Override<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_after_pair: Override<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power_on_connect: Override<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_for_services: Override<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_pair_controls_enabled: Override<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_route_on_connect: Override<AudioRoute>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_audio_profile_key: Override<String>,
}

impl DevicePolicyChange {
    /// `object` still has the key of the device, which is no setting.
    fn read(object: &serde_json::Map<String, Value>) -> Result<Self, Refused> {
        fn setting<T>(
            (name, value): (&str, &Value),
            read: impl FnOnce(&Value) -> Option<T>,
            expected: &str,
        ) -> Result<Override<T>, Refused> {
            match value {
                Value::Null => Ok(Some(None)),
                value => match read(value) {
                    Some(value) => Ok(Some(Some(value))),
                    None => Err(format!("{name} must be {expected}")),
                },
            }
        }
        let mut change = Self::default();
        for (name, value) in sorted(object) {
            let field = (name.as_str(), value);
            let target = match name.as_str() {
                "key" => continue,
                "audio_route_on_connect" => {
                    let read = |value: &Value| AudioRoute::parse(value.as_str()?);
                    change.audio_route_on_connect = setting(field, read, "keep, switch, or null")?;
                    continue;
                }
                "preferred_audio_profile_key" => {
                    let read = |value: &Value| {
                        let value = value.as_str()?;
                        (!value.is_empty()).then(|| value.to_owned())
                    };
                    change.preferred_audio_profile_key =
                        setting(field, read, "a non-empty string or null")?;
                    continue;
                }
                "reconnect_on_resume" => &mut change.reconnect_on_resume,
                "trust_after_pair" => &mut change.trust_after_pair,
                "power_on_connect" => &mut change.power_on_connect,
                "wait_for_services" => &mut change.wait_for_services,
                "fast_pair_controls_enabled" => &mut change.fast_pair_controls_enabled,
                _ => {
                    return Err(format!(
                        "unsupported per-device management setting '{name}'"
                    ));
                }
            };
            *target = setting(field, Value::as_bool, "a boolean or null")?;
        }
        Ok(change)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DevicePolicyUpdate {
    pub key: String,
    /// The daemon looks at the settings only once it found the device.
    #[serde(flatten)]
    pub changes: Param<DevicePolicyChange>,
}

impl DevicePolicyUpdate {
    fn read(params: &Value) -> Result<Self, Refused> {
        let key = text(params, "key")?;
        // Only an object has a key.
        let changes = params.as_object().map(DevicePolicyChange::read);
        Ok(Self {
            key,
            changes: Param(changes.unwrap_or_else(|| Ok(DevicePolicyChange::default()))),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ObexSend {
    pub device_key: String,
    /// Of a file that the daemon can read.
    pub path: String,
}

impl ObexSend {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            device_key: text(params, "device_key")?,
            path: text(params, "path")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ObexAnswer {
    pub request_id: String,
    pub accept: bool,
}

impl ObexAnswer {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            request_id: text(params, "request_id")?,
            accept: flag(params, "accept")?,
        })
    }
}

const REMEMBER: &str = "remember must be a boolean on setProfile";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetProfile {
    pub device_key: String,
    pub profile_key: String,
    /// Also when the device connects the next time.
    pub remember: bool,
}

impl SetProfile {
    fn read(params: &Value) -> Result<Self, Refused> {
        let remember = match params.get("remember") {
            None => false,
            Some(value) => value.as_bool().ok_or(REMEMBER)?,
        };
        Ok(Self {
            device_key: text(params, "device_key")?,
            profile_key: text(params, "profile_key")?,
            remember,
        })
    }
}

/// `remember`, which [`SetProfile`] has, is refused here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetDefault {
    pub device_key: String,
    pub endpoint_key: String,
}

impl SetDefault {
    fn read(params: &Value) -> Result<Self, Refused> {
        if params.get("remember").is_some() {
            return Err(REMEMBER.into());
        }
        Ok(Self {
            device_key: text(params, "device_key")?,
            endpoint_key: text(params, "endpoint_key")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OperationStatusParams {
    pub request_id: String,
}

impl OperationStatusParams {
    fn read(params: &Value) -> Result<Self, Refused> {
        let request_id = text(params, "request_id")?;
        Ok(Self { request_id })
    }
}

/// An answer to a [`PairingEvent`](crate::requests::PairingEvent).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PairingAnswer {
    pub request_id: String,
    pub accept: bool,
    /// The PIN or the passkey, for the two kinds that ask for one. Anything on the wire
    /// that is not a text is the same as nothing.
    pub value: Option<String>,
}

impl PairingAnswer {
    fn read(params: &Value) -> Result<Self, Refused> {
        Ok(Self {
            request_id: text(params, "request_id")?,
            accept: flag(params, "accept")?,
            value: params
                .get("value")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
}

/// A PIN must not get into a log by way of `{:?}`.
impl fmt::Debug for PairingAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PairingAnswer")
            .field("request_id", &self.request_id)
            .field("accept", &self.accept)
            .field("value", &self.value.as_ref().map(|_| "…"))
            .finish()
    }
}

read_with! {
    SetPowered: SetPowered::read;
    ScanParams: ScanParams::read;
    AdapterOperationParams: AdapterOperationParams::read;
    DeviceOperationParams: DeviceOperationParams::read;
    AdapterUpdate: AdapterUpdate::read;
    DevicePolicyUpdate: DevicePolicyUpdate::read;
    ObexSend: ObexSend::read;
    ObexAnswer: ObexAnswer::read;
    SetProfile: SetProfile::read;
    SetDefault: SetDefault::read;
    OperationStatusParams: OperationStatusParams::read;
    PairingAnswer: PairingAnswer::read;
}
