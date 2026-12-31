//! A display as the compositor says it is, and what the daemon knows about it.
//!
//! The names of the fields in [`Observed`] are those of Hyprland, where it is read from.
use serde::{Deserialize, Serialize};

use super::layout::Advanced;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Observed {
    pub id: i64,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub serial: String,
    pub width: u32,
    pub height: u32,
    pub disabled: bool,
    #[serde(default)]
    pub focused: bool,
    pub scale: f64,
    #[serde(rename = "refreshRate")]
    pub refresh_rate: f64,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub transform: u8,
    #[serde(default, rename = "availableModes")]
    pub available_modes: Vec<String>,
    #[serde(default, rename = "mirrorOf", deserialize_with = "mirror_reference")]
    pub mirror_of: String,
    #[serde(default)]
    pub vrr: Option<bool>,
    #[serde(default, rename = "currentFormat")]
    pub current_format: Option<String>,
    #[serde(default, rename = "colorManagementPreset")]
    pub color_management_preset: Option<String>,
    #[serde(default, rename = "sdrBrightness")]
    pub sdr_brightness: Option<f64>,
    #[serde(default, rename = "sdrSaturation")]
    pub sdr_saturation: Option<f64>,
    #[serde(default, rename = "hardwareDetails")]
    pub hardware_details: Hardware,
}

/// Hyprland also says a number, or nothing at all.
fn mirror_reference<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Reference {
        Name(String),
        Id(i64),
        None(()),
    }
    let value = match Reference::deserialize(deserializer)? {
        Reference::Name(value) => value,
        Reference::Id(value) => value.to_string(),
        Reference::None(()) => String::new(),
    };
    Ok(if value == "none" || value == "-1" {
        String::new()
    } else {
        value
    })
}

/// `None` when the compositor does not say.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hardware {
    pub hdr: Option<bool>,
    pub bt2020: Option<bool>,
    pub chroma: Option<bool>,
    #[serde(rename = "vrrCapable")]
    pub vrr_capable: Option<bool>,
}

/// With these a caller needs to compute nothing itself: not from the texts of the modes,
/// and not from the numbers that a mirror has instead of a name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Output {
    #[serde(flatten)]
    pub observed: Observed,
    /// Whether the daemon can change it.
    pub supported: bool,
    /// The screen of a laptop.
    pub internal: bool,
    /// The [`Mode::id`] in use. Empty when it is not known.
    pub current_mode: String,
    pub modes: Vec<Mode>,
    /// The connector of the display whose picture this one shows. Empty for its own.
    pub mirror_of: String,
    pub advanced_observed: Advanced,
    pub advanced_options: Options,
}

impl std::ops::Deref for Output {
    type Target = Observed;
    fn deref(&self) -> &Observed {
        &self.observed
    }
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub vrr: Vec<bool>,
    pub bit_depth: Vec<u8>,
    pub color: Vec<String>,
    pub sdr_brightness: bool,
    pub sdr_saturation: bool,
}
