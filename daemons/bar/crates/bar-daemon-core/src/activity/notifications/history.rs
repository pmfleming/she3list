//! Read-only notification catalog. Cursors retain no server-side leases and
//! are invalidated by every content mutation or daemon replacement.
use std::io::Read;

use anyhow::{Context, Result, ensure};
pub(crate) use bar_api::notifications::history::{
    CatalogRecord, Cursor, HistoryPage, HistoryQuery, NotRead, Position,
};
use serde::Serialize;
use shelllist_daemon_core::{
    field_name,
    socket::{Body, FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;

use super::model::ActiveNotification;
use crate::activity::refusal::check;

pub(crate) const SCOPE_LIMIT: u32 = 5_000;
pub(crate) const MAX_PAGE: u32 = 100;
/// As much of the notifications themselves as one page has.
pub(crate) const PAGE_BYTES: u32 = 512 * 1024;
const CURSOR_TTL_MS: u64 = 120_000;
const MOST_QUERY: u32 = 1024;

/// How long this is in an answer, which is at most [`PAGE_BYTES`].
pub(super) fn size(value: &impl Serialize) -> Result<u32> {
    let written = Body::write(value, PAGE_BYTES);
    Ok(written
        .context("Notification exceeds the limit of a page")?
        .length())
}

/// Refuses a position that no notification can have.
pub(super) fn check_position(position: Option<Position>, field: FieldName) -> Result<()> {
    let right = position.is_none_or(|it| it.id > 0 && it.created <= i64::MAX as u64);
    check(right, field, Rule::Form, "no notification can be there")
}

fn older(position: Position, notification: &ActiveNotification) -> bool {
    (notification.created_unix_ms, notification.id) < (position.created, position.id)
}

/// The page before this one is of no use any more.
pub(super) fn changed() -> anyhow::Error {
    say(
        NotRead::Changed,
        "Notification history changed or cursor expired; refresh the query",
    )
}

pub(crate) fn new_epoch() -> Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?
        .read_exact(&mut bytes)
        .context("notification history epoch")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) trait HistoryRules {
    fn normalize(&mut self) -> Result<()>;
    fn position(&self, epoch: &str, revision: u64, now: u64) -> Result<Option<Position>>;
}

impl HistoryRules for HistoryQuery {
    fn normalize(&mut self) -> Result<()> {
        check(
            (1..=MAX_PAGE).contains(&self.limit),
            field_name!("limit"),
            Rule::Range {
                least: 1,
                most: MAX_PAGE.into(),
            },
            "a page has from 1 to 100 notifications",
        )?;
        check_position(self.anchor, field_name!("anchor"))?;
        normalize_search(&mut self.query)
    }
    fn position(&self, epoch: &str, revision: u64, now: u64) -> Result<Option<Position>> {
        let Some(cursor) = &self.cursor else {
            return Ok(None);
        };
        let good = cursor.epoch == epoch
            && cursor.revision == revision
            && cursor.query == self.query
            && (now + 1..=now.saturating_add(CURSOR_TTL_MS)).contains(&cursor.expires_unix_ms);
        if !good {
            return Err(changed());
        }
        check_position(Some(cursor.before), field_name!("cursor.before"))?;
        Ok(Some(cursor.before))
    }
}

pub(super) fn normalize_search(query: &mut String) -> Result<()> {
    let fits = |query: &str| {
        check(
            query.len() <= MOST_QUERY as usize,
            field_name!("query"),
            Rule::Length {
                least: 0,
                most: MOST_QUERY,
            },
            "the text to look for is too long",
        )
    };
    fits(query)?;
    *query = query.trim().to_lowercase();
    fits(query)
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
) -> Result<HistoryPage> {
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
        let size = size(&record)?;
        if records.len() == query.limit as usize || bytes + size > PAGE_BYTES {
            ensure!(!records.is_empty(), "no room for a notification on a page");
            more = true;
            break;
        }
        bytes += size;
        records.push(record);
    }
    let next_cursor = records.last().filter(|_| more).map(|record| Cursor {
        epoch: epoch.into(),
        revision,
        query: query.query.clone(),
        before: Position {
            created: record.notification.created_unix_ms,
            id: record.notification.id,
        },
        expires_unix_ms: now.saturating_add(CURSOR_TTL_MS),
    });
    let anchor_reached = !more
        || query.anchor.is_none_or(|anchor| {
            records.last().is_some_and(|record| {
                (record.notification.created_unix_ms, record.notification.id)
                    <= (anchor.created, anchor.id)
            })
        });
    Ok(HistoryPage {
        epoch: epoch.into(),
        revision,
        query: query.query.clone(),
        records,
        next_cursor,
        scope_limit: SCOPE_LIMIT,
        anchor_reached,
    })
}
