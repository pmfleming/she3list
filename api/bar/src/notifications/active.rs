//! The notifications that are there now, and the cards that show them.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::api::StreamPolicy;

use super::{EFFECT, MOST_ACTIVE, examples};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationActiveState {
    pub available: bool,
    pub revision: u64,
    /// Without those that are snoozed.
    pub notifications: Vec<ActiveNotification>,
    /// The popups, at most three stacks for a monitor.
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
    pub identity_icon: String,
    /// What the daemon found in the text.
    pub context_actions: Vec<ContextAction>,
    /// Frozen reading placeholder for a replaced card; never actionable.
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
    pub toast_visible: bool,
    pub dnd_bypass: bool,
    pub toast_expires_unix_ms: Option<u64>,
    pub group_key: String,
    pub source_monitor: String,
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

/// A notification as the program that sends it makes it, 128 KiB at most.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub hints: NotificationHints,
    /// In milliseconds. With 0 it stays, and with less the daemon decides.
    pub expire_timeout: i32,
}

/// One of the actions that the daemon found in the text. The times say which version of
/// the notification the user saw; another one is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextActionRequest {
    pub id: u32,
    pub created_unix_ms: u64,
    pub updated_unix_ms: u64,
    /// [`ContextAction::key`], or `focus` for the window of the sender.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRequest {
    pub id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnoozeRequest {
    pub id: u32,
    pub until_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRequest {
    /// [`ActiveNotification::group_key`].
    pub group_key: String,
}

/// One of the actions that the sender gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    pub id: u32,
    pub action_key: String,
    /// With which the window of the sender may come to the front.
    pub activation_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequest {
    pub id: u32,
    /// At most 4096 bytes.
    pub text: String,
}

/// Why nothing was done with a notification. Its sender heard nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotHandled {
    /// Another program shows the notifications.
    External,
    /// It is not there any more.
    NotFound,
    /// It is another one than the user saw, because its sender replaced it.
    Changed,
    /// It has no such action.
    NoAction,
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::NotificationDaemon];
    table: 10;
    methods {
        Dismiss {
            name: "notifications.dismiss", params: NotificationRequest, result: (),
            refuses: NotHandled, handler: dismiss, policy: EFFECT,
            example: NotificationRequest { id: 1 },
        }
        /// Dismisses all of them. The answer is how many there were.
        Clear {
            name: "notifications.clear", params: (), result: u32, refuses: NotHandled,
            handler: clear, policy: EFFECT, example: (), result_example: 2,
        }
        /// The same, of one group.
        ClearGroup {
            name: "notifications.clearGroup", params: GroupRequest, result: u32,
            refuses: NotHandled, handler: clear_group, policy: EFFECT,
            example: GroupRequest { group_key: "calendar".into() }, result_example: 2,
        }
        Snooze {
            name: "notifications.snooze", params: SnoozeRequest, result: (),
            refuses: NotHandled, handler: snooze, policy: EFFECT,
            example: SnoozeRequest { id: 1, until_unix_ms: 1_768_467_500_000 },
        }
        /// Tells the sender that the user chose this. Then the notification is gone, unless it
        /// is `resident`.
        InvokeAction {
            name: "notifications.invokeAction", params: ActionRequest, result: (),
            refuses: NotHandled, handler: invoke_action, policy: EFFECT,
            example: ActionRequest {
                id: 1, action_key: "default".into(), activation_token: None,
            },
        }
        /// For a notification with the action `inline-reply`.
        SendReply {
            name: "notifications.reply", params: ReplyRequest, result: (), refuses: NotHandled,
            handler: reply, policy: EFFECT, example: ReplyRequest { id: 1, text: "Reply".into() },
        }
        /// Whether something was copied, which is said only when the clipboard has it.
        RunContextAction {
            name: "notifications.contextAction", params: ContextActionRequest, result: bool,
            refuses: NotHandled, handler: context_action, policy: EFFECT,
            example: ContextActionRequest {
                id: 1, created_unix_ms: 1, updated_unix_ms: 1, key: "copy-code".into(),
            },
            result_example: true,
        }
    }
    streams {
        /// All of them, so who is slow gets the newest state and has missed nothing that counts.
        NotificationActiveChanged {
            name: "notifications.active.changed", state: Published<NotificationActiveState>,
            handler: notification_active_changed,
            policy: StreamPolicy { event_bytes: MOST_ACTIVE, ..StreamPolicy::DEFAULT },
            example: Published::example(examples::active()),
        }
    }
}
