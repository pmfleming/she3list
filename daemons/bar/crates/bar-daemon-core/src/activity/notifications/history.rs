//! Read-only notification catalog. Cursors retain no server-side leases and
//! are invalidated by every content mutation or daemon replacement.
use std::io::Read;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::model::ActiveNotification;
pub(crate) use bar_api::notifications::history::{
    CatalogRecord, HistoryPage, HistoryQuery, Position,
};
use bar_api::replies::ErrorCode;

pub(crate) const SCOPE_LIMIT: usize = 5_000;
pub(crate) const MAX_PAGE: usize = 100;
pub(crate) const PAGE_BYTES: usize = 512 * 1024;
const CURSOR_TTL_MS: u64 = 120_000;

pub(super) fn invalid(position: Position) -> bool {
    position.id == 0 || position.created > i64::MAX as u64
}

fn older(position: Position, notification: &ActiveNotification) -> bool {
    (notification.created_unix_ms, notification.id) < (position.created, position.id)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    epoch: String,
    revision: String,
    query: String,
    before: Position,
    expires: u64,
}

#[derive(Debug)]
pub(crate) enum HistoryError {
    Invalid,
    Stale,
    Busy,
    Unavailable(anyhow::Error),
}
impl std::fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message())
    }
}
impl std::error::Error for HistoryError {}
impl HistoryError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Invalid => ErrorCode::HistoryQueryInvalid,
            Self::Stale => ErrorCode::HistoryCursorStale,
            Self::Busy => ErrorCode::HistoryBusy,
            Self::Unavailable(_) => ErrorCode::HistoryUnavailable,
        }
    }
    pub fn message(&self) -> String {
        match self {
            Self::Invalid => "Invalid notification query, page size or cursor".into(),
            Self::Stale => {
                "Notification history changed or cursor expired; refresh the query".into()
            }
            Self::Busy => "Notification history is busy; retry the read".into(),
            Self::Unavailable(error) => error.to_string(),
        }
    }
}

pub(crate) fn new_epoch() -> Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?
        .read_exact(&mut bytes)
        .context("notification history epoch")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) trait HistoryRules {
    fn normalize(&mut self) -> Result<(), HistoryError>;
    fn position(
        &self,
        epoch: &str,
        revision: u64,
        now: u64,
    ) -> Result<Option<Position>, HistoryError>;
}

impl HistoryRules for HistoryQuery {
    fn normalize(&mut self) -> Result<(), HistoryError> {
        if !(1..=MAX_PAGE).contains(&self.limit) || self.anchor.is_some_and(invalid) {
            return Err(HistoryError::Invalid);
        }
        normalize_search(&mut self.query)
    }
    fn position(
        &self,
        epoch: &str,
        revision: u64,
        now: u64,
    ) -> Result<Option<Position>, HistoryError> {
        let Some(token) = &self.cursor else {
            return Ok(None);
        };
        // A valid 1,024-byte query can expand sixfold when JSON-escaped.
        if token.len() > 8192 {
            return Err(HistoryError::Invalid);
        }
        let cursor: Cursor = serde_json::from_str(token).map_err(|_| HistoryError::Invalid)?;
        if cursor.epoch != epoch
            || cursor.revision != revision.to_string()
            || cursor.query != self.query
            || cursor.expires <= now
            || cursor.expires > now.saturating_add(CURSOR_TTL_MS)
        {
            return Err(HistoryError::Stale);
        }
        if invalid(cursor.before) {
            return Err(HistoryError::Invalid);
        }
        Ok(Some(cursor.before))
    }
}

pub(super) fn normalize_search(query: &mut String) -> Result<(), HistoryError> {
    if query.len() > 1024 {
        return Err(HistoryError::Invalid);
    }
    *query = query.trim().to_lowercase();
    if query.len() > 1024 {
        return Err(HistoryError::Invalid);
    }
    Ok(())
}

pub(crate) fn search_text(notification: &ActiveNotification) -> String {
    format!(
        "{} {} {}",
        notification.app_name, notification.summary, notification.body
    )
    .to_lowercase()
}

// Persistence supplies at most limit+1 matching non-live rows. Live rows are
// bounded by ingress policy. No UI must merge, classify or sort this catalog.
pub(crate) fn page(
    mut persisted: Vec<CatalogRecord>,
    active: Vec<ActiveNotification>,
    query: &HistoryQuery,
    before: Option<Position>,
    epoch: &str,
    revision: u64,
    now: u64,
) -> Result<HistoryPage, HistoryError> {
    persisted.extend(
        active
            .into_iter()
            .filter(|item| {
                before.is_none_or(|position| older(position, item))
                    && search_text(item).contains(&query.query)
            })
            .map(CatalogRecord::from),
    );
    persisted.sort_by(|a, b| {
        (b.notification.created_unix_ms, b.notification.id)
            .cmp(&(a.notification.created_unix_ms, a.notification.id))
    });
    // Popup lifecycle does not affect catalog contents or revisions.
    for record in &mut persisted {
        record.notification.toast_visible = false;
        record.notification.toast_expires_unix_ms = None;
    }
    let mut records = Vec::new();
    let mut bytes = 0;
    let mut more = false;
    for record in persisted {
        let size = serde_json::to_vec(&record)
            .map_err(|e| HistoryError::Unavailable(e.into()))?
            .len();
        if records.len() == query.limit || bytes + size > PAGE_BYTES {
            if records.is_empty() {
                return Err(HistoryError::Unavailable(anyhow::anyhow!(
                    "Notification exceeds history page byte limit"
                )));
            }
            more = true;
            break;
        }
        bytes += size;
        records.push(record);
    }
    let next_cursor = records
        .last()
        .filter(|_| more)
        .map(|record| {
            serde_json::to_string(&Cursor {
                epoch: epoch.into(),
                revision: revision.to_string(),
                query: query.query.clone(),
                before: Position {
                    created: record.notification.created_unix_ms,
                    id: record.notification.id,
                },
                expires: now.saturating_add(CURSOR_TTL_MS),
            })
        })
        .transpose()
        .map_err(|e| HistoryError::Unavailable(e.into()))?;
    let anchor_reached = !more
        || query.anchor.is_none_or(|anchor| {
            records.last().is_some_and(|record| {
                (record.notification.created_unix_ms, record.notification.id)
                    <= (anchor.created, anchor.id)
            })
        });
    Ok(HistoryPage {
        epoch: epoch.into(),
        revision: revision.to_string(),
        query: query.query.clone(),
        records,
        next_cursor,
        scope_limit: SCOPE_LIMIT,
        anchor_reached,
    })
}
