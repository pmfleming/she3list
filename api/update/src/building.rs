//! When the computer builds an update that nobody has pressed for.
use serde::{Deserialize, Serialize};

/// What the person has chosen. Root keeps it. Both are off until somebody turns them on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildSettings {
    /// Build what a check has found, so that an update finds it built. It is not installed.
    pub in_background: bool,
    /// Also on battery. Without it a build in the background waits for mains power, and
    /// begins when that comes.
    pub on_battery: bool,
}

/// What the computer runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Power {
    /// Also where there is no battery.
    Mains,
    Battery,
    Unknown,
}
