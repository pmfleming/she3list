//! The displays: where they stand, which of them are on, and how the focus moves between them.
//! Where the daemon does not manage them it only tells their state, and refuses the rest with
//! [`NotChanged::NotManaged`].
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, api::StreamPolicy};

pub mod focus;
pub mod layout;
pub mod output;
pub mod profiles;

use super::{MOST_DISPLAYS, examples};
use crate::published::Published;
use layout::{Document, Preview, Setting, Token};
use output::Output;

// Also a file, so it is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayPolicy {
    /// Without the screen of the laptop while another display is there.
    pub prefer_external: bool,
}

impl Default for DisplayPolicy {
    fn default() -> Self {
        Self {
            prefer_external: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockingState {
    Applying,
    #[default]
    Settled,
    Failed,
}

/// The daemon keeps it with displays as the compositor says them, and makes the [`Output`]s
/// when it tells it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayPolicyState<O = Output> {
    pub available: bool,
    /// Of what is here now. A [`Preview`] of another one is refused.
    pub baseline: String,
    pub policy: DisplayPolicy,
    pub status: String,
    pub docking_state: DockingState,
    pub error: Option<String>,
    pub outputs: Vec<O>,
    pub layout: Document,
    pub focus: focus::State,
    /// The saved layout for the displays that are here now.
    pub configured_outputs: Vec<Setting>,
    pub profile_context: profiles::Context,
    /// Why this profile, or none.
    pub profile_reason: String,
    /// The displays here, by their name, with the name that the profile has for each.
    pub profile_bindings: BTreeMap<String, String>,
}

/// Why nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChanged {
    /// The displays of this computer are not this daemon's: it is switched off, or the old
    /// service for them still runs.
    NotManaged,
    /// The session of this user is not the one on the screen.
    NotActive,
    /// The compositor does not answer, or does not want it.
    NoCompositor,
    /// The computer goes to sleep, or did while this was going on.
    Sleep,
    /// The displays just change by themselves, because one came or went. Try again soon.
    Settling,
    /// A layout is being tried. Confirm it or go back first.
    OnTrial,
    /// This layout is not being tried any more.
    NoTrial,
    /// The displays or what is saved for them are no longer as the request says.
    Changed,
    /// The displays cannot stand like this.
    Impossible(Problem),
    /// The compositor took it and does not show it. What was there before comes back.
    NotShown,
    /// There is no profile of this name.
    NoProfile,
    /// A profile has this name, or there are 32.
    ProfileTaken,
}

/// What is wrong with a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// Not every display that is here has its place.
    Incomplete,
    /// No display would be on.
    AllOff,
    /// The display does not have this mode.
    Mode,
    /// The display or the compositor does not say that it can do this: a changing refresh rate,
    /// more colours, or another brightness.
    Advanced,
    /// Two displays would show the same place.
    Overlap,
    /// It mirrors a display that is off, that mirrors another one, or that is not here.
    Mirror,
    /// It stands beside a display that is off, that is not here, or that stands beside it.
    Beside,
    /// Two displays cannot be told apart. Use [`Setting::match_connector`].
    Ambiguous,
}

const POLICY: MethodPolicy = MethodPolicy {
    result_bytes: MOST_DISPLAYS as usize,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "displays")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::CompositorDaemon];
    table: 16;
    methods {
        SetPolicy {
            name: "displayPolicy.set", params: DisplayPolicy, result: DisplayPolicyState,
            refuses: NotChanged, handler: set_policy, policy: POLICY,
            example: DisplayPolicy::default(), result_example: examples::displays(),
        }
        /// The options to change. The rest stays.
        SetFocus {
            name: "displayFocus.set", params: focus::Values, result: DisplayPolicyState,
            refuses: NotChanged, handler: set_focus, policy: POLICY,
            example: [("misc:mouse_move_focuses_monitor".into(), focus::Value::Switch(false))].into(),
        }
        /// Back to what the compositor had.
        ResetFocus {
            name: "displayFocus.reset", params: (), result: DisplayPolicyState,
            refuses: NotChanged, handler: reset_focus, policy: POLICY, example: (),
        }
        EditProfiles {
            name: "displayProfiles.set", params: profiles::Request, result: DisplayPolicyState,
            refuses: NotChanged, handler: edit_profiles, policy: POLICY,
            example: profiles::Request::Capture { name: "Home".into() },
        }
        /// Shows a layout for 20 seconds. Without [`ConfirmLayout`] what was before comes back.
        PreviewLayout {
            name: "displayLayout.preview", params: Preview, result: DisplayPolicyState,
            refuses: NotChanged, handler: preview_layout, policy: POLICY,
            example: Preview {
                baseline: "baseline-desk".into(), outputs: vec![examples::setting()],
            },
        }
        ConfirmLayout {
            name: "displayLayout.confirm", params: Token, result: DisplayPolicyState,
            refuses: NotChanged, handler: confirm_layout, policy: POLICY,
            example: Token { id: "trial-desk".into() },
        }
        RevertLayout {
            name: "displayLayout.revert", params: Token, result: DisplayPolicyState,
            refuses: NotChanged, handler: revert_layout, policy: POLICY,
            example: Token { id: "trial-desk".into() },
        }
    }
    streams {
        DisplaysChanged {
            name: "display-policy.changed", state: Published<DisplayPolicyState>,
            handler: displays_changed,
            policy: StreamPolicy { event_bytes: MOST_DISPLAYS, ..StreamPolicy::DEFAULT },
            example: Published::example(examples::displays()),
        }
    }
}
