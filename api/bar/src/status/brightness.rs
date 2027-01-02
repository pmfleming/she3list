//! The backlight of the screen.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{Step, effect, examples};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrightnessState {
    pub available: bool,
    pub device: String,
    /// As the device counts.
    pub brightness: u64,
    pub max_brightness: u64,
    pub percent: u8,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PercentRequest {
    /// From 1 to 100: zero turns some screens off.
    pub percent: u8,
}

/// Why the screen is as bright as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSet {
    /// This computer has no screen with a light of its own.
    NoBacklight,
    /// The daemon may not change it, and the program that may did not do it either.
    NotAllowed,
}

const EFFECT: MethodPolicy = effect("brightness");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::BarDaemon];
    table: 20;
    methods {
        /// It stays between 1 and 100.
        Adjust {
            name: "brightness.adjust", params: Step, result: BrightnessState, refuses: NotSet,
            handler: adjust, policy: EFFECT, example: Step { percent: -5 },
            result_example: examples::brightness(),
        }
        Set {
            name: "brightness.set", params: PercentRequest, result: BrightnessState,
            refuses: NotSet, handler: set, policy: EFFECT, example: PercentRequest { percent: 50 },
        }
    }
    streams {
        BrightnessChanged {
            name: "brightness.changed", state: Published<BrightnessState>,
            handler: brightness_changed, example: Published::example(examples::brightness()),
        }
    }
}
