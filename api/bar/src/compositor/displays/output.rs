//! A display, with what the daemon knows about it. A caller computes nothing itself: not from
//! the texts of the modes, and not from the numbers that a mirror has instead of a name.
use serde::{Deserialize, Serialize};

use super::layout::Advanced;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// The compositor gives another one when the display comes again.
    pub id: i64,
    /// The connector, such as `DP-1`.
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub width: u32,
    pub height: u32,
    pub disabled: bool,
    pub focused: bool,
    pub scale: f64,
    pub refresh_rate: f64,
    pub x: i32,
    pub y: i32,
    pub transform: u8,
    /// Whether the daemon can change it.
    pub supported: bool,
    /// The screen of a laptop.
    pub internal: bool,
    /// The [`Mode::id`] in use. Empty when it is not known.
    pub current_mode: String,
    pub modes: Vec<Mode>,
    /// The connector of the display whose picture this one shows. Empty for its own.
    pub mirror_of: String,
    /// Without what the compositor does not say.
    pub advanced_observed: Advanced,
    pub advanced_options: Options,
    pub hardware: Hardware,
}

/// `None` when the compositor does not say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hardware {
    pub hdr: Option<bool>,
    pub bt2020: Option<bool>,
    pub chroma: Option<bool>,
    pub vrr_capable: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    /// Such as `1920x1200@60.00Hz`. This is what goes into [`super::layout::Setting::mode`].
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    /// Such as `1920x1200`.
    pub size: String,
}

/// What can be chosen in [`Advanced`] for this display.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    pub vrr: Vec<bool>,
    pub bit_depth: Vec<u8>,
    pub color: Vec<String>,
    pub sdr_brightness: bool,
    pub sdr_saturation: bool,
}
