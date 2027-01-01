//! The notifications that are there now, and the cards that show them.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationActiveState {
    pub available: bool,
    pub revision: u64,
    pub notifications: Vec<ActiveNotification>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toast_decks: Vec<ToastDeck>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToastDeck {
    pub monitor: String,
    pub key: String,
    pub records: Vec<ActiveNotification>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveNotification {
    pub id: u32,
    #[serde(default)]
    pub identity_icon: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_actions: Vec<ContextAction>,
    /// Frozen reading placeholder for a replaced card; never actionable.
    #[serde(default, skip_serializing_if = "is_false")]
    pub interaction_blocked: bool,
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub hints: NotificationHints,
    pub created_unix_ms: u64,
    pub updated_unix_ms: u64,
    /// Protocol lifetime; None keeps the notification actionable in the center.
    pub expires_unix_ms: Option<u64>,
    #[serde(default = "default_toast_visible")]
    pub toast_visible: bool,
    #[serde(default)]
    pub dnd_bypass: bool,
    #[serde(default)]
    pub toast_expires_unix_ms: Option<u64>,
    pub group_key: String,
    #[serde(default)]
    pub source_monitor: String,
    #[serde(default)]
    pub snoozed_until_unix_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationAction {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationHints {
    pub urgency: u8,
    pub category: String,
    pub desktop_entry: String,
    pub image_path: String,
    pub sound_name: String,
    pub sound_file: String,
    pub resident: bool,
    pub transient: bool,
    pub suppress_sound: bool,
    pub image_data_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAction {
    pub key: String,
    pub label: String,
    pub icon: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn default_toast_visible() -> bool {
    true
}
