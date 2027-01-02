//! The volume, and what is muted.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{Step, effect, examples};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioState {
    pub available: bool,
    pub sink_name: String,
    pub sink_description: String,
    pub volume_percent: u8,
    pub muted: bool,
    pub input_available: bool,
    pub source_name: String,
    pub source_description: String,
    pub input_muted: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuteRequest {
    /// Without a value, the other way round.
    pub muted: Option<bool>,
}

/// Why everything sounds as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotAdjusted {
    /// Nobody answers at the sound server.
    Unavailable,
    /// There is nothing that plays, or nothing that records.
    NoDevice,
}

const EFFECT: MethodPolicy = effect("audio");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::BarDaemon];
    table: 19;
    methods {
        /// From 0 to 100. It also takes a mute away.
        Adjust {
            name: "audio.adjust", params: Step, result: AudioState, refuses: NotAdjusted,
            handler: adjust, policy: EFFECT, example: Step { percent: 5 },
            result_example: examples::audio(),
        }
        SetMuted {
            name: "audio.setMuted", params: MuteRequest, result: AudioState, refuses: NotAdjusted,
            handler: set_muted, policy: EFFECT, example: MuteRequest { muted: None },
        }
        SetInputMuted {
            name: "audio.setInputMuted", params: MuteRequest, result: AudioState,
            refuses: NotAdjusted, handler: set_input_muted, policy: EFFECT,
            example: MuteRequest { muted: Some(true) },
        }
    }
    streams {
        AudioChanged {
            name: "audio.changed", state: Published<AudioState>, handler: audio_changed,
            example: Published::example(examples::audio()),
        }
    }
}
