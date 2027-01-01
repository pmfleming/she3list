//! A table with a secret, refusals of its own, and work that goes on after the answer.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, socket::Secret};

#[derive(Debug, Serialize, Deserialize)]
pub struct Opening {
    pub passphrase: Secret<String>,
    pub drawer: Option<u8>,
}

/// What only the safe refuses. What can happen to any call is in
/// [`Refused`](shelllist_daemon_core::socket::Refused).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotOpened {
    Wrong { tries_left: u8 },
    Locked { seconds: Option<u32> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Door {
    Turning { percent: u8 },
    Open,
    Stuck,
}

const OPEN: MethodPolicy = MethodPolicy {
    ack_budget_ms: 1_000,
    request_bytes: 4 * 1024,
    result_bytes: 1_024,
    ..MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "safe")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::SampleDaemon];
    table: 1;
    methods {
        /// Answers as soon as the passphrase is known to be right. Then the door turns.
        Open {
            name: "safe.open", params: Opening, result: (), refuses: NotOpened, then: Turns,
            handler: open, policy: OPEN,
            example: Opening { passphrase: Secret::new("made up".into()), drawer: Some(2) },
        }
    }
    streams {
        /// The part is the drawer.
        Turns {
            name: "safe.turns", part: u8, part_example: 2, state: Door, refuses: NotOpened,
            handler: turns, example: Door::Turning { percent: 50 },
        }
    }
}
