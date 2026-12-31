//! `compositor-daemon`: the displays, where they stand, and how the focus moves between them.
//!
//! Where the daemon does not manage the displays, it refuses all of this, and all but
//! [`SetPolicy`] before it looks at the parameters.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

mod draft;
pub mod focus;
pub mod layout;
pub mod output;
pub mod profiles;

use crate::stream::DISPLAY_POLICY;
use focus::{Empty, Patch};
use layout::{Document, Preview, Setting, Token};
use output::Output;

/// Also a file, so it is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayPolicy {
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

/// The daemon keeps it with [`output::Observed`] in it, and makes the [`Output`]s when it
/// sends it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayPolicyState<O = Output> {
    pub available: bool,
    #[serde(default)]
    pub baseline: String,
    pub policy: DisplayPolicy,
    pub status: String,
    #[serde(default)]
    pub docking_state: DockingState,
    pub error: Option<String>,
    pub outputs: Vec<O>,
    pub layout: Document,
    #[serde(default)]
    pub focus: focus::State,
    #[serde(default)]
    pub configured_outputs: Vec<Setting>,
    #[serde(default)]
    pub profile_context: profiles::Context,
    #[serde(default)]
    pub profile_reason: String,
    #[serde(default)]
    pub profile_bindings: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
pub struct Reply {
    display_policy: DisplayPolicyState,
}

fn reply(display_policy: DisplayPolicyState) -> Reply {
    Reply { display_policy }
}

fn token() -> Token {
    Token {
        id: "preview-id".into(),
    }
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::CompositorDaemon];
    reply: Reply;
    EditProfiles {
        name: "displayProfiles.set", params: profiles::Request, result: DisplayPolicyState, handler: edit_profiles,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY,
        example: profiles::Request::Capture { name: "Home".into() },
        registry: json!({"params": {"operation": "capture", "name": "Home"}, "result": "display_policy"}),
    }
    SetPolicy {
        name: "displayPolicy.set", params: DisplayPolicy, result: DisplayPolicyState, handler: set_policy,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY,
        example: DisplayPolicy::default(),
        registry: json!({"params": {"prefer_external": true}, "result": "display_policy"}),
    }
    SetFocus {
        name: "displayFocus.set", params: Patch, result: DisplayPolicyState, handler: set_focus,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY,
        example: Patch {
            values: BTreeMap::from([("misc:mouse_move_focuses_monitor".into(), json!(false))]),
        },
        registry: json!({
            "params": {"values": {"misc:mouse_move_focuses_monitor": false}},
            "result": "display_policy",
        }),
    }
    ResetFocus {
        name: "displayFocus.reset", params: Empty, result: DisplayPolicyState, handler: reset_focus,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY, example: Empty {},
        registry: json!({"params": {}, "result": "display_policy"}),
    }
    // Shows a layout for a short time.
    PreviewLayout {
        name: "displayLayout.preview", params: Preview, result: DisplayPolicyState, handler: preview_layout,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY,
        example: Preview {
            baseline: "snapshot-baseline-token".into(),
            outputs: vec![Setting {
                name: "eDP-1".into(),
                mode: "1920x1200@60".into(),
                x: 0,
                y: 0,
                scale: 1.25,
                transform: 0,
                enabled: true,
                mirror_of: String::new(),
                identity: None,
                relative: None,
                match_connector: false,
                advanced: Default::default(),
            }],
        },
        registry: json!({
            "params": {
                "baseline": "snapshot-baseline-token",
                "outputs": [{
                    "name": "eDP-1", "mode": "1920x1200@60", "x": 0, "y": 0, "scale": 1.25,
                    "transform": 0, "enabled": true, "mirror_of": "",
                }],
            },
            "result": "display_policy",
        }),
    }
    ConfirmLayout {
        name: "displayLayout.confirm", params: Token, result: DisplayPolicyState, handler: confirm_layout,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY, example: token(),
        registry: json!({"params": {"id": "preview-id"}, "result": "display_policy"}),
    }
    RevertLayout {
        name: "displayLayout.revert", params: Token, result: DisplayPolicyState, handler: revert_layout,
        reply: reply, response_key: "display_policy", stream: DISPLAY_POLICY, example: token(),
        registry: json!({"params": {"id": "preview-id"}, "result": "display_policy"}),
    }
}
