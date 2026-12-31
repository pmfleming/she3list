//! What the keys of a laptop change without a program: locks, keyboard light, privacy.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OsdHardwareState {
    pub available: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub keyboard_backlight_percent: Option<u8>,
    pub microphone_privacy: bool,
    pub camera_privacy: bool,
    pub error: Option<String>,
}
