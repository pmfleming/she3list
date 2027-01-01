//! Reads the layout of a form. An empty or wrong text is never read as zero, and what the
//! daemon said about a display before is not read at all.
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use super::layout::Setting;

const FIELDS: [&str; 15] = [
    "name",
    "mode",
    "x",
    "y",
    "scale",
    "transform",
    "enabled",
    "mirror_of",
    "modes",
    "internal",
    "width",
    "height",
    "relative",
    "advanced",
    "match_connector",
];

pub(super) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Setting>, D::Error> {
    let values = Vec::<Value>::deserialize(deserializer)?;
    settings(&values).map_err(serde::de::Error::custom)
}

fn settings(values: &[Value]) -> Result<Vec<Setting>, String> {
    if !(1..=16).contains(&values.len()) {
        return Err("Choose between one and sixteen outputs".into());
    }
    values.iter().map(setting).collect()
}

fn number(value: &Value) -> Result<f64, String> {
    let number = match value.as_str() {
        Some(text) if text.trim().is_empty() => {
            return Err("Display numeric field is empty".into());
        }
        Some(text) => text.trim().parse().ok(),
        None => value.as_f64(),
    };
    let number: f64 = number.ok_or("Invalid display number")?;
    if !number.is_finite() {
        return Err("Display number must be finite".into());
    }
    Ok(number)
}

fn integer(value: &Value, min: f64, max: f64) -> Result<i32, String> {
    let value = number(value)?;
    if value.fract() != 0.0 || !(min..=max).contains(&value) {
        return Err("Display integer is out of bounds".into());
    }
    Ok(value as i32)
}

fn typed<T: DeserializeOwned>(value: Option<&Value>) -> Result<Option<T>, String> {
    let value = value.map(|value| serde_json::from_value(value.clone()));
    value.transpose().map_err(|error| error.to_string())
}

fn setting(value: &Value) -> Result<Setting, String> {
    let object = value.as_object().ok_or("Invalid display draft")?;
    if !object.keys().all(|key| FIELDS.contains(&key.as_str())) {
        return Err("Unknown display draft field".into());
    }
    let text =
        |name: &str, missing: &str| Ok::<_, String>(value[name].as_str().ok_or(missing)?.into());
    Ok(Setting {
        advanced: typed(value.get("advanced"))?.unwrap_or_default(),
        identity: None,
        match_connector: match value.get("match_connector") {
            None => false,
            Some(value) => value.as_bool().ok_or("Invalid display matching choice")?,
        },
        relative: typed(value.get("relative").filter(|value| !value.is_null()))?,
        name: text("name", "Missing connector")?,
        mode: text("mode", "Missing mode")?,
        x: integer(&value["x"], -32768.0, 32768.0)?,
        y: integer(&value["y"], -32768.0, 32768.0)?,
        scale: number(&value["scale"])?,
        transform: integer(&value["transform"], 0.0, 7.0)? as u8,
        enabled: value["enabled"]
            .as_bool()
            .ok_or("Invalid display enabled value")?,
        mirror_of: match value.get("mirror_of") {
            None => String::new(),
            Some(value) => value.as_str().ok_or("Invalid mirror source")?.into(),
        },
    })
}
