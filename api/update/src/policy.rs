//! What the person decides: which release of a package is chosen, and when the computer
//! builds by itself. For
//! `/run/nixos-package-policy.sock`. Only whose system it is may ask, and root.
use crate::{
    building::{BuildChange, BuildsSaved},
    examples,
    params::PolicyChange,
    refusals::NotSaved,
    software::PackagePolicy,
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

const EFFECT: MethodPolicy = MethodPolicy {
    // Less than the time that the unit has, so that there is an answer.
    ack_budget_ms: 2500,
    request_bytes: 16 * 1024,
    result_bytes: 2 * 1024 * 1024,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "updates")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::UpdatePolicy];
    table: 4;
    methods {
        Set {
            name: "policy.set", params: PolicyChange, result: PackagePolicy,
            refuses: NotSaved, handler: set, policy: EFFECT,
            example: examples::policy_change(),
            result_example: examples::package_policy(),
        }
        /// When the computer builds by itself. Turning that off stops the build that runs, after
        /// a warning: see [`BuildRuns`](NotSaved::BuildRuns).
        SetBuilds {
            name: "policy.setBuilds", params: BuildChange, result: BuildsSaved,
            refuses: NotSaved, handler: set_builds, policy: EFFECT,
            example: examples::build_change(),
            result_example: examples::builds_saved(),
        }
    }
}
