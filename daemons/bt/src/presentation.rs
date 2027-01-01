//! What the daemon works out from the observations, for [`bt_api::model`] to say.
use bt_api::model::{Battery, FastPairNoiseControl, NoiseControl, Snapshot};

use crate::management::RuntimeState;

mod icons;
pub(crate) use icons::icon_id;

impl From<&Snapshot> for RuntimeState {
    fn from(snapshot: &Snapshot) -> Self {
        Self::observed(
            snapshot
                .adapters
                .iter()
                .map(|adapter| (adapter.key.clone(), adapter.powered))
                .collect(),
            snapshot
                .devices
                .iter()
                .filter(|device| device.state.connected)
                .map(|device| device.key.clone())
                .collect(),
        )
    }
}

/// The one battery that BlueZ knows of a device.
pub(crate) fn bluez_battery(percentage: u8) -> Battery {
    Battery {
        id: "aggregate".into(),
        label: "Battery".into(),
        component: "main".into(),
        percentage,
        charging: None,
        source: "bluez".into(),
        confidence: "standard".into(),
    }
}

pub(crate) fn fast_pair_noise_control(state: &FastPairNoiseControl) -> NoiseControl {
    NoiseControl {
        source: "google-fast-pair-message-stream".into(),
        available_modes: state.available_modes.clone(),
        settable_modes: state.settable_modes.clone(),
        active_mode: state.active_mode.clone(),
    }
}

// Remote display text is bounded in Unicode characters, after stripping controls
// and bidi formatting. Different protocols keep their existing length limits.
pub(crate) fn remote_text(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(limit)
        .collect()
}

pub(crate) fn presentation_type(icon: Option<&str>, battery: &[Battery]) -> &'static str {
    if battery.iter().any(is_earbud_component) {
        return "Earbuds";
    }
    let icon = icon.unwrap_or_default().to_ascii_lowercase();
    TYPE_RULES
        .iter()
        .find(|(terms, _)| terms.iter().any(|term| icon.contains(term)))
        .map_or("Bluetooth device", |(_, device_type)| device_type)
}

fn is_earbud_component(report: &Battery) -> bool {
    ["left", "right"]
        .iter()
        .any(|component| report.component.eq_ignore_ascii_case(component))
}

pub(crate) fn presentation_components(battery: &[Battery]) -> Vec<String> {
    ["left", "right", "case"]
        .into_iter()
        .filter(|component| {
            battery
                .iter()
                .any(|report| report.component.eq_ignore_ascii_case(component))
        })
        .map(str::to_owned)
        .collect()
}

pub(crate) fn presentation_component_order(component: &str) -> u8 {
    match component {
        "left" => 0,
        "right" => 1,
        "case" => 2,
        _ => 3,
    }
}

const TYPE_RULES: &[(&[&str], &str)] = &[
    (&["headset"], "Headset"),
    (&["headphone"], "Headphones"),
    (&["speaker"], "Speaker"),
    (&["audio"], "Audio device"),
    (&["keyboard"], "Keyboard"),
    (&["mouse"], "Mouse"),
    (&["game", "joystick"], "Game controller"),
    (&["tablet"], "Tablet"),
    (&["phone"], "Phone"),
    (&["computer", "laptop"], "Computer"),
    (&["printer"], "Printer"),
    (&["camera"], "Camera"),
    (&["watch", "wearable"], "Wearable"),
];
