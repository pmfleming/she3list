//! A display as the compositor says it is. The names of the fields are those of Hyprland, where
//! it is read from. Others get it as [`super::published`] makes it.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub(crate) struct Output {
    pub id: i64,
    pub name: String,
    #[serde(default)]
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
pub(crate) struct Hardware {
    pub hdr: Option<bool>,
    pub bt2020: Option<bool>,
    pub chroma: Option<bool>,
    #[serde(rename = "vrrCapable")]
    pub vrr_capable: Option<bool>,
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_mirror_is_read_however_the_compositor_says_it() {
        let read = |mirror_of: serde_json::Value| {
            let output = json!({"id": 1, "name": "DP-1", "width": 1, "height": 1,
                "disabled": false, "scale": 1, "refreshRate": 60, "mirrorOf": mirror_of,
                "somethingNew": {}});
            serde_json::from_value::<Output>(output).unwrap().mirror_of
        };
        assert_eq!(read(json!("eDP-1")), "eDP-1");
        assert_eq!(read(json!(2)), "2");
        for none in [json!("none"), json!("-1"), json!(-1), json!(null)] {
            assert_eq!(read(none), "");
        }
    }
}
