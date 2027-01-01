//! What a person may ask root to do: `/run/nixos-update-actions.sock`, which the group
//! `wheel` may open. Root looks at everything again, whatever the caller has seen.
use crate::{params::Action, refusals::NotStarted};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

const EFFECT: MethodPolicy = MethodPolicy {
    // Less than the time that the unit has, so that there is an answer.
    ack_budget_ms: 3500,
    request_bytes: 64,
    result_bytes: 64,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "updates")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::UpdateActions];
    table: 3;
    methods {
        /// Answers when it has begun, and not when it is done.
        Begin {
            name: "actions.begin", params: Action, result: (), refuses: NotStarted,
            handler: begin, policy: EFFECT,
            example: Action::Update { plan: "0123456789abcdef".into() },
        }
    }
}
