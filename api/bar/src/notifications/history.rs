//! Pages of the notifications of the past and of now, newest first.
use serde::{Deserialize, Serialize};

use super::active::ActiveNotification;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    #[serde(default)]
    pub query: String,
    pub cursor: Option<String>,
    /// Oldest visible result to preserve across an authoritative refresh.
    pub anchor: Option<Position>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

const fn default_limit() -> usize {
    50
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub created: u64,
    pub id: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub epoch: String,
    // Strings preserve exact u64 revisions in JavaScript clients.
    pub revision: String,
    pub query: String,
    pub records: Vec<CatalogRecord>,
    pub next_cursor: Option<String>,
    pub scope_limit: usize,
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
    #[serde(default = "default_limit")]
    pub limit: usize,
}
