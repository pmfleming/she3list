//! The volume, and what is muted.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::params::DeltaRequest;

// Published schemas have the names of these types and any `///` on them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioState {
    pub available: bool,
    pub sink_name: String,
    pub sink_description: String,
    pub volume_percent: u8,
    pub muted: bool,
    pub input_available: bool,
    pub source_name: String,
    pub source_description: String,
    pub input_muted: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MuteRequest {
    // Without a value, the other way round.
    #[serde(default)]
    pub muted: Option<bool>,
}
