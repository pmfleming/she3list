//! Pages of the notifications of the past and of now, newest first, and their deletion.
use serde::{Deserialize, Serialize};

use super::{EFFECT, READ, active::ActiveNotification, examples};

/// All of them that have this text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryQuery {
    /// At most 1024 bytes.
    pub query: String,
    /// [`HistoryPage::next_cursor`], to go on after it.
    pub cursor: Option<Cursor>,
    /// Oldest visible result to preserve across an authoritative refresh.
    pub anchor: Option<Position>,
    /// From 1 to 100.
    pub limit: u32,
}

impl Default for HistoryQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            cursor: None,
            anchor: None,
            limit: 50,
        }
    }
}

/// A place in a list, which is good for two minutes and only until something changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub epoch: String,
    pub revision: u64,
    pub query: String,
    pub before: Position,
    pub expires_unix_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub created: u64,
    pub id: u32,
}

/// It may have fewer than were asked for, when they are large.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub epoch: String,
    pub revision: u64,
    pub query: String,
    pub records: Vec<CatalogRecord>,
    /// `None` at the end.
    pub next_cursor: Option<Cursor>,
    pub scope_limit: u32,
    pub anchor_reached: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogRecord {
    pub history_id: Option<i64>,
    pub notification: ActiveNotification,
    pub closed_unix_ms: Option<u64>,
    pub close_reason: Option<u32>,
}

impl From<ActiveNotification> for CatalogRecord {
    fn from(notification: ActiveNotification) -> Self {
        Self {
            history_id: None,
            notification,
            closed_unix_ms: None,
            close_reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryNotification {
    pub history_id: i64,
    pub notification: ActiveNotification,
    pub closed_unix_ms: Option<u64>,
    pub close_reason: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRequest {
    pub before_history_id: Option<i64>,
    /// From 1 to 200.
    pub limit: u32,
}

impl Default for HistoryRequest {
    fn default() -> Self {
        Self {
            before_history_id: None,
            limit: 50,
        }
    }
}

/// All notifications, those of one app, or one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteScope {
    pub app_key: Option<String>,
    pub selected: Option<Position>,
}

/// As many a connection may have at once.
pub const MOST_CONFIRMATIONS: u32 = 8;

/// What would be deleted. Its token is needed to do it, and is good for the connection that asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteConfirmation {
    pub token: String,
    pub count: u32,
    pub app_key: Option<String>,
    pub selected: Option<Position>,
    pub expires_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteRequest {
    pub token: String,
    /// Deletes nothing, and the token is of no use any more.
    pub cancel: bool,
}

/// Why nothing of the history was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotRead {
    /// Another program shows the notifications, and keeps them for itself.
    External,
    /// There are others than when the page before this one was made, or that is too long ago.
    /// Begin again with the first page.
    Changed,
}

/// Why nothing was deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotDeleted {
    /// Another program shows the notifications, and keeps them for itself.
    External,
    /// There is nothing to delete.
    Nothing,
    /// The connection has no such token: it was used, given up, or is older than a minute, or
    /// another connection asked for it. Ask for a new one.
    Expired,
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::NotificationDaemon];
    table: 12;
    methods {
        /// Without search, and only what is on the disk. It ends early when they are large; go on
        /// before the last one until there is none.
        List {
            name: "notifications.list", params: HistoryRequest,
            result: Vec<HistoryNotification>, refuses: NotRead, handler: list, policy: READ,
            example: HistoryRequest::default(), result_example: vec![examples::entry()],
        }
        QueryHistory {
            name: "notifications.queryHistory", params: HistoryQuery, result: HistoryPage,
            refuses: NotRead, handler: query_history, policy: READ,
            example: HistoryQuery::default(), result_example: examples::history_page(),
        }
        /// Deletes nothing yet. With [`MOST_CONFIRMATIONS`] of them it is busy for this
        /// connection, until one is used or given up. They go with the connection.
        PrepareDelete {
            name: "notifications.prepareDelete", params: DeleteScope,
            result: DeleteConfirmation, refuses: NotDeleted, handler: prepare_delete,
            policy: EFFECT,
            example: DeleteScope {
                app_key: Some("desktop:org.signal.Signal".into()), selected: None,
            },
            result_example: examples::confirmation(),
        }
        /// How many were deleted.
        Delete {
            name: "notifications.delete", params: DeleteRequest, result: u32,
            refuses: NotDeleted, handler: delete, policy: EFFECT,
            example: DeleteRequest { token: "confirmation-token".into(), cancel: false },
            result_example: 3,
        }
    }
}
