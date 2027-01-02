//! The power profile: the state of the profile service, and what can be set.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{examples, slow_effect};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerProfileState {
    pub available: bool,
    pub profile: String,
    pub driver: String,
    pub profiles: Vec<PowerProfile>,
    /// Explicit manual-cycle target; absent when the current state cannot cycle.
    pub next_manual_profile: Option<String>,
    pub performance_degraded: String,
    pub version: String,
    pub battery_aware: Option<bool>,
    pub actions: Vec<PowerProfileAction>,
    pub active_holds: Vec<PowerProfileHold>,
    pub battery_automation: BatteryAutomationState,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerProfile {
    pub name: String,
    pub driver: String,
    pub platform_driver: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerProfileAction {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

/// More of them are not told.
pub const MOST_HOLDS: u32 = 1024;

/// Its texts have at most [`MOST_TEXT`](super::MOST_TEXT) bytes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerProfileHold {
    pub application_id: String,
    pub profile: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryAutomationState {
    pub level: String,
    pub status: String,
    pub profile: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRequest {
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnabledRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileActionRequest {
    pub action: String,
    pub enabled: bool,
}

/// Why the profile, or how it is chosen, was not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSet {
    /// This computer does not have it: the profile, the action, or this way to choose.
    NotSupported,
    /// The connection to the profile service is being made again. Nothing happened.
    Reconnecting,
}

const EFFECT: MethodPolicy = slow_effect("power-profile");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::PowerDaemon];
    table: 3;
    methods {
        /// The person's own choice. Below a level of the battery the daemon leaves the profile
        /// alone from then on, until [`ResumeAutomatic`].
        SetProfile {
            name: "powerProfile.set", params: ProfileRequest, result: PowerProfileState,
            refuses: NotSet, handler: set_profile, policy: EFFECT,
            example: ProfileRequest { profile: "balanced".into() },
            result_example: examples::power_profile(),
        }
        ResumeAutomatic {
            name: "powerProfile.resumeAutomatic", params: (), result: PowerProfileState,
            refuses: NotSet, handler: resume_automatic, policy: EFFECT, example: (),
        }
        SetBatteryAware {
            name: "powerProfile.setBatteryAware", params: EnabledRequest,
            result: PowerProfileState, refuses: NotSet, handler: set_battery_aware,
            policy: EFFECT, example: EnabledRequest { enabled: true },
        }
        SetActionEnabled {
            name: "powerProfile.setActionEnabled", params: ProfileActionRequest,
            result: PowerProfileState, refuses: NotSet, handler: set_action_enabled,
            policy: EFFECT,
            example: ProfileActionRequest { action: "amdgpu_panel_power".into(), enabled: true },
        }
    }
    streams {
        PowerProfileChanged {
            name: "power-profile.changed", state: Published<PowerProfileState>,
            handler: power_profile_changed,
            example: Published::example(examples::power_profile()),
        }
    }
}
