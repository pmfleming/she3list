//! What root has written down, for everybody on this computer. Nothing here changes
//! anything, and nobody can name a file, a table or a run.
//!
//! Each connection to `/run/nixos-update-observations.sock` starts a program of its own. A
//! caller checks first that root is at the other end.
use crate::{
    building::{BackgroundBuild, BuildSettings},
    examples,
    generations::JobSeen,
    runs::{Lane, RunRecord},
};
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

/// The last run of a lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneJob {
    pub lane: Lane,
    pub job: JobSeen,
}

/// Where the newest release of an application is asked for. The worker knows the address.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReleaseSource {
    Github { repo: String, tag_prefix: String },
    Archive { project: String },
    Gnome { project: String },
    ChromeStable,
    VscodeStable,
    KernelStable,
    ElectrumStable,
    AndroidStudioStable,
}

/// What the last check of a source found. The worker also stores it as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedRelease {
    pub source: ReleaseSource,
    /// Of the last check that found one, which was at `checked_at`.
    pub version: Option<String>,
    pub checked_at: Option<u64>,
    pub attempted_at: u64,
    pub error: Option<String>,
}

/// Why it cannot be read. It is never a reason to show an older observation as the current
/// one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unreadable {
    pub why: String,
}

const READ: MethodPolicy = MethodPolicy {
    ack_budget_ms: 2000,
    request_bytes: 16,
    // 1128 runs at most, and each of them is small in practice.
    result_bytes: 96 * 1024 * 1024,
    ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "updates")
};

// `None` everywhere: the worker has not written any yet.
shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::UpdateObservations];
    table: 2;
    methods {
        /// The newest run comes first.
        History {
            name: "observations.history", params: (), result: Option<Vec<RunRecord>>,
            refuses: Unreadable, handler: history, policy: READ, example: (),
            result_example: Some(vec![examples::run()]),
        }
        Jobs {
            name: "observations.jobs", params: (), result: Option<Vec<LaneJob>>,
            refuses: Unreadable, handler: jobs, policy: READ, example: (),
            result_example: Some(examples::lane_jobs()),
        }
        Releases {
            name: "observations.releases", params: (), result: Option<Vec<CheckedRelease>>,
            refuses: Unreadable, handler: releases, policy: READ, example: (),
            result_example: Some(examples::releases()),
        }
        /// When the computer builds by itself. Until somebody has chosen it does not.
        Builds {
            name: "observations.builds", params: (), result: Option<BuildSettings>,
            refuses: Unreadable, handler: builds, policy: READ, example: (),
            result_example: Some(examples::build_settings()),
        }
        /// The build that the computer began by itself last.
        Background {
            name: "observations.background", params: (), result: Option<BackgroundBuild>,
            refuses: Unreadable, handler: background, policy: READ, example: (),
            result_example: Some(examples::background_build()),
        }
    }
}
