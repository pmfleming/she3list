//! The power profile: the state of the profile service, and what can be set.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use crate::{NoParams, replies::effect};

// Published schemas have the names of these types and any `///` on them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    #[serde(default)]
    pub battery_automation: BatteryAutomationState,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PowerProfile {
    pub name: String,
    pub driver: String,
    pub platform_driver: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PowerProfileAction {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PowerProfileHold {
    pub application_id: String,
    pub profile: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BatteryAutomationState {
    pub level: String,
    pub status: String,
    pub profile: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileRequest {
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EnabledRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileActionRequest {
    pub action: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
pub struct Reply {
    power_profile: PowerProfileState,
}

fn reply(power_profile: PowerProfileState) -> Reply {
    Reply { power_profile }
}

const POLICY: MethodPolicy = effect("power-profile");

// The published entries do not say which stream these change: `power-profile.changed`.
shelllist_daemon_core::declare_api! {
    daemons: [crate::PowerDaemon];
    reply: Reply;
    SetProfile {
        name: "powerProfile.set", params: ProfileRequest, result: PowerProfileState, handler: set_profile,
        reply: reply, response_key: "power_profile", policy: POLICY,
        example: ProfileRequest { profile: "balanced".into() },
    }
    ResumeAutomatic {
        name: "powerProfile.resumeAutomatic", params: NoParams, result: PowerProfileState, handler: resume_automatic,
        reply: reply, response_key: "power_profile", policy: POLICY, example: NoParams,
    }
    SetBatteryAware {
        name: "powerProfile.setBatteryAware", params: EnabledRequest, result: PowerProfileState, handler: set_battery_aware,
        reply: reply, response_key: "power_profile", policy: POLICY,
        example: EnabledRequest { enabled: true },
    }
    SetActionEnabled {
        name: "powerProfile.setActionEnabled", params: ProfileActionRequest, result: PowerProfileState, handler: set_action_enabled,
        reply: reply, response_key: "power_profile", policy: POLICY,
        example: ProfileActionRequest { action: "amdgpu_panel_power".into(), enabled: true },
    }
}
