//! The sound of the Bluetooth devices, as PipeWire has it.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// The same key as in [`crate::model::Device::key`].
    pub device_key: String,
    pub active_profile_key: Option<String>,
    pub profiles: Vec<Profile>,
    pub endpoints: Vec<Endpoint>,
    /// One of the endpoints under an older key, for older callers.
    pub sink: Option<Endpoint>,
    pub source: Option<Endpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub key: String,
    pub label: String,
    pub mode: String,
    pub codec: Option<String>,
    pub available: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub key: String,
    pub kind: EndpointKind,
    pub codec: Option<String>,
    pub ready: bool,
    /// `creating`, `suspended`, `idle`, `running` or `error`.
    pub state: String,
    pub is_default: bool,
}

/// Which way the sound goes. Nodes that PipeWire has only between the two are not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EndpointKind {
    Sink,
    Source,
}

impl EndpointKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sink => "sink",
            Self::Source => "source",
        }
    }
}

/// What came of making an endpoint the default, both seen in PipeWire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultRouteOutcome {
    /// PipeWire stored it as the wanted default.
    pub configured: bool,
    /// The session's policy also uses it.
    pub effective: bool,
}
