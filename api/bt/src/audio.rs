//! The sound of the Bluetooth devices, as PipeWire has it.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// What the daemon knows now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    /// As in [`Bluetooth`](crate::model::Bluetooth::revision).
    pub revision: u64,
    pub seen: SoundSeen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoundSeen {
    /// The daemon has only just started, and has not asked yet.
    Loading,
    There(Arc<Vec<Device>>),
    /// PipeWire is not there, or does not answer. The daemon goes on looking for it.
    Away,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// The same key as in [`crate::model::Device::key`].
    pub device_key: String,
    pub active_profile_key: Option<String>,
    pub profiles: Vec<Profile>,
    /// The default comes first, and then the one that the session prefers.
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub key: String,
    pub label: String,
    pub mode: ProfileMode,
    pub codec: Option<String>,
    pub available: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileMode {
    Off,
    HighFidelity,
    Headset,
    LeAudio,
    HearingAid,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub key: String,
    pub kind: EndpointKind,
    pub codec: Option<String>,
    pub state: EndpointState,
    pub is_default: bool,
}

/// Which way the sound goes. Nodes that PipeWire has only between the two are not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointKind {
    Sink,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointState {
    Creating,
    Suspended,
    Idle,
    Running,
    Error,
}

impl EndpointState {
    /// Whether sound can go there.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        !matches!(self, Self::Creating | Self::Error)
    }
}

/// A profile was set, whatever else is said here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSet {
    /// Whether the daemon will set it again, when that was asked. `Some(false)`: it could not
    /// be saved.
    pub remembered: Option<bool>,
    /// `None` when they could not be read again.
    pub devices: Option<Vec<Device>>,
}

/// PipeWire was told of a new default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultSet {
    pub route: DefaultRouteOutcome,
    /// `None` when they could not be read again.
    pub devices: Option<Vec<Device>>,
}

/// What came of making an endpoint the default, both seen in PipeWire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultRouteOutcome {
    /// PipeWire stored it as the wanted default.
    pub configured: bool,
    /// The session's policy also uses it.
    pub effective: bool,
}
