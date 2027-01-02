//! How the displays stand beside each other, tried before it is saved.
//!
//! These types are closed, because the layout is saved with them. They cannot get a field
//! without a new version.
use serde::{Deserialize, Serialize};

use super::profiles::Catalog;

/// One display in a layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    pub mode: String,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u8,
    pub enabled: bool,
    /// The connector of the display whose picture this one shows. Empty for its own.
    #[serde(default)]
    pub mirror_of: String,
    /// Which screen it is, whatever connector it is on. Only the daemon sets it.
    #[serde(default)]
    pub identity: Option<Identity>,
    #[serde(default)]
    pub relative: Option<Relative>,
    /// For screens that cannot be told apart: use the connector, and not the screen.
    #[serde(default)]
    pub match_connector: bool,
    #[serde(default)]
    pub advanced: Advanced,
}

/// A physical screen, as it describes itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub make: String,
    pub model: String,
    pub serial: String,
    pub description: String,
}

/// Beside another display, instead of at a position. The daemon computes `x` and `y`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relative {
    pub reference: String,
    pub side: Side,
    pub alignment: Alignment,
    pub gap: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    Start,
    Center,
    End,
}

/// Without a value, the daemon does not touch it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Advanced {
    pub vrr: Option<bool>,
    pub bit_depth: Option<u8>,
    pub color: Option<String>,
    pub sdr_brightness: Option<f64>,
    pub sdr_saturation: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub outputs: Vec<Setting>,
}

/// A layout that is shown now, and that goes away by itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub automatic: bool,
    pub id: String,
    /// In seconds since 1970. Without [`super::ConfirmLayout`] before it, the daemon goes back.
    pub expires_at: u64,
    pub proposed: Layout,
    pub previous: Layout,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    #[serde(default)]
    pub profiles: Catalog,
    /// The user chose which displays are on, so the docking policy does not, until it is
    /// changed.
    #[serde(default)]
    pub manual_enablement: bool,
    pub saved: Layout,
    pub trial: Option<Trial>,
}

/// A layout to try, of from 1 to 16 displays. What is in [`Setting::identity`] is not read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    /// [`super::DisplayPolicyState::baseline`].
    pub baseline: String,
    pub outputs: Vec<Setting>,
}

/// The [`Trial::id`] that is on the screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub id: String,
}
