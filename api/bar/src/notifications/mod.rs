//! `notification-daemon`: the notifications of the desktop, now and before. Each subject has a
//! table of its own, and here is what they have in common.
//!
//! The daemon can also stand beside SwayNC, which then shows the notifications and keeps them. In
//! that case it only knows the [`settings::NotificationState`] of that program, and all but
//! [`Snapshot`], [`TogglePanel`], [`settings::ToggleDnd`] and [`NotifyUpdate`] are refused with
//! `External`.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Daemon, Watch},
    socket::{Never, Opening},
};

pub mod active;
pub mod center;
pub mod examples;
pub mod history;
pub mod settings;

use crate::published::Published;
use active::{Incoming, NotificationActiveState};
use settings::NotificationState;

/// `notification-daemon` as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct NotificationDaemon;

impl Daemon for NotificationDaemon {
    const OPENING: Opening = crate::OPENING;
    const SOCKET: &'static str = "notification-daemon";
}

/// The state of every stream, read at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotificationSnapshot {
    pub notifications: Published<NotificationState>,
    pub active: Published<NotificationActiveState>,
}

/// A notification about an update of the system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateNotice {
    /// Its name, which the daemon keeps. The same once more shows nothing.
    pub key: String,
    /// The update that its action `default` opens. Without one the action opens all of them.
    pub run_id: Option<String>,
    pub notification: Incoming,
}

/// Why a notification about an update was not taken. Send it again later, with the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotTaken {
    /// The history is not open, and so nobody would know that it was shown.
    /// [`NotificationState::error`] says why.
    Unavailable,
}

const READ: MethodPolicy = MethodPolicy::new(
    ExecutionMode::Read,
    Sensitivity::SensitiveRead,
    "notifications",
);
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "notifications");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [NotificationDaemon];
    table: 9;
    methods {
        /// For who wants to look once. Who watches a stream gets its state from there.
        Snapshot {
            name: "notifications.snapshot", params: (), result: NotificationSnapshot,
            handler: snapshot, policy: SNAPSHOT, example: (),
            result_example: examples::snapshot(),
        }
        /// Shows the panel of SwayNC, or hides it. Alone the daemon has none and does nothing.
        TogglePanel {
            name: "notifications.togglePanel", params: (), result: (), refuses: Never,
            handler: toggle_panel, policy: EFFECT, example: (),
        }
        /// Shows a notification about an update, once for each name. It is answered when the
        /// name is on the disk. Beside SwayNC the daemon keeps no names, and the notification
        /// has no actions there.
        NotifyUpdate {
            name: "notifications.notifyUpdate", params: UpdateNotice, result: (),
            refuses: NotTaken, handler: notify_update, policy: EFFECT,
            example: UpdateNotice {
                key: "updates:run:example".into(), run_id: None,
                notification: examples::incoming(),
            },
        }
    }
}

/// 200 notifications of the largest size, and each of them once more in a stack of popups.
pub(crate) const MOST_ACTIVE: u32 = 64 * 1024 * 1024;

/// As much as all its streams may say, so that it never says less than they do.
const SNAPSHOT: MethodPolicy = MethodPolicy {
    result_bytes: active::NotificationActiveChanged::MOST_EVENT as usize
        + settings::NotificationsChanged::MOST_EVENT as usize,
    ..READ
};
