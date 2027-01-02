//! What the session can ask the daemon.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use crate::{
    building::{BuildChange, BuildsSaved},
    examples,
    generations::{self, GenerationPage, Generations as List},
    history::{HistoryPage, RunLog},
    overview::{self, UpdateState},
    params::{
        Action, BegunBy, GenerationParams, GenerationsParams, HistoryParams, LogParams, OpenParams,
        PolicyChange, PolicyParams,
    },
    refusals::{NoGenerations, NoHistory, NoLog, NoPolicy, NoWorker, NotSaved, NotStarted},
    software::{self, PackagePolicy},
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

const READ: MethodPolicy = MethodPolicy {
    ack_budget_ms: 5500,
    request_bytes: 64 * 1024,
    // A burst of reads, one for each change, waits and is not turned away.
    max_in_flight: 40,
    max_owner_in_flight: 40,
    ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "updates")
};
const EFFECT: MethodPolicy = MethodPolicy {
    ack_budget_ms: 5500,
    request_bytes: 64 * 1024,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "updates")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::UpdateDaemon];
    table: 0;
    methods {
        /// Looks at the jobs again. It asks nobody on the network, for that there is
        /// [`Action`].
        Refresh {
            name: "updates.refresh", params: (), result: UpdateState,
            handler: refresh, policy: READ, example: (),
            result_example: examples::state(),
        }
        /// How everything stands. What cannot be read is unknown, and the rest is there.
        Overview {
            name: "updates.getOverview", params: (), result: overview::Overview,
            handler: overview, policy: READ, example: (),
            result_example: examples::overview(),
        }
        History {
            name: "updates.queryHistory", params: HistoryParams, result: HistoryPage,
            refuses: NoHistory, handler: history, policy: READ,
            example: examples::history_params(), result_example: examples::history(),
        }
        /// The last lines of what a run said.
        Log {
            name: "updates.readLog", params: LogParams, result: RunLog, refuses: NoLog,
            handler: log, policy: READ,
            example: LogParams { run_id: "run-1".into() }, result_example: examples::log(),
        }
        /// The systems that can still be started, and what an update would do now.
        Generations {
            name: "updates.listGenerations", params: GenerationsParams, result: List,
            refuses: NoGenerations, handler: generations, policy: READ,
            example: examples::generations_params(), result_example: examples::generations(),
        }
        Generation {
            name: "updates.getGeneration", params: GenerationParams, result: GenerationPage,
            refuses: NoGenerations, handler: generation, policy: READ,
            example: examples::generation_params(generations::Page::System),
            result_example: examples::generation_page(generations::Page::System),
        }
        /// `None`: nobody configured this package.
        PackagePolicyOf {
            name: "updates.getPackagePolicy", params: PolicyParams,
            result: Option<PackagePolicy>, refuses: NoPolicy, handler: package_policy,
            policy: READ, example: examples::policy_params(),
            result_example: Some(examples::package_policy()),
        }
        /// What the package is now, when it is another one. Root checks who asks.
        SetPackagePolicy {
            name: "updates.setPackagePolicy", params: PolicyChange, result: PackagePolicy,
            refuses: NotSaved, handler: set_package_policy, policy: EFFECT,
            example: examples::policy_change(),
            result_example: examples::package_policy(),
        }
        /// When the computer builds by itself. What it is now is in the [`UpdateState`], with the
        /// build that goes on, and there it is said when to ask this again without a press.
        /// Root checks who asks.
        ///
        /// Turning it off while such a build runs needs a word more: see
        /// [`BuildRuns`](NotSaved::BuildRuns).
        SetBuilds {
            name: "updates.setBuilds", params: BuildChange, result: BuildsSaved,
            refuses: NotSaved, handler: set_builds, policy: EFFECT,
            example: examples::build_change(),
            result_example: examples::builds_saved(),
        }
        /// Answers when it has begun, and by whom. What becomes of it is in the jobs, the
        /// history and the next update. The one confirmation of the person is between the
        /// person and the shell: root cannot tell it from a bare call by any program that the
        /// same person runs.
        RunAction {
            name: "updates.runAction", params: Action, result: BegunBy, refuses: NotStarted,
            handler: run_action, policy: EFFECT,
            example: examples::update(), result_example: BegunBy::Root,
        }
        /// Shows the updates, as a click on a notification does.
        Open {
            name: "updates.open", params: OpenParams, result: (), handler: open,
            policy: EFFECT,
            example: OpenParams {
                run_id: Some("run-1".into()), activation_token: Some("token".into()),
            },
        }
        /// What is installed and which release there is, for a catalog of applications.
        Software {
            name: "updates.software", params: (), result: software::Software,
            refuses: NoWorker, handler: software, policy: READ, example: (),
            result_example: examples::software(),
        }
    }
    streams {
        /// What is under way. It comes again when a job or the history is another one.
        Changed {
            name: "updates.changed", state: UpdateState, handler: changed,
            example: examples::state(),
        }
    }
}
