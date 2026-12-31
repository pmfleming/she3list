//! Sleep: what the system can do, when it does it by itself, and the lid.
//!
//! The types of the policy are closed, because they are also the parameters of
//! [`SetPolicy`] and the file it is saved in. They cannot get a field without a new version.
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{NoParams, stream};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerSleepState {
    pub available: bool,
    pub can_suspend: String,
    pub can_hibernate: String,
    pub preparing_for_sleep: bool,
    /// Monotonic within this daemon lifetime; survives telemetry refreshes.
    #[serde(default)]
    pub resume_generation: u64,
    #[serde(default)]
    pub operation: SleepOperation,
    pub lock_before_sleep: bool,
    /// True only when logind reports this daemon's temporary sleep inhibitor.
    #[serde(default)]
    pub keep_awake: bool,
    pub inhibitors: Vec<SleepInhibitor>,
    #[serde(default)]
    pub diagnostics: SleepDiagnostics,
    pub error: Option<String>,
}

/// Public sleep outcome data; tracking and lease ownership stay in the sleep domain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SleepOperation {
    pub id: u64,
    pub action: String,
    pub phase: String,
    pub job: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SleepInhibitor {
    pub what: String,
    pub who: String,
    pub why: String,
    pub mode: String,
    pub uid: u32,
    pub pid: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SleepDiagnostics {
    pub hardware: Option<String>,
    pub suspend_mode: Option<String>,
    pub supported_suspend_modes: Vec<String>,
    pub disk_swap_available: Option<bool>,
    pub resume_device_configured: Option<bool>,
    pub hibernate_issues: Vec<String>,
    pub guidance: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SleepPolicyState {
    pub available: bool,
    pub policy: SleepPolicy,
    pub active_profile: String,
    pub hibernate_available: bool,
    /// Supported and currently authorized/uninhibited, including helper policy.
    #[serde(default)]
    pub hibernate_ready: bool,
    pub hibernate_error: Option<String>,
    pub lid: LidState,
    #[serde(default)]
    pub critical_battery: CriticalState,
    pub last_error: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SleepPolicy {
    /// Older policies retain logind's declarative lid behavior.
    #[serde(default)]
    pub lid_action: LidAction,
    #[serde(default)]
    pub critical_battery: CriticalPolicy,
    pub same_profile: bool,
    pub battery: SleepProfile,
    pub plugged: SleepProfile,
}

impl Default for SleepPolicy {
    fn default() -> Self {
        Self {
            lid_action: LidAction::System,
            critical_battery: CriticalPolicy::default(),
            same_profile: true,
            battery: SleepProfile::default(),
            plugged: SleepProfile::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SleepProfile {
    /// Zero disables automatic sleep.
    pub sleep_minutes: u32,
    /// Additional time asleep, not another inactivity deadline. Zero means suspend only.
    pub hibernate_minutes: u32,
}

impl Default for SleepProfile {
    fn default() -> Self {
        Self {
            sleep_minutes: 30,
            hibernate_minutes: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LidAction {
    #[default]
    System,
    Ignore,
    Lock,
    Suspend,
    Hibernate,
    Profile,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LidState {
    #[serde(default)]
    pub closed: Option<bool>,
    pub available: bool,
    pub managed: bool,
    pub error: Option<String>,
}

/// Hibernate when the battery is almost empty.
pub use critical_policy::Policy as CriticalPolicy;

// Refusals name this type.
mod critical_policy {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct Policy {
        pub enabled: bool,
        /// From 1 to 20.
        pub percent: u8,
        /// From 30 to 300: the time in which it can be cancelled.
        pub grace_seconds: u32,
    }

    impl Default for Policy {
        fn default() -> Self {
            Self {
                enabled: false,
                percent: 5,
                grace_seconds: 60,
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CriticalState {
    pub phase: String,
    pub remaining_seconds: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Lock,
    Suspend,
    Hibernate,
}

impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lock => "lock",
            Self::Suspend => "suspend",
            Self::Hibernate => "hibernate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepAwakeRequest {
    pub enabled: bool,
}

/// From the program that watches for idleness; an old one is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdleRequest {
    pub sleep_minutes: u32,
    pub generation: String,
    pub episode: u64,
}

/// The state after an action was accepted, not after it was done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Accepted {
    pub power_sleep: PowerSleepState,
    /// With [`Lock`], [`Suspend`] and [`Hibernate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<Action>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Accepted(Accepted),
    Policy { sleep_policy: SleepPolicyState },
}

fn policy(sleep_policy: SleepPolicyState) -> Reply {
    Reply::Policy { sleep_policy }
}

fn policy_example() -> SleepPolicy {
    SleepPolicy {
        lid_action: LidAction::Profile,
        critical_battery: CriticalPolicy::default(),
        same_profile: true,
        battery: SleepProfile {
            sleep_minutes: 30,
            hibernate_minutes: 120,
        },
        plugged: SleepProfile {
            sleep_minutes: 60,
            hibernate_minutes: 180,
        },
    }
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::PowerDaemon];
    reply: Reply;
    Lock {
        name: "powerSleep.lock", params: NoParams, result: Accepted, handler: lock,
        reply: Reply::Accepted, whole_body: true, stream: stream::POWER_SLEEP, example: NoParams,
        registry: json!({"params": {}, "result": "power_sleep"}),
    }
    Suspend {
        name: "powerSleep.suspend", params: NoParams, result: Accepted, handler: suspend,
        reply: Reply::Accepted, whole_body: true, stream: stream::POWER_SLEEP, example: NoParams,
        registry: json!({"params": {}, "result": "power_sleep"}),
    }
    Hibernate {
        name: "powerSleep.hibernate", params: NoParams, result: Accepted, handler: hibernate,
        reply: Reply::Accepted, whole_body: true, stream: stream::POWER_SLEEP, example: NoParams,
        registry: json!({"params": {}, "result": "power_sleep"}),
    }
    SetKeepAwake {
        name: "powerSleep.setKeepAwake", params: KeepAwakeRequest, result: Accepted, handler: set_keep_awake,
        reply: Reply::Accepted, whole_body: true, stream: stream::POWER_SLEEP,
        example: KeepAwakeRequest { enabled: true },
        registry: json!({"params": {"enabled": true}, "result": "power_sleep"}),
    }
    // Leaves `critical_battery` as it is saved, whatever is in the parameters.
    SetPolicy {
        name: "powerSleep.setPolicy", params: SleepPolicy, result: SleepPolicyState, handler: set_policy,
        reply: policy, response_key: "sleep_policy", stream: stream::SLEEP_POLICY,
        example: policy_example(),
        registry: json!({
            "params": {
                "lid_action": "profile", "same_profile": true,
                "battery": {"sleep_minutes": 30, "hibernate_minutes": 120},
                "plugged": {"sleep_minutes": 60, "hibernate_minutes": 180},
            },
            "result": "sleep_policy",
        }),
    }
    Idle {
        name: "powerSleep.idle", params: IdleRequest, result: Accepted, handler: idle,
        reply: Reply::Accepted, whole_body: true, stream: stream::POWER_SLEEP,
        example: IdleRequest { sleep_minutes: 30, generation: "1234-5678".into(), episode: 1 },
        registry: json!({
            "params": {"sleep_minutes": 30, "generation": "1234-5678", "episode": 1},
            "result": "power_sleep",
        }),
    }
    CancelCritical {
        name: "powerSleep.cancelCritical", params: NoParams, result: SleepPolicyState, handler: cancel_critical,
        reply: policy, response_key: "sleep_policy", stream: stream::SLEEP_POLICY, example: NoParams,
        registry: json!({"params": {}, "result": "sleep_policy"}),
    }
    SetCriticalPolicy {
        name: "powerSleep.setCriticalPolicy", params: CriticalPolicy, result: SleepPolicyState, handler: set_critical_policy,
        reply: policy, response_key: "sleep_policy", stream: stream::SLEEP_POLICY,
        example: CriticalPolicy::default(),
        registry: json!({
            "params": {"enabled": false, "percent": 5, "grace_seconds": 60},
            "result": "sleep_policy",
        }),
    }
}
