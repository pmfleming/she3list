//! Changes of the battery that go on after their first answer. The daemon serves them
//! beside the connection, which they belong to.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{Call, WireError, read_result};

use crate::API;

/// A change that may ask for a password, so its answer does not wait for the end. `method`
/// is one of those that change the battery, except `battery.setAlertPolicy`.
pub use start_operation::Start as StartOperation;

// Refusals name this type.
mod start_operation {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Start {
        pub method: String,
        pub params: Value,
    }
}

pub use lookup_operation::Lookup as LookupOperation;

// Refusals name this type.
mod lookup_operation {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Lookup {
        pub operation_id: String,
    }
}

/// A started change. It belongs to the connection that started it, and ends with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    pub state: OperationState,
    /// To cancel is a wish. What was already written stays.
    pub cancellation_requested: bool,
    /// The whole answer of the method, when finished. See [`Self::result`].
    pub response: Option<Value>,
    /// How long after its end the daemon can still be asked about it.
    pub retention_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationState {
    Running,
    Finished,
}

impl Operation {
    /// What `C`, the method that was started, gave. `None` while it runs.
    pub fn result<C: Call>(&self) -> Option<Result<C::Result, WireError>>
    where
        C::Result: serde::de::DeserializeOwned,
    {
        let response = self.response.as_ref()?;
        Some(read_result::<C>(API, &response.to_string()))
    }
}

#[derive(Debug, Serialize)]
pub struct Reply {
    operation: Operation,
}

fn reply(operation: Operation) -> Reply {
    Reply { operation }
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::PowerDaemon];
    reply: Reply;
    Start {
        name: "battery.operation.start", params: StartOperation, result: Operation, handler: start,
        reply: reply, response_key: "operation",
        example: StartOperation {
            method: "battery.setProtection".into(), params: json!({"battery_id": "BAT0", "enabled": true}),
        },
        registry: json!({
            "params": {"method": "battery.setProtection", "params": {"battery_id": "BAT0", "enabled": true}},
            "result": "operation",
            "execution": {
                "mode": "operation", "ack_budget_ms": 1000, "budget_ms": 300000,
                "owner_scoped": true, "replay": "never",
            },
        }),
    }
    Status {
        name: "battery.operation.status", params: LookupOperation, result: Operation, handler: status,
        reply: reply, response_key: "operation",
        example: LookupOperation { operation_id: "battery-operation-1".into() },
        registry: json!({
            "params": {"operation_id": "battery-operation-1"}, "result": "operation",
        }),
    }
    Cancel {
        name: "battery.operation.cancel", params: LookupOperation, result: Operation, handler: cancel,
        reply: reply, response_key: "operation",
        example: LookupOperation { operation_id: "battery-operation-1".into() },
        registry: json!({
            "params": {"operation_id": "battery-operation-1"}, "result": "operation",
            "cancellation": "intent-not-rollback",
        }),
    }
}
