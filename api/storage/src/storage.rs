//! The one table of this api.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method.
use crate::{
    examples,
    model::{self, Policy},
    params::CleanParams,
    refusals::{Busy, NotCleaned},
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "storage");
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "storage");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::StorageDaemon];
    table: 0;
    methods {
        /// What goes on, and everything that is small. Of the disk it reads only the free space
        /// and whether the room for cleaning a full one is there, so it may be asked again and
        /// again.
        State {
            name: "storage.state", params: (), result: model::State,
            handler: state, policy: READ, example: (), result_example: examples::state(),
        }
        /// What was measured last. `None` before the first inventory.
        Inventory {
            name: "storage.inventory", params: (), result: Option<model::Inventory>,
            handler: inventory, policy: READ, example: (),
            result_example: Some(examples::inventory()),
        }
        /// The last cleanups, the newest first, at most 50.
        History {
            name: "storage.history", params: (), result: Vec<model::Run>,
            handler: history, policy: READ, example: (),
            result_example: vec![examples::run()],
        }
        /// Measures anew and removes nothing. Answers when it has begun.
        Scan {
            name: "storage.scan", params: (), result: (), refuses: Busy,
            handler: scan, policy: EFFECT, example: (),
        }
        /// Removes what was looked at, and measures anew. Answers when it has begun.
        /// Everything is looked at once more before it goes, and what has changed stays.
        Clean {
            name: "storage.clean", params: CleanParams, result: (), refuses: NotCleaned,
            handler: clean, policy: EFFECT,
            example: CleanParams {
                revision: "1767139200000000000-4711".into(),
                owners: Some(vec!["/home/user/Projects/example".into()]),
            },
        }
        /// Ends the inventory or the cleanup that is under way, whoever began it, at its next
        /// step. What was removed stays removed, and what was measured for a person is kept as
        /// an inventory that is not `complete`. After work that the daemon began by itself it
        /// begins nothing by itself for an hour. The answer says whether it ends something:
        /// not when nothing goes on, and not any more once the result is being saved.
        Cancel {
            name: "storage.cancel", params: (), result: bool,
            handler: cancel, policy: EFFECT, example: (), result_example: true,
        }
        /// The whole policy. Another one makes another `revision` of the inventory: what is
        /// eligible has changed, and is to be looked at again. Answers with the policy that
        /// holds now.
        SetPolicy {
            name: "storage.setPolicy", params: Policy, result: Policy, refuses: Busy,
            handler: set_policy, policy: EFFECT, example: examples::policy(),
        }
    }
}
