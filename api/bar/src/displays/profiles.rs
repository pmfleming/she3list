//! Layouts with a name, chosen by the user or by what is connected.
//!
//! Closed like [`super::layout`], for the same reason.
use serde::{Deserialize, Serialize};

use super::layout::Layout;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub items: Vec<Profile>,
    pub automatic: bool,
    pub active: Option<String>,
    pub fallback: Option<String>,
    pub revision: u64,
    /// What automatic switching failed at. It tries again after another context or an edit.
    pub attempted: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Chosen by itself when every display in `required` is there and the rest is as it says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub layout: Layout,
    pub required: Vec<String>,
    pub priority: i16,
    pub plugged: Option<bool>,
    pub lid_closed: Option<bool>,
}

/// What the choice depends on, besides the displays. `None` when it is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub plugged: Option<bool>,
    pub lid_closed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    Capture {
        name: String,
    },
    Update {
        name: String,
        renamed: String,
        required: Vec<String>,
        priority: i16,
        plugged: Option<bool>,
        lid_closed: Option<bool>,
    },
    Remove {
        name: String,
    },
    Automatic {
        enabled: bool,
    },
    Fallback {
        name: Option<String>,
    },
    Preview {
        name: String,
    },
}
