//! `bar-daemon`: media, audio, brightness, and what else belongs to the status bar itself.
use serde::Serialize;
use serde_json::{Value, json};
use shelllist_daemon_core::method_schemas;

pub mod audio;
pub mod brightness;
pub mod media;
pub mod osd_hardware;
pub mod theme;

use crate::{replies::effect, stream};
use audio::{AudioState, DeltaRequest, MuteRequest};
use brightness::{BrightnessState, PercentRequest};
use media::{MediaRequest, Operation};
use theme::{ThemeRequest, ThemeRoles};

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Media(Operation),
    Audio { audio: AudioState },
    Brightness { brightness: BrightnessState },
    Theme { theme: ThemeRoles },
}

/// The published entries have limits, in the domain of the power profile, that the daemon
/// never set. So they are written into the entry only.
fn theme_entry() -> Value {
    let mut entry = method_schemas::<ThemeRequest, ThemeRoles>();
    entry["response_key"] = json!("theme");
    entry["params_example"] = json!(theme_example());
    entry["policy"] = json!(effect("power-profile"));
    entry
}

fn theme_example() -> ThemeRequest {
    ThemeRequest {
        seed: "#6750a4".into(),
        dark: false,
    }
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::BarDaemon];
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
    // Also publishes the colours.
    ConfigureTheme {
        name: "theme.configure", params: ThemeRequest, result: ThemeRoles, handler: configure_theme,
        reply: |theme| Reply::Theme { theme }, response_key: "theme", stream: stream::THEME,
        example: theme_example(), registry: theme_entry(),
    }
    ResolveTheme {
        name: "theme.resolve", params: ThemeRequest, result: ThemeRoles, handler: resolve_theme,
        reply: |theme| Reply::Theme { theme }, response_key: "theme",
        example: theme_example(), registry: theme_entry(),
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
