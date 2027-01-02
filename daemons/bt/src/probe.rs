//! What the commands for people print: the state, as far as it helps to see that BlueZ and
//! PipeWire can be reached.
use std::{fmt::Write as _, sync::Arc};

use anyhow::Result;
use bt_api::model::Snapshot;

use crate::{
    Config,
    audio::{self, AudioDevice},
    backend::BluetoothBackend as _,
    bluez::BluezBackend,
};

/// Asks BlueZ, and says what it has.
///
/// # Errors
/// BlueZ cannot be asked.
pub async fn bluez(config: &Config) -> Result<String> {
    let bluez = Arc::new(BluezBackend::new(config).await?);
    bluez.start_monitoring().await?;
    Ok(devices(&bluez.snapshot().await?))
}

/// Asks PipeWire, and says what it has of Bluetooth.
///
/// # Errors
/// PipeWire cannot be asked.
pub fn sound() -> Result<String> {
    Ok(audio_devices(&audio::probe()?))
}

fn on(it: bool) -> &'static str {
    if it { "on" } else { "off" }
}

fn devices(snapshot: &Snapshot) -> String {
    let mut text = format!("Radio: {}\n", on(snapshot.radio.powered));
    for adapter in &snapshot.adapters {
        let power = on(adapter.powered);
        let searching = if adapter.discovering {
            ", searching"
        } else {
            ""
        };
        let _ = writeln!(text, "Adapter {}: {power}{searching}", adapter.alias);
        let of_this = |device: &&bt_api::model::Device| device.adapter_key == adapter.key;
        for device in snapshot.devices.iter().filter(of_this) {
            let state = match (device.state.connected, device.state.paired) {
                (true, _) => "connected",
                (false, true) => "paired",
                (false, false) => "seen",
            };
            let _ = write!(text, "  {}: {state}", device.identity.alias);
            for battery in &device.presentation.battery {
                let _ = write!(text, ", {} {} %", battery.label, battery.percentage);
            }
            text.push('\n');
        }
    }
    if snapshot.adapters.is_empty() {
        text.push_str("No adapter\n");
    }
    text
}

fn audio_devices(devices: &[AudioDevice]) -> String {
    let mut text = String::new();
    for device in devices {
        let _ = writeln!(text, "{}", device.name);
        for profile in &device.profiles {
            let active = device.active_profile == Some(profile.index);
            let mark = if active { "*" } else { " " };
            let missing = if profile.available {
                ""
            } else {
                " (not available)"
            };
            let _ = writeln!(text, "  {mark} {}{missing}", profile.description);
        }
        for endpoint in &device.endpoints {
            let default = if endpoint.is_default { ", default" } else { "" };
            let _ = writeln!(
                text,
                "    {:?}: {:?}{default}",
                endpoint.kind, endpoint.state
            );
        }
    }
    if devices.is_empty() {
        text.push_str("No Bluetooth device with sound\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use bt_api::examples;

    use super::*;

    #[test]
    fn a_probe_is_text_for_people_and_has_no_address() {
        let snapshot = examples::snapshot();
        let text = devices(&snapshot);
        assert!(text.starts_with("Radio: on\nAdapter "), "{text}");
        for device in &snapshot.devices {
            assert!(text.contains(&device.identity.alias), "{text}");
            assert!(!text.contains(&device.identity.address), "{text}");
        }
        assert!(devices(&Snapshot::default()).ends_with("No adapter\n"));
        let text = audio_devices(&[audio::tests::audio_device()]);
        assert_eq!(text, "Headset\n");
    }
}
