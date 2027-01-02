//! `power-daemon`: the battery, the power profile and sleep. Each subject has a table of its
//! own, and here is what they have in common.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Daemon, Watch},
    socket::Opening,
};

use crate::published::Published;

pub mod battery;
pub mod examples;
pub mod operations;
pub mod profile;
pub mod sleep;

/// A longer text of another program, such as why it keeps the computer awake, is cut there.
pub const MOST_TEXT: u32 = 512;

/// `power-daemon` as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct PowerDaemon;

impl Daemon for PowerDaemon {
    const OPENING: Opening = crate::OPENING;
    const SOCKET: &'static str = "power-daemon";
}

/// The state of every stream, read at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PowerSnapshot {
    pub battery: Published<battery::BatteryState>,
    pub power_profile: Published<profile::PowerProfileState>,
    pub power_sleep: Published<sleep::PowerSleepState>,
    pub sleep_policy: Published<sleep::SleepPolicyState>,
}

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "power");

/// As much as all its streams may say, so that it never says less than they do.
const SNAPSHOT: MethodPolicy = MethodPolicy {
    result_bytes: battery::BatteryChanged::MOST_EVENT as usize
        + profile::PowerProfileChanged::MOST_EVENT as usize
        + sleep::PowerSleepChanged::MOST_EVENT as usize
        + sleep::SleepPolicyChanged::MOST_EVENT as usize,
    ..READ
};

/// A change that waits for the kernel, for logind or for the helper, one after the other.
const fn slow_effect(domain: &'static str) -> MethodPolicy {
    MethodPolicy {
        ack_budget_ms: 90_000,
        ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, domain)
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [PowerDaemon];
    table: 0;
    methods {
        /// For who wants to look once. Who watches a stream gets its state from there.
        Snapshot {
            name: "power.snapshot", params: (), result: PowerSnapshot,
            handler: snapshot, policy: SNAPSHOT, example: (),
            result_example: examples::snapshot(),
        }
    }
}
