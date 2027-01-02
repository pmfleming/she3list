//! What the worker reads for the daemon. It changes nothing.
use crate::{
    examples,
    generations::{self, GenerationPage, Generations},
    overview,
    params::{GenerationParams, GenerationsParams, PolicyParams},
    refusals::{NoGenerations, NoPolicy, NotStarted},
    software::{self, PackagePolicy},
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

const READ: MethodPolicy = MethodPolicy {
    // Within the time that the daemon waits, so that the worker ends its own programs.
    ack_budget_ms: 4000,
    request_bytes: 16 * 1024,
    result_bytes: 2 * 1024 * 1024,
    ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "updates")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::UpdateReader];
    table: 1;
    methods {
        Report {
            name: "reader.report", params: (), result: overview::Report,
            handler: report, policy: READ, example: (),
            result_example: examples::report(),
        }
        /// Takes less than [`Report`]: it starts no other program.
        Software {
            name: "reader.software", params: (), result: software::Software,
            handler: software, policy: READ, example: (),
            result_example: examples::software(),
        }
        /// Whether the computer may be started again now, for whoever does not have root do it.
        /// It is refused as root would refuse it, except that nobody asks here whether the
        /// restart is needed.
        MayRestart {
            name: "reader.mayRestart", params: (), result: (), refuses: NotStarted,
            handler: may_restart, policy: READ, example: (), result_example: (),
        }
        /// `None`: nobody configured this package.
        Policy {
            name: "reader.policy", params: PolicyParams, result: Option<PackagePolicy>,
            refuses: NoPolicy, handler: policy, policy: READ,
            example: examples::policy_params(),
            result_example: Some(examples::package_policy()),
        }
        List {
            name: "reader.generations", params: GenerationsParams, result: Generations,
            refuses: NoGenerations, handler: generations, policy: READ,
            example: examples::generations_params(),
            result_example: examples::generations(),
        }
        Page {
            name: "reader.generation", params: GenerationParams, result: GenerationPage,
            refuses: NoGenerations, handler: generation, policy: READ,
            example: examples::generation_params(generations::Page::Applications),
            result_example: examples::generation_page(generations::Page::Applications),
        }
    }
}
