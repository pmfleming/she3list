//! `notification-daemon`: the notifications of the desktop, now and before.
//!
//! The daemon can also stand beside SwayNC. Then it only knows [`settings::NotificationState`],
//! and refuses all but [`TogglePanel`] and [`ToggleDnd`] with
//! [`crate::replies::ErrorCode::NativeNotificationsRequired`].
use serde::{Deserialize, Serialize};
use serde_json::json;

pub mod active;
pub mod center;
pub mod history;
pub mod settings;

use crate::NoParams;
use center::{CenterPage, CenterQuery, view};
use history::{HistoryNotification, HistoryPage, HistoryQuery, HistoryRequest, Position};
use settings::{AppPolicy, NotificationState, SettingsPatch};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DndRequest {
    pub enabled: bool,
    #[serde(default)]
    pub until_unix_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRequest {
    pub app_key: String,
    pub policy: AppPolicy,
}

/// How long to be quiet while the screen is shared.
pub use sharing_request::Request as SharingRequest;

// Refusals name this type.
mod sharing_request {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        /// Of [`super::settings::Sharing`]; another one is refused.
        pub generation: u64,
        /// 15, 60, or 0 for until sharing ends.
        pub minutes: u16,
    }
}

/// The pointer is on the cards of a monitor, so they stay. It holds for three seconds.
pub use reading_request::Request as ReadingRequest;

// Refusals name this type.
mod reading_request {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        pub monitor: String,
        pub reading: bool,
    }
}

/// One of the actions that the daemon found in the text. The times say which version of
/// the notification the user saw; another one is refused.
pub use context_action_request::Request as ContextActionRequest;

// Refusals name this type.
mod context_action_request {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Request {
        pub id: u32,
        pub created_unix_ms: u64,
        pub updated_unix_ms: u64,
        pub key: String,
    }
}

/// All notifications, those of one app, or one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteScope {
    pub app_key: Option<String>,
    pub selected: Option<Position>,
}

/// What would be deleted. Its token is needed to do it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteConfirmation {
    pub token: String,
    pub count: usize,
    pub app_key: Option<String>,
    pub selected: Option<Position>,
    pub expires_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteRequest {
    pub token: String,
    #[serde(default)]
    pub cancel: bool,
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
    pub group_key: String,
}

/// One of the actions that the sender gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    pub id: u32,
    pub action_key: String,
    pub activation_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequest {
    pub id: u32,
    pub text: String,
}

/// What was done, the answer to most methods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case")]
pub enum Operation {
    TogglePanel,
    ToggleDnd { enabled: bool },
    Dismiss { id: u32 },
    Clear { closed: usize },
    ClearGroup { group_key: String, closed: usize },
    Snooze { id: u32, until_unix_ms: u64 },
    InvokeAction { id: u32, action_key: String },
    Reply { id: u32 },
}

/// The answer to [`Delete`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Deletion {
    /// The token is of no use any more.
    Cancelled {
        cancelled: bool,
    },
    Deleted {
        deleted: usize,
    },
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Operation(Operation),
    Notifications {
        notifications: NotificationState,
    },
    DeleteConfirmation {
        delete_confirmation: DeleteConfirmation,
    },
    Deletion(Deletion),
    Reading {
        reading: bool,
    },
    Copied {
        copied: bool,
    },
    Center {
        notification_center: CenterPage,
    },
    Page {
        notification_page: HistoryPage,
    },
    List {
        notification_history: Vec<HistoryNotification>,
    },
}

fn state(notifications: NotificationState) -> Reply {
    Reply::Notifications { notifications }
}

const EXAMPLE_APP: &str = "desktop:org.signal.Signal";
const EXAMPLE_TIME: u64 = 1_768_467_500_000;

shelllist_daemon_core::declare_api! {
    daemons: [crate::NotificationDaemon];
    reply: Reply;
    TogglePanel {
        name: "notifications.togglePanel", params: NoParams, result: Operation, handler: toggle_panel,
        reply: Reply::Operation, whole_body: true, example: NoParams,
        registry: json!({"params": {}, "result": "operation"}),
    }
    ToggleDnd {
        name: "notifications.toggleDnd", params: NoParams, result: Operation, handler: toggle_dnd,
        reply: Reply::Operation, whole_body: true, example: NoParams,
        registry: json!({"params": {}, "result": "operation"}),
    }
    SetDnd {
        name: "notifications.setDnd", params: DndRequest, result: NotificationState, handler: set_dnd,
        reply: state, response_key: "notifications",
        example: DndRequest { enabled: true, until_unix_ms: Some(EXAMPLE_TIME) },
        registry: json!({
            "params": {"enabled": true, "until_unix_ms": EXAMPLE_TIME},
            "result": "notifications",
        }),
    }
    SetAppPolicy {
        name: "notifications.setAppPolicy", params: PolicyRequest, result: NotificationState, handler: set_app_policy,
        reply: state, response_key: "notifications",
        example: PolicyRequest {
            app_key: EXAMPLE_APP.into(),
            policy: AppPolicy { silent: true, ..AppPolicy::default() },
        },
        registry: json!({
            "params": {
                "app_key": EXAMPLE_APP,
                "policy": {
                    "silent": true, "until_unix_ms": null, "group_similar": true, "bypass_dnd": false,
                },
            },
            "result": "notifications",
        }),
    }
    PrepareDelete {
        name: "notifications.prepareDelete", params: DeleteScope, result: DeleteConfirmation, handler: prepare_delete,
        reply: |delete_confirmation| Reply::DeleteConfirmation { delete_confirmation },
        response_key: "delete_confirmation",
        example: DeleteScope { app_key: Some(EXAMPLE_APP.into()), selected: None },
        registry: json!({
            "params": {"app_key": EXAMPLE_APP, "selected": null},
            "result": "delete_confirmation",
        }),
    }
    Delete {
        name: "notifications.delete", params: DeleteRequest, result: Deletion, handler: delete,
        reply: Reply::Deletion, whole_body: true,
        example: DeleteRequest { token: "confirmation-token".into(), cancel: false },
        registry: json!({
            "params": {"token": "confirmation-token", "cancel": false},
            "result": "deleted",
        }),
    }
    // Without search and without a limit to its size. Use `QueryHistory`.
    List {
        name: "notifications.list", params: HistoryRequest, result: Vec<HistoryNotification>, handler: list,
        reply: |notification_history| Reply::List { notification_history },
        response_key: "notification_history",
        example: HistoryRequest { before_history_id: None, limit: 50 },
        registry: json!({
            "params": {"before_history_id": null, "limit": 50},
            "result": "notification_history",
        }),
    }
    QueryCenter {
        name: "notifications.queryCenter", params: CenterQuery, result: CenterPage, handler: query_center,
        reply: |notification_center| Reply::Center { notification_center },
        response_key: "notification_center", example: CenterQuery::new(view::APPS),
        registry: json!({
            "params": {
                "view": "apps", "query": "", "offset": 0, "epoch": null, "revision": null,
                "app_anchor": null, "app_key": null, "page": 1, "page_anchor": null, "selected": null,
                "group_key": null, "period_groups": false, "period_day": null,
            },
            "result": "notification_center",
        }),
    }
    QueryHistory {
        name: "notifications.queryHistory", params: HistoryQuery, result: HistoryPage, handler: query_history,
        reply: |notification_page| Reply::Page { notification_page }, response_key: "notification_page",
        example: HistoryQuery { query: String::new(), cursor: None, anchor: None, limit: 50 },
        registry: json!({
            "params": {"query": "", "cursor": null, "anchor": null, "limit": 50},
            "result": "notification_page",
        }),
    }
    Dismiss {
        name: "notifications.dismiss", params: NotificationRequest, result: Operation, handler: dismiss,
        reply: Reply::Operation, whole_body: true, example: NotificationRequest { id: 1 },
        registry: json!({"params": {"id": 1}, "result": "operation"}),
    }
    SnoozeSharing {
        name: "notifications.snoozeSharing", params: SharingRequest, result: NotificationState, handler: snooze_sharing,
        reply: state, response_key: "notifications",
        example: SharingRequest { generation: 1, minutes: 15 },
        registry: json!({
            "params": {"generation": 1, "minutes": 15},
            "result": "notifications (0 minutes means until sharing ends)",
        }),
    }
    ContextAction {
        name: "notifications.contextAction", params: ContextActionRequest, result: bool, handler: context_action,
        reply: |copied| Reply::Copied { copied }, response_key: "copied",
        example: ContextActionRequest {
            id: 1, created_unix_ms: 1, updated_unix_ms: 1, key: "copy-code".into(),
        },
        registry: json!({
            "params": {"id": 1, "created_unix_ms": 1, "updated_unix_ms": 1, "key": "copy-code"},
            "result": "copied (true only after clipboard ownership acknowledgement)",
        }),
    }
    // Changes what is given, and leaves the others.
    SetSettings {
        name: "notifications.setSettings", params: SettingsPatch, result: NotificationState, handler: set_settings,
        reply: state, response_key: "notifications",
        example: SettingsPatch {
            countdown: Some(true), code_expiry_seconds: Some(0), history_days: Some(30),
        },
        registry: json!({
            "params": {"countdown": true, "code_expiry_seconds": 0, "history_days": 30},
            "result": "notifications (optional field patch; persisted before acknowledgement)",
        }),
    }
    SetReading {
        name: "notifications.setReading", params: ReadingRequest, result: bool, handler: set_reading,
        reply: |reading| Reply::Reading { reading }, response_key: "reading",
        example: ReadingRequest { monitor: "DP-1".into(), reading: true },
        registry: json!({
            "params": {"monitor": "DP-1", "reading": true},
            "result": "reading (renewable 3-second lease)",
        }),
    }
    Clear {
        name: "notifications.clear", params: NoParams, result: Operation, handler: clear,
        reply: Reply::Operation, whole_body: true, example: NoParams,
        registry: json!({"params": {}, "result": "operation"}),
    }
    ClearGroup {
        name: "notifications.clearGroup", params: GroupRequest, result: Operation, handler: clear_group,
        reply: Reply::Operation, whole_body: true, example: GroupRequest { group_key: "calendar".into() },
        registry: json!({"params": {"group_key": "calendar"}, "result": "operation"}),
    }
    Snooze {
        name: "notifications.snooze", params: SnoozeRequest, result: Operation, handler: snooze,
        reply: Reply::Operation, whole_body: true,
        example: SnoozeRequest { id: 1, until_unix_ms: EXAMPLE_TIME },
        registry: json!({"params": {"id": 1, "until_unix_ms": EXAMPLE_TIME}, "result": "operation"}),
    }
    InvokeAction {
        name: "notifications.invokeAction", params: ActionRequest, result: Operation, handler: invoke_action,
        reply: Reply::Operation, whole_body: true,
        example: ActionRequest { id: 1, action_key: "default".into(), activation_token: None },
        registry: json!({
            "params": {"id": 1, "action_key": "default", "activation_token": null},
            "result": "operation",
        }),
    }
    // For a notification with the action `inline-reply`.
    SendReply {
        name: "notifications.reply", params: ReplyRequest, result: Operation, handler: reply,
        reply: Reply::Operation, whole_body: true,
        example: ReplyRequest { id: 1, text: "Reply".into() },
        registry: json!({"params": {"id": 1, "text": "Reply"}, "result": "operation"}),
    }
}
