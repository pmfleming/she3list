//! Sleep: what the system can do, when it does it by itself, and the lid.
//!
//! [`SleepPolicy`] and what is in it are also a file, `sleep.json`. Their names are part of it,
//! and so are the attributes of `serde` on them: an older file has less in it.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{examples, slow_effect};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerSleepState {
    pub available: bool,
    pub can_suspend: String,
    pub can_hibernate: String,
    pub preparing_for_sleep: bool,
    /// Monotonic within this daemon lifetime; survives telemetry refreshes.
    pub resume_generation: u64,
    pub operation: SleepOperation,
    pub lock_before_sleep: bool,
    /// True only when logind reports this daemon's temporary sleep inhibitor.
    pub keep_awake: bool,
    pub inhibitors: Vec<SleepInhibitor>,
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

/// logind keeps no more of them either.
pub const MOST_INHIBITORS: u32 = 8192;

/// Its texts have at most [`MOST_TEXT`](super::MOST_TEXT) bytes.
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
    pub hibernate_ready: bool,
    pub hibernate_error: Option<String>,
    pub lid: LidState,
    pub critical_battery: CriticalState,
    pub last_error: Option<String>,
    pub error: Option<String>,
}

/// When the computer sleeps by itself. It is also the file with these settings, like everything
/// in it, and its names and defaults are those of the file.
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
    pub closed: Option<bool>,
    pub available: bool,
    pub managed: bool,
    pub error: Option<String>,
}

/// Hibernate when the battery is almost empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CriticalPolicy {
    pub enabled: bool,
    /// From 1 to 20.
    pub percent: u8,
    /// From 30 to 300: the time in which it can be cancelled.
    pub grace_seconds: u32,
}

impl Default for CriticalPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            percent: 5,
            grace_seconds: 60,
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
pub struct KeepAwakeRequest {
    pub enabled: bool,
}

/// From the program that watches for idleness; an old one is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub operation: Option<Action>,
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

/// Why the computer was not locked, put to sleep, or kept awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotBegun {
    /// It is being locked or put to sleep already, or nobody knows yet what became of the last
    /// time.
    UnderWay,
    /// *Keep awake* is on.
    KeptAwake,
    /// A program keeps the computer from sleeping.
    Inhibited,
    /// The rules of the system ask for a password, or say no.
    NotAllowed,
    /// This computer cannot do that, or does not say whether it can.
    NotSupported,
    /// The session could not be locked, or it is not the active one any more. Nobody is put to
    /// sleep behind an open screen.
    NotLocked,
    /// The person is back, or the times were changed. Only [`Idle`] says it.
    NotIdle,
}

/// Why the times and the lid were not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyNotSet {
    /// Nobody here puts the computer to sleep by itself: the service that watches for idleness
    /// is not set up, or does not run.
    NotManaged,
    /// To hibernate after a time is asked for, and this computer cannot do that.
    NoHibernate,
}

/// Why it was not set what happens when the battery is almost empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CriticalNotSet {
    /// This computer cannot hibernate.
    NoHibernate,
    /// Another desktop already decides what happens then.
    AnotherDecides,
}

/// Why there was nothing to cancel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotCancelled {
    /// No countdown is running.
    NotPending,
}

const EFFECT: MethodPolicy = slow_effect("sleep");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::PowerDaemon];
    table: 4;
    methods {
        Lock {
            name: "powerSleep.lock", params: (), result: Accepted, refuses: NotBegun,
            handler: lock, policy: EFFECT, example: (),
            result_example: examples::accepted(Action::Lock),
        }
        Suspend {
            name: "powerSleep.suspend", params: (), result: Accepted, refuses: NotBegun,
            handler: suspend, policy: EFFECT, example: (),
        }
        Hibernate {
            name: "powerSleep.hibernate", params: (), result: Accepted, refuses: NotBegun,
            handler: hibernate, policy: EFFECT, example: (),
        }
        SetKeepAwake {
            name: "powerSleep.setKeepAwake", params: KeepAwakeRequest, result: Accepted,
            refuses: NotBegun, handler: set_keep_awake, policy: EFFECT,
            example: KeepAwakeRequest { enabled: true },
        }
        /// Leaves `critical_battery` as it is saved, whatever is in the parameters.
        SetPolicy {
            name: "powerSleep.setPolicy", params: SleepPolicy, result: SleepPolicyState,
            refuses: PolicyNotSet, handler: set_policy, policy: EFFECT, example: policy_example(),
            result_example: examples::sleep_policy(),
        }
        Idle {
            name: "powerSleep.idle", params: IdleRequest, result: Accepted, refuses: NotBegun,
            handler: idle, policy: EFFECT,
            example: IdleRequest {
                sleep_minutes: 30, generation: "1234-5678".into(), episode: 1,
            },
        }
        /// What logind was already asked for cannot be taken back.
        CancelCritical {
            name: "powerSleep.cancelCritical", params: (), result: SleepPolicyState,
            refuses: NotCancelled, handler: cancel_critical, policy: EFFECT, example: (),
        }
        SetCriticalPolicy {
            name: "powerSleep.setCriticalPolicy", params: CriticalPolicy,
            result: SleepPolicyState, refuses: CriticalNotSet, handler: set_critical_policy,
            policy: EFFECT, example: CriticalPolicy::default(),
        }
    }
    streams {
        /// Every step is told to a caller that keeps up: the phases on the way to sleep are shown.
        PowerSleepChanged {
            name: "power-sleep.changed", state: Published<PowerSleepState>,
            handler: power_sleep_changed, example: Published::example(examples::power_sleep()),
        }
        SleepPolicyChanged {
            name: "sleep-policy.changed", state: Published<SleepPolicyState>,
            handler: sleep_policy_changed, example: Published::example(examples::sleep_policy()),
        }
    }
}
