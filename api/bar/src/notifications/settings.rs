//! How many there are, and when they are quiet.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{EFFECT, examples};
use crate::published::Published;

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
    /// `native`, or `swaync` when that program has them.
    pub backend: String,
    pub history_revision: u64,
    /// This and what follows is only known of the daemon's own notifications.
    pub settings: Option<Settings>,
    pub sharing: Option<Sharing>,
    /// By the key of the app.
    pub app_policies: BTreeMap<String, AppPolicy>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct AppPolicy {
    pub silent: bool,
    /// At most seven days from now.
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

/// Changes what is given, and leaves the others.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsPatch {
    pub countdown: Option<bool>,
    /// 0 for never, or from 10 to 300.
    pub code_expiry_seconds: Option<u16>,
    /// From 1 to 30.
    pub history_days: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DndRequest {
    pub enabled: bool,
    pub until_unix_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRequest {
    pub app_key: String,
    pub policy: AppPolicy,
}

/// How long to be quiet while the screen is shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pause {
    QuarterHour,
    Hour,
    /// Until the screen is not shared any more.
    WhileSharing,
}

impl Pause {
    /// `None` where no time is set.
    pub const fn minutes(self) -> Option<u16> {
        match self {
            Self::QuarterHour => Some(15),
            Self::Hour => Some(60),
            Self::WhileSharing => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharingRequest {
    /// Of [`Sharing`]; another one is refused.
    pub generation: u64,
    pub pause: Pause,
}

/// The pointer is on the cards of a monitor, so they stay. It holds for three seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingRequest {
    pub monitor: String,
    pub reading: bool,
}

/// Why a setting is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSet {
    /// Another program shows the notifications, and has settings of its own.
    External,
    /// The screen is not shared any more, or this is another time.
    NotSharing,
    /// No monitor has this name.
    NoMonitor,
    /// 256 apps have a policy.
    TooMany,
}

fn example_policy() -> PolicyRequest {
    PolicyRequest {
        app_key: "desktop:org.signal.Signal".into(),
        policy: AppPolicy {
            silent: true,
            ..AppPolicy::default()
        },
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::NotificationDaemon];
    table: 11;
    methods {
        /// Whether they are quiet now. SwayNC does not say it: then it is `None`.
        ToggleDnd {
            name: "notifications.toggleDnd", params: (), result: Option<bool>,
            handler: toggle_dnd, policy: EFFECT, example: (), result_example: Some(true),
        }
        SetDnd {
            name: "notifications.setDnd", params: DndRequest, result: NotificationState,
            refuses: NotSet, handler: set_dnd, policy: EFFECT,
            example: DndRequest { enabled: true, until_unix_ms: Some(1_768_467_500_000) },
            result_example: examples::notifications(),
        }
        /// Saved before it is answered, as are the settings.
        SetAppPolicy {
            name: "notifications.setAppPolicy", params: PolicyRequest,
            result: NotificationState, refuses: NotSet, handler: set_app_policy, policy: EFFECT,
            example: example_policy(),
        }
        SetSettings {
            name: "notifications.setSettings", params: SettingsPatch, result: NotificationState,
            refuses: NotSet, handler: set_settings, policy: EFFECT,
            example: SettingsPatch {
                countdown: Some(true), code_expiry_seconds: Some(0), history_days: Some(30),
            },
        }
        SnoozeSharing {
            name: "notifications.snoozeSharing", params: SharingRequest,
            result: NotificationState, refuses: NotSet, handler: snooze_sharing, policy: EFFECT,
            example: SharingRequest { generation: 1, pause: Pause::QuarterHour },
        }
        SetReading {
            name: "notifications.setReading", params: ReadingRequest, result: (),
            refuses: NotSet, handler: set_reading, policy: EFFECT,
            example: ReadingRequest { monitor: "DP-1".into(), reading: true },
        }
    }
    streams {
        NotificationsChanged {
            name: "notifications.changed", state: Published<NotificationState>,
            handler: notifications_changed,
            example: Published::example(examples::notifications()),
        }
    }
}
