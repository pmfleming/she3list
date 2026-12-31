//! The backlight of the screen.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::params::DeltaRequest;

// Published schemas have the names of these types and any `///` on them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BrightnessState {
    pub available: bool,
    pub device: String,
    pub brightness: u64,
    pub max_brightness: u64,
    pub percent: u8,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PercentRequest {
    pub percent: u8,
}
