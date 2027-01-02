//! `compositor-daemon`: the workspaces, the displays, and how the focus moves between them. Each
//! subject has a table of its own, and here is what they have in common.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Daemon, StreamPolicy, Watch},
    socket::Opening,
};

pub mod displays;
pub mod examples;
pub mod workspaces;

use crate::published::Published;

/// `compositor-daemon` as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct CompositorDaemon;

impl Daemon for CompositorDaemon {
    const OPENING: Opening = crate::OPENING;
    const SOCKET: &'static str = "compositor-daemon";
}

/// The state of every stream, read at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompositorSnapshot {
    pub workspaces: Published<workspaces::WorkspaceState>,
    /// What was known last: the daemon only looks while somebody watches [`WorkAreaChanged`].
    pub work_area: Published<WorkAreaState>,
    pub preferences: Published<PreferenceState>,
    pub displays: Published<displays::DisplayPolicyState>,
}

/// How much of every display is taken by bars and panels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkAreaState {
    pub available: bool,
    /// By the name of the display.
    pub monitors: BTreeMap<String, Insets>,
    pub error: Option<String>,
}

/// From each side, in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Insets {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// What the compositor is set to, as far as the shell follows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferenceState {
    pub available: bool,
    /// `None` until it was read once. It stays as it was while `available` is false.
    pub animations_enabled: Option<bool>,
    pub error: Option<String>,
}

pub(crate) const READ: MethodPolicy = MethodPolicy::new(
    ExecutionMode::Read,
    Sensitivity::SensitiveRead,
    "compositor",
);

/// Every display says its modes, and there can be saved profiles of 32 times 16 of them.
pub(crate) const MOST_DISPLAYS: u32 = 4 * 1024 * 1024;

/// As much as all its streams may say, so that it never says less than they do.
const SNAPSHOT: MethodPolicy = MethodPolicy {
    result_bytes: workspaces::WorkspacesChanged::MOST_EVENT as usize
        + WorkAreaChanged::MOST_EVENT as usize
        + PreferencesChanged::MOST_EVENT as usize
        + displays::DisplaysChanged::MOST_EVENT as usize,
    ..READ
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [CompositorDaemon];
    table: 14;
    methods {
        /// For who wants to look once. Who watches a stream gets its state from there.
        Snapshot {
            name: "compositor.snapshot", params: (), result: CompositorSnapshot,
            handler: snapshot, policy: SNAPSHOT, example: (),
            result_example: examples::snapshot(),
        }
    }
    streams {
        /// The daemon looks for it only while somebody watches, so the first state can be an old
        /// one or none.
        WorkAreaChanged {
            name: "workarea.changed", state: Published<WorkAreaState>,
            handler: work_area_changed, policy: StreamPolicy::DEFAULT,
            example: Published::example(examples::work_area()),
        }
        PreferencesChanged {
            name: "compositor.changed", state: Published<PreferenceState>,
            handler: preferences_changed, policy: StreamPolicy::DEFAULT,
            example: Published::example(examples::preferences()),
        }
    }
}
