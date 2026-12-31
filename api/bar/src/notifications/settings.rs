//! How many there are, and when they are quiet.
//!
//! [`Settings`] and [`AppPolicy`] are closed, because they are also parameters and saved.
//! They cannot get a field without a new version.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationState {
    pub available: bool,
    pub count: u32,
    pub dnd: bool,
    pub dnd_until_unix_ms: Option<u64>,
    pub inhibited: bool,
    pub text: String,
    pub tooltip: String,
    pub alt: String,
    pub class_name: String,
    pub backend: String,
    pub history_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<Sharing>,
    #[serde(default)]
    pub app_policies: BTreeMap<String, AppPolicy>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub countdown: bool,
    /// Zero means no automatic clearing. Code copies still bypass history.
    pub code_expiry_seconds: u16,
    pub history_days: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            countdown: true,
            code_expiry_seconds: 0,
            history_days: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppPolicy {
    pub silent: bool,
    pub until_unix_ms: Option<u64>,
    pub group_similar: bool,
    pub bypass_dnd: bool,
}

impl Default for AppPolicy {
    fn default() -> Self {
        Self {
            silent: false,
            until_unix_ms: None,
            group_similar: true,
            bypass_dnd: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sharing {
    pub available: bool,
    pub active: bool,
    pub prompt: bool,
    pub generation: u64,
    pub until_unix_ms: Option<u64>,
    pub until_sharing_ends: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    pub countdown: Option<bool>,
    pub code_expiry_seconds: Option<u16>,
    pub history_days: Option<u8>,
}
