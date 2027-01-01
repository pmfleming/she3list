//! Changes of the battery that may ask for a password, so their answer does not wait for the
//! end.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, socket::Answer};

use super::{
    READ,
    battery::{
        BatteryRequest, Changed, InhibitionRequest, NotChanged, ProtectionRequest, ThresholdRequest,
    },
    examples,
};

/// Every change of the battery but the one of its alerts, which asks nobody. They are the
/// methods of [`battery`](super::battery) with the same names, which never ask for a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    SetThresholds(ThresholdRequest),
    SetProtection(ProtectionRequest),
    ChargeOnce(BatteryRequest),
    SetChargingInhibited(InhibitionRequest),
    StartCalibration(BatteryRequest),
    CancelCalibration(BatteryRequest),
}

/// A started change. It belongs to the connection that started it. When that ends, it is
/// cancelled, and forgotten as soon as it is known what became of the battery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    /// To cancel is a wish. What was already written stays.
    pub cancellation_requested: bool,
    /// `None` while it goes on. Then what the method of this change would have answered.
    pub outcome: Option<Answer<Changed, NotChanged>>,
}

impl Operation {
    #[must_use]
    pub const fn is_over(&self) -> bool {
        self.outcome.is_some()
    }
}

/// How long after its end the daemon can still be asked about an operation.
pub const KEPT: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupOperation {
    pub operation_id: String,
}

/// Why a change was not started. Nothing happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotStarted {
    /// Another one goes on, perhaps of another connection. Also one that was cancelled does,
    /// until it is known what became of the battery.
    AnotherRuns,
}

/// The daemon knows no operation of this name that was begun on this connection. It was
/// never there, it is too long ago, or it belongs to another connection. Read the state of the
/// battery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoOperation {
    NotKnown,
}

const OPERATION: MethodPolicy = MethodPolicy {
    ack_budget_ms: 1000,
    ..MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "battery")
};
const CANCEL: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "battery");

fn example() -> LookupOperation {
    LookupOperation {
        operation_id: "battery-operation-1".into(),
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::PowerDaemon];
    table: 2;
    methods {
        /// Answers when the change is begun. What becomes of it comes after the answer. After
        /// five minutes the daemon cancels it.
        Start {
            name: "battery.operation.start", params: Change, result: Operation,
            refuses: NotStarted, then: Going, handler: start, policy: OPERATION,
            example: Change::SetProtection(ProtectionRequest {
                battery_id: Some("BAT0".into()), enabled: true, start_percent: None,
                end_percent: None,
            }),
            result_example: examples::operation(),
        }
        Status {
            name: "battery.operation.status", params: LookupOperation, result: Operation,
            refuses: NoOperation, handler: status, policy: READ, example: example(),
        }
        /// Says that it shall end, and does not wait for that. It is no way back.
        Cancel {
            name: "battery.operation.cancel", params: LookupOperation, result: Operation,
            refuses: NoOperation, handler: cancel, policy: CANCEL, example: example(),
        }
    }
    streams {
        /// One operation that was begun on this connection, from how it is now to its end. The
        /// part is its `id`.
        Going {
            name: "battery.operation", part: String, part_example: "battery-operation-1".into(),
            state: Operation, refuses: NoOperation, handler: going,
            example: examples::operation(),
        }
    }
}
