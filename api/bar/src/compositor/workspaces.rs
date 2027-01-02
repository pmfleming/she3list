//! The workspaces of every display, and those that are only there for a while: who launches a
//! program can have one made for its window.
//!
//! [`Create`], [`Lease`], [`Placement`] and what is in them belong to the core, beside
//! [`LaunchTarget`](shelllist_daemon_core::workspace_wire::LaunchTarget) of the daemon that
//! launches.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
pub use shelllist_daemon_core::workspace_wire::{
    Close, Context, Create, Lease, Lookup, Placement, Purpose, WindowIdentity,
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

use super::examples;
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceState {
    /// How the bar shows them.
    pub strip: Strip,
    pub available: bool,
    pub focused_monitor: Option<String>,
    pub active_window: Option<ActiveWindow>,
    pub monitors: Vec<MonitorState>,
    /// The special ones are not among them.
    pub workspaces: Vec<Workspace>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveWindow {
    pub address: String,
    pub title: String,
    pub class_name: String,
    pub initial_class: String,
    /// `None` on a workspace that has only a name.
    pub workspace_id: Option<i64>,
    pub workspace_address: Option<String>,
    pub fullscreen: bool,
    pub floating: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorState {
    pub id: i64,
    pub name: String,
    pub focused: bool,
    pub active_workspace_id: Option<i64>,
    pub active_workspace_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// `None` when it has only a name.
    pub id: Option<i64>,
    pub address: Option<String>,
    pub name: String,
    pub monitor: String,
    pub windows: u32,
    pub urgent: bool,
    pub fullscreen: bool,
    pub last_window_title: String,
}

/// The workspaces with a number: the first five of every display, whether they are there or
/// not, and those that were made for a while.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strip {
    /// Of the compositor. [`Context::session`] is the same.
    pub session: String,
    /// Whether one can be made for a while.
    pub available: bool,
    /// By the name of the display.
    pub monitors: BTreeMap<String, Vec<Item>>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub label: String,
    pub icon: String,
    /// Empty for the first five, which have a name.
    pub number: String,
    pub temporary: bool,
    pub divider_before: bool,
    pub active: bool,
    pub occupied: bool,
    pub urgent: bool,
    pub accessible_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusRequest {
    pub workspace_id: i64,
    /// Brings it to the display that has the focus, instead of going to where it is.
    pub on_current_monitor: bool,
}

/// What a key of the keyboard does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub step: Step,
    /// Without one, the display that has the focus.
    pub monitor: Option<String>,
    /// The name of the request. The same once more is not done again, and has the same answer.
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    /// Makes a workspace and goes there. It stays until it is closed.
    Create,
    /// Closes the windows of the workspace that is shown.
    Close,
    Next,
    Previous,
    Focus(Which),
    /// Takes the active window along.
    Move(Which),
}

/// A workspace of the same display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Which {
    Id(i64),
    /// In [`Strip::monitors`], from 1.
    Position(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Done {
    Created(Box<Reservation>),
    Closing(CloseRecord),
    Focused { workspace_id: i64 },
    Moved { workspace_id: i64 },
}

/// A workspace that somebody has for a window to come, and what became of it.
// Also in the journal of the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub request: Create,
    pub lease: Lease,
    /// Which start of the daemon gave it. Another one places nothing for it any more.
    pub writer: String,
    pub released: bool,
    pub placed: bool,
    pub placement: Option<Placement>,
    pub status: ReservationStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReservationStatus {
    Reserved,
    /// It is shown. So ends a [`Purpose::LandingPad`].
    Focused,
    Placing,
    Placed,
    Released,
    /// The compositor was asked, and did not say that it is so. Do not do it again.
    Unknown,
}

/// The windows that were asked to close, and what became of them.
// Also in the journal of the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseRecord {
    pub request: Close,
    pub targets: Vec<Target>,
    pub status: CloseStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub window: WindowIdentity,
    /// The daemon knows the window by it, if the compositor gives its address to another one.
    pub token: String,
    pub attempted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloseStatus {
    Dispatching,
    /// All were asked. A program may still ask the user something.
    Waiting,
    Closed,
    StillOpen,
    Unknown,
}

impl CloseStatus {
    #[must_use]
    pub const fn is_over(self) -> bool {
        !matches!(self, Self::Dispatching | Self::Waiting)
    }
}

/// What the daemon remembers of a request, for ten minutes after it was over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recorded {
    Reservation(Box<Reservation>),
    Close(CloseRecord),
}

/// Where the user is now, for a request that is made from there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Here {
    pub context: Context,
    /// A name that nobody has used.
    pub request_id: String,
}

/// Why nothing was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotDone {
    /// Workspaces that are there for a while are switched off on this computer.
    SwitchedOff,
    /// The compositor does not answer, or does not want it.
    NoCompositor,
    /// It is no longer as [`Context`], [`Lease`] or [`WindowIdentity`] say.
    Changed,
    /// This display is not there, has no such workspace, or shows one without a number.
    NoWorkspace,
    /// The windows of this workspace are being closed.
    Closing,
    /// There is no request of this name, or it was too long ago.
    NoRequest,
    /// Another request has this name.
    NameTaken,
    /// The lease was given back, or another start of the daemon gave it.
    Released,
    /// The window of this lease was placed or tried before, in another way.
    Placed,
}

const fn policy(mode: ExecutionMode, sensitivity: Sensitivity) -> MethodPolicy {
    MethodPolicy {
        max_in_flight: 4,
        request_bytes: 16 * 1024,
        ..MethodPolicy::new(mode, sensitivity, "workspaces")
    }
}
const READ: MethodPolicy = policy(ExecutionMode::Read, Sensitivity::SensitiveRead);
const EFFECT: MethodPolicy = policy(ExecutionMode::Effect, Sensitivity::Effect);

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::CompositorDaemon];
    table: 15;
    methods {
        /// Goes to a workspace, and makes it when it is not there.
        Focus {
            name: "workspace.focus", params: FocusRequest, result: (), refuses: NotDone,
            handler: focus, policy: EFFECT,
            example: FocusRequest { workspace_id: 2, on_current_monitor: false },
        }
        Run {
            name: "workspace.command", params: Command, result: Done, refuses: NotDone,
            handler: run, policy: EFFECT,
            example: Command {
                step: Step::Focus(Which::Position(2)), monitor: None,
                request_id: Some("press-1".into()),
            },
            result_example: Done::Focused { workspace_id: 2 },
        }
        /// Without a display, of the one that has the focus.
        ReadContext {
            name: "workspace.context", params: Option<String>, result: Here, refuses: NotDone,
            handler: context, policy: READ, example: Some("eDP-1".into()),
            result_example: Here { context: examples::context(), request_id: "launch-1".into() },
        }
        /// A [`Purpose::Launch`] reserves a workspace until [`ReleaseLease`]. A
        /// [`Purpose::LandingPad`] is made for the user, who goes there now.
        CreateWorkspace {
            name: "workspace.create", params: Create, result: Reservation, refuses: NotDone,
            handler: create, policy: EFFECT, example: examples::create(),
            result_example: examples::reservation(),
        }
        /// Asks every window of a workspace to close, and answers before they did.
        /// [`ReadOperation`] says what became of it.
        CloseWorkspace {
            name: "workspace.close", params: Close, result: CloseRecord, refuses: NotDone,
            handler: close, policy: EFFECT, example: examples::close(),
            result_example: examples::close_record(),
        }
        /// Brings the window of a launch to its workspace. The same once more does nothing.
        Place {
            name: "workspace.placement.apply", params: Placement, result: (), refuses: NotDone,
            handler: place, policy: EFFECT, example: examples::placement(),
        }
        ReleaseLease {
            name: "workspace.lease.release", params: Lease, result: (), refuses: NotDone,
            handler: release, policy: EFFECT, example: examples::lease(),
        }
        ReadOperation {
            name: "workspace.operation.get", params: Lookup, result: Recorded,
            refuses: NotDone, handler: operation, policy: READ,
            example: Lookup { session: "session-1".into(), request_id: "launch-1".into() },
            result_example: Recorded::Close(examples::close_record()),
        }
    }
    streams {
        WorkspacesChanged {
            name: "workspaces.changed", state: Published<WorkspaceState>,
            handler: workspaces_changed, example: Published::example(examples::workspaces()),
        }
    }
}
