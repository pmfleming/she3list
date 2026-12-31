//! `bar-daemon`: media, audio, brightness, and what else belongs to the status bar itself.
use serde::Serialize;
use serde_json::json;
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

pub mod audio;
pub mod brightness;
pub mod media;
pub mod osd_hardware;

use crate::stream;
use audio::{AudioState, DeltaRequest, MuteRequest};
use brightness::{BrightnessState, PercentRequest};
use media::{MediaRequest, Operation};

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Media(Operation),
    Audio { audio: AudioState },
    Brightness { brightness: BrightnessState },
}

const fn effect(domain: &'static str) -> MethodPolicy {
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, domain)
}

shelllist_daemon_core::declare_api! {
    reply: Reply;
    MediaOperation {
        name: "media.operation", params: MediaRequest, result: Operation, handler: media_operation,
        reply: Reply::Media, response_key: "", stream: stream::MEDIA,
        example: MediaRequest { operation: media::operation::PLAY_PAUSE.into(), player_id: None, offset_seconds: None, mode: None },
        registry: json!({
            "params": { "operation": "play-pause", "player_id": null, "offset_seconds": null, "mode": null },
            "result": "operation",
        }),
    }
    // Also takes a mute away.
    AdjustAudio {
        name: "audio.adjust", params: DeltaRequest, result: AudioState, handler: adjust_audio,
        reply: |audio| Reply::Audio { audio }, response_key: "audio",
        policy: effect("audio"), stream: stream::AUDIO, example: DeltaRequest { delta_percent: 5 },
    }
    SetAudioMuted {
        name: "audio.setMuted", params: MuteRequest, result: AudioState, handler: set_audio_muted,
        reply: |audio| Reply::Audio { audio }, response_key: "audio",
        policy: effect("audio"), stream: stream::AUDIO, example: MuteRequest { muted: None },
    }
    SetInputMuted {
        name: "audio.setInputMuted", params: MuteRequest, result: AudioState, handler: set_input_muted,
        reply: |audio| Reply::Audio { audio }, response_key: "audio",
        policy: effect("audio"), stream: stream::AUDIO, example: MuteRequest { muted: None },
    }
    // The published entries of these do not say which stream they change.
    AdjustBrightness {
        name: "brightness.adjust", params: DeltaRequest, result: BrightnessState, handler: adjust_brightness,
        reply: |brightness| Reply::Brightness { brightness }, response_key: "brightness",
        policy: effect("brightness"), example: DeltaRequest { delta_percent: 5 },
    }
    SetBrightness {
        name: "brightness.set", params: PercentRequest, result: BrightnessState, handler: set_brightness,
        reply: |brightness| Reply::Brightness { brightness }, response_key: "brightness",
        policy: effect("brightness"), example: PercentRequest { percent: 50 },
    }
}
