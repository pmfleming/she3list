//! Offline control examples use live DTOs, reply constructors and request validation.
//! Hardware commands are never run by this generator.
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{answer, session_controls};
use crate::model::{
    AudioState, BrightnessState, PowerProfile, PowerProfileAction, PowerProfileState,
};
use bar_api::{
    power::profile::{self, EnabledRequest, ProfileActionRequest, ProfileRequest},
    status::{
        self,
        audio::{DeltaRequest, MuteRequest},
        brightness::PercentRequest,
    },
};

#[derive(Serialize)]
struct Case {
    params: Value,
    success: Value,
    limited: Value,
    failed: Value,
    invalid_params: Option<Value>,
    rejected: Option<Value>,
}

fn refused(method: &str, params: Value) -> (Option<Value>, Option<Value>) {
    let error = status::Request::decode(method, params.clone()).expect_err("invalid example");
    (Some(params), Some(super::refuse(method, error)))
}

fn refused_profile(method: &str, params: Value) -> (Option<Value>, Option<Value>) {
    let error = profile::Request::decode(method, params.clone()).expect_err("invalid example");
    (Some(params), Some(super::refuse(method, error)))
}

fn case(
    params: impl Serialize,
    success: Value,
    limited: Value,
    failed: Value,
    (invalid_params, rejected): (Option<Value>, Option<Value>),
) -> Value {
    serde_json::to_value(Case {
        params: serde_json::to_value(params).unwrap(),
        success,
        limited,
        failed,
        invalid_params,
        rejected,
    })
    .expect("serializable control fixture")
}

fn audio(state: AudioState) -> Value {
    answer(Ok(status::Reply::Audio { audio: state }))
}

fn brightness(result: anyhow::Result<BrightnessState>) -> Value {
    let reply = |brightness| status::Reply::Brightness { brightness };
    answer(session_controls::brightness(result).map(reply))
}

fn power_profile(result: anyhow::Result<PowerProfileState>) -> Value {
    answer(session_controls::power_profile(result).map(profile::SetProfile::reply))
}

pub(super) fn fixture() -> Value {
    let mut fixture = Map::new();
    for method in ["theme.configure", "theme.resolve"] {
        let params = json!({"seed":"#6750a4", "dark":method == "theme.resolve"});
        let request = serde_json::from_value(params.clone()).unwrap();
        let theme = crate::theme::resolve(&request).unwrap();
        let reply = answer(Ok(status::Reply::Theme { theme }));
        fixture.insert(
            method.into(),
            case(
                params,
                reply.clone(),
                reply,
                super::error("validation-error", "seed must be an opaque #rrggbb color"),
                refused(method, json!({"seed":"#6750a4", "dark":"false"})),
            ),
        );
    }
    for method in ["audio.adjust", "audio.setMuted", "audio.setInputMuted"] {
        let mut state = AudioState {
            available: true,
            volume_percent: 65,
            sink_name: "alsa_output.test".into(),
            sink_description: "Speakers".into(),
            input_available: true,
            source_name: "alsa_input.test".into(),
            source_description: "Microphone".into(),
            ..Default::default()
        };
        state.muted = method == "audio.setMuted";
        state.input_muted = method == "audio.setInputMuted";
        let mut limited = state.clone();
        limited.volume_percent = 100; // An adjustment can reach the upper bound.
        let (params, rejected) = if method == "audio.adjust" {
            (
                serde_json::to_value(DeltaRequest { delta_percent: 15 }).unwrap(),
                refused(method, json!({"delta_percent": "loud"})),
            )
        } else {
            (
                serde_json::to_value(MuteRequest { muted: None }).unwrap(),
                refused(method, json!({"muted": "true"})),
            )
        };
        fixture.insert(
            method.into(),
            case(
                params,
                audio(state),
                audio(limited),
                super::error(
                    "audio-operation-failed",
                    "PipeWire disconnected before readback",
                ),
                rejected,
            ),
        );
    }
    for method in ["brightness.adjust", "brightness.set"] {
        let state = BrightnessState {
            available: true,
            device: "amdgpu_bl1".into(),
            brightness: 650,
            max_brightness: 1000,
            percent: 65,
            error: None,
        };
        let mut limited = state.clone();
        // Coarse hardware granularity can read back a different percentage.
        limited.brightness = 2;
        limited.max_brightness = 3;
        limited.percent = 67;
        let (params, rejected) = if method == "brightness.adjust" {
            (
                serde_json::to_value(DeltaRequest { delta_percent: 15 }).unwrap(),
                refused(method, json!({"delta_percent": "bright"})),
            )
        } else {
            (
                serde_json::to_value(PercentRequest { percent: 65 }).unwrap(),
                refused(method, json!({"percent": "bright"})),
            )
        };
        fixture.insert(
            method.into(),
            case(
                params,
                brightness(Ok(state)),
                brightness(Ok(limited)),
                brightness(Err(
                    anyhow::anyhow!("device disappeared").context("backlight readback failed")
                )),
                rejected,
            ),
        );
    }
    for method in [
        "powerProfile.set",
        "powerProfile.resumeAutomatic",
        "powerProfile.setBatteryAware",
        "powerProfile.setActionEnabled",
    ] {
        let mut state = PowerProfileState {
            available: true,
            profile: "balanced".into(),
            battery_aware: Some(false),
            profiles: ["power-saver", "balanced", "performance"]
                .map(|name| PowerProfile {
                    name: name.into(),
                    ..Default::default()
                })
                .to_vec(),
            actions: vec![PowerProfileAction {
                name: "amdgpu_panel_power".into(),
                enabled: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        state.battery_automation.level = "normal".into();
        state.battery_automation.status = "waiting".into();
        let (params, rejected) = match method {
            "powerProfile.set" => {
                state.profile = "performance".into();
                state.battery_automation.level = "warning".into();
                state.battery_automation.profile = "power-saver".into();
                state.battery_automation.status = "paused".into();
                (
                    serde_json::to_value(ProfileRequest {
                        profile: "performance".into(),
                    })
                    .unwrap(),
                    refused_profile(method, json!({"profile": false})),
                )
            }
            "powerProfile.setBatteryAware" => {
                state.battery_aware = Some(true);
                (
                    serde_json::to_value(EnabledRequest { enabled: true }).unwrap(),
                    refused_profile(method, json!({"enabled": "true"})),
                )
            }
            "powerProfile.setActionEnabled" => {
                state.actions[0].enabled = true;
                (
                    serde_json::to_value(ProfileActionRequest {
                        action: "amdgpu_panel_power".into(),
                        enabled: true,
                    })
                    .unwrap(),
                    refused_profile(
                        method,
                        json!({"action": "amdgpu_panel_power", "enabled": "true"}),
                    ),
                )
            }
            "powerProfile.resumeAutomatic" => {
                state.profile = "power-saver".into();
                state.battery_automation.level = "warning".into();
                state.battery_automation.profile = "power-saver".into();
                state.battery_automation.status = "active".into();
                (json!({}), (None, None)) // This method has no request decoder in v1.
            }
            _ => unreachable!("unregistered power-profile fixture method"),
        };
        state.next_manual_profile = crate::power::next_manual_profile(&state);
        let mut limited = state.clone();
        limited.performance_degraded = "high-operating-temperature".into();
        limited.battery_aware = None; // Optional telemetry may be unavailable after a successful effect.
        fixture.insert(
            method.into(),
            case(
                params,
                power_profile(Ok(state)),
                power_profile(Ok(limited)),
                power_profile(Err(
                    anyhow::anyhow!("denied").context("Power Profiles operation rejected")
                )),
                rejected,
            ),
        );
    }
    fixture.extend(crate::workspace::control_fixtures());
    Value::Object(fixture)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_generated_control_contract_has_complete_examples() {
        let fixtures = super::fixture();
        for method in crate::protocol::registry()["methods"].as_array().unwrap() {
            if method.get("params_schema").is_none() {
                continue;
            }
            let name = method["name"].as_str().unwrap();
            let example = fixtures
                .get(name)
                .unwrap_or_else(|| panic!("missing control fixture: {name}"));
            for key in [
                "params",
                "success",
                "limited",
                "failed",
                "invalid_params",
                "rejected",
            ] {
                assert!(example.get(key).is_some(), "{name}: missing {key}");
            }
            let required = method["result_schema"]["required"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: missing required reply fields"));
            assert!(!required.is_empty(), "{name}: unconstrained reply");
            for outcome in ["success", "limited"] {
                let payload = &example[outcome]["data"][method["response_key"].as_str().unwrap()];
                for key in required {
                    assert!(
                        payload.get(key.as_str().unwrap()).is_some(),
                        "{name}: {outcome} omits {key}"
                    );
                }
            }
        }
    }
}
