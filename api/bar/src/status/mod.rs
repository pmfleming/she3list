//! `bar-daemon`: media, sound, brightness, and what else belongs to the status bar itself. Each
//! subject has a table of its own, and here is what they have in common.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Daemon, Watch},
    socket::Opening,
};

pub mod audio;
pub mod brightness;
pub mod examples;
pub mod media;
pub mod search;
pub mod theme;

use crate::published::Published;

/// `bar-daemon` as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct BarDaemon;

impl Daemon for BarDaemon {
    const OPENING: Opening = crate::OPENING;
    const SOCKET: &'static str = "bar-daemon";
}

/// The state of every stream, read at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub media: Published<media::MediaState>,
    pub audio: Published<audio::AudioState>,
    pub brightness: Published<brightness::BrightnessState>,
    /// What was known last: the daemon only looks while somebody watches [`HardwareChanged`].
    pub osd_hardware: Published<OsdHardwareState>,
    pub theme: Published<theme::ThemeRoles>,
}

/// What the keys of a laptop change without a program: locks, keyboard light, privacy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OsdHardwareState {
    pub available: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub keyboard_backlight_percent: Option<u8>,
    pub microphone_privacy: bool,
    pub camera_privacy: bool,
    pub error: Option<String>,
}

/// Something to add to a percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub percent: i16,
}

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "bar");

/// As much as all its streams may say, so that it never says less than they do.
const SNAPSHOT: MethodPolicy = MethodPolicy {
    result_bytes: media::MediaChanged::MOST_EVENT as usize
        + audio::AudioChanged::MOST_EVENT as usize
        + brightness::BrightnessChanged::MOST_EVENT as usize
        + HardwareChanged::MOST_EVENT as usize
        + theme::ThemeChanged::MOST_EVENT as usize,
    ..READ
};

/// A change goes on when its caller goes away.
const fn effect(domain: &'static str) -> MethodPolicy {
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, domain)
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [BarDaemon];
    table: 17;
    methods {
        /// For who wants to look once. Who watches a stream gets its state from there.
        Snapshot {
            name: "bar.snapshot", params: (), result: StatusSnapshot,
            handler: snapshot, policy: SNAPSHOT, example: (),
            result_example: examples::snapshot(),
        }
    }
    streams {
        /// Every step is told to a caller that keeps up, because a key that is pressed twice is
        /// shown twice. The daemon looks for it only while somebody watches, so the first state
        /// can be an old one.
        HardwareChanged {
            name: "osd-hardware.changed", state: Published<OsdHardwareState>,
            handler: hardware_changed,
            example: Published::example(examples::osd_hardware()),
        }
    }
}
