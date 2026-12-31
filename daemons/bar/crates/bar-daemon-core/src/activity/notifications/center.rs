//! Bounded native app aggregation and five-row notification index. This reads
//! metadata, not 5,000 bodies, and never changes notification lifecycle state.
use std::collections::BTreeMap;

use bar_api::notifications::center::{AppSummary, Preview, PreviewHints, view};
pub(crate) use bar_api::notifications::center::{CenterPage, CenterQuery};

use super::{
    history::{CatalogRecord, HistoryError, PAGE_BYTES, invalid, normalize_search},
    model::ActiveNotification,
    rules::*,
};

pub(crate) const INDEX_SIZE: usize = 5;
pub(crate) const APP_PAGE_SIZE: usize = 50;

pub(crate) trait CenterRules {
    fn normalize(&mut self) -> Result<(), HistoryError>;
    fn validate_revision(&self, epoch: &str, revision: u64) -> Result<(), HistoryError>;
}

impl CenterRules for CenterQuery {
    fn normalize(&mut self) -> Result<(), HistoryError> {
        if ![view::APPS, view::APP, view::TIMELINE].contains(&self.view.as_str())
            || self.offset > 5200
            || self.date.as_ref().is_some_and(|s| s.len() > 10)
            || self.period_day.as_ref().is_some_and(|s| s.len() > 10)
            || (self.period_groups
                && self
                    .date
                    .as_ref()
                    .is_some_and(|s| !["today", "week", "month", "older"].contains(&s.as_str())))
            || self.timeline_anchor.as_ref().is_some_and(|s| s.len() > 64)
            || self.page == 0
            || self.page > 1040
            || [&self.app_key, &self.app_anchor, &self.group_key]
                .into_iter()
                .flatten()
                .any(|s| s.len() > 4096)
            || self.selected.is_some_and(|p| p.id == 0 || p.created == 0)
        {
            return Err(HistoryError::Invalid);
        }
        if self.page_anchor.is_some_and(invalid) {
            return Err(HistoryError::Invalid);
        }
        normalize_search(&mut self.query)
    }
    fn validate_revision(&self, epoch: &str, revision: u64) -> Result<(), HistoryError> {
        if self.offset > 0
            && (self.epoch.as_deref() != Some(epoch)
                || self.revision.as_deref() != Some(revision.to_string().as_str()))
        {
            return Err(HistoryError::Stale);
        }
        Ok(())
    }
}

/// A preview with what the daemon sorts and groups by.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub preview: Preview,
    pub history_id: Option<i64>,
    pub matches: bool,
    pub group_key: String,
    pub repeat_key: Option<RepeatKey>,
}

impl std::ops::Deref for Candidate {
    type Target = Preview;
    fn deref(&self) -> &Preview {
        &self.preview
    }
}

impl Candidate {
    pub fn from_active(n: &ActiveNotification, query: &str) -> Self {
        let fallback_icon = n
            .identity_icon
            .is_empty()
            .then(|| super::identity::icon(&n.hints.desktop_entry, &n.app_name));
        Self {
            preview: Preview {
                id: n.id,
                created_unix_ms: n.created_unix_ms,
                app_key: n.app_key(),
                app_name: clip(&n.app_name, 128),
                app_icon: clip(&n.app_icon, 512),
                identity_icon: clip(fallback_icon.as_deref().unwrap_or(&n.identity_icon), 1024),
                hints: PreviewHints {
                    desktop_entry: clip(&n.hints.desktop_entry, 1024),
                    image_path: clip(&n.hints.image_path, 512),
                },
                summary: clip(&n.summary, 160),
                body: clip(&n.body, 240),
                closed_unix_ms: None,
                snoozed_until_unix_ms: n.snoozed_until_unix_ms,
            },
            history_id: None,
            matches: super::history::search_text(n).contains(query),
            group_key: clip(&n.group_key, 4097),
            repeat_key: repeat_key(
                &n.summary,
                &n.body,
                &n.hints.category,
                n.hints.urgency,
                n.actions.is_empty(),
            ),
        }
    }
    fn position(&self) -> (u64, u32) {
        (self.created_unix_ms, self.id)
    }
}
pub(crate) fn clip(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}
// Structural equality avoids serialization and cannot confuse embedded separators.
pub(super) type RepeatKey = (String, String, String, u8);
pub(super) fn repeat_key(
    summary: &str,
    body: &str,
    category: &str,
    urgency: u8,
    action_free: bool,
) -> Option<RepeatKey> {
    (action_free
        && summary.chars().count() < 160
        && body.chars().count() < 240
        && category.chars().count() <= 256)
        .then(|| (summary.into(), body.into(), category.into(), urgency))
}

// Aggregation retains one representative per app, not every preview body.
#[derive(Default)]
struct AppGroup {
    count: usize,
    total_count: usize,
    latest: Option<Candidate>,
}

pub(crate) fn project(
    rows: Vec<Candidate>,
    query: &CenterQuery,
    epoch: &str,
    revision: u64,
    lookup: impl FnOnce(&Candidate) -> anyhow::Result<CatalogRecord>,
) -> Result<CenterPage, HistoryError> {
    project_at(
        rows,
        query,
        epoch,
        revision,
        chrono::Local::now().date_naive(),
        lookup,
    )
}

pub(crate) fn project_at(
    mut rows: Vec<Candidate>,
    query: &CenterQuery,
    epoch: &str,
    revision: u64,
    today: chrono::NaiveDate,
    lookup: impl FnOnce(&Candidate) -> anyhow::Result<CatalogRecord>,
) -> Result<CenterPage, HistoryError> {
    query.validate_revision(epoch, revision)?;
    rows.sort_by_key(|p| std::cmp::Reverse(p.position()));
    if query.view == view::APPS {
        return project_apps(rows, query, epoch, revision);
    }
    let key = query
        .app_key
        .clone()
        .or_else(|| {
            rows.iter()
                .find(|p| {
                    query
                        .selected
                        .is_some_and(|s| p.position() == (s.created, s.id))
                        || query.group_key.as_ref().is_some_and(|g| &p.group_key == g)
                })
                .map(|p| p.app_key.clone())
        })
        .unwrap_or_default();
    rows.retain(|p| p.app_key == key);
    let total_count = rows.len();
    rows.retain(|p| p.matches);
    if query.view == view::TIMELINE {
        return checked(CenterPage::Timeline(super::timeline::project_at(
            rows, query, epoch, revision, today,
        )?));
    }
    let count = rows.len();
    let pages = count.div_ceil(INDEX_SIZE).max(1);
    let page = query
        .page_anchor
        .and_then(|a| rows.iter().position(|p| p.position() == (a.created, a.id)))
        .map_or(query.page, |index| index / INDEX_SIZE + 1)
        .min(pages);
    let selected = query
        .selected
        .and_then(|s| rows.iter().find(|p| p.position() == (s.created, s.id)))
        .map(lookup)
        .transpose()
        .map_err(HistoryError::Unavailable)?
        .map(Box::new);
    checked(CenterPage::App {
        epoch: epoch.into(),
        revision: revision.to_string(),
        query: query.query.clone(),
        app_key: key,
        count,
        total_count,
        page,
        pages,
        overview: rows.iter().take(3).map(|row| row.preview.clone()).collect(),
        entries: rows
            .into_iter()
            .skip((page - 1) * INDEX_SIZE)
            .take(INDEX_SIZE)
            .map(|row| row.preview)
            .collect(),
        selected,
    })
}
fn project_apps(
    rows: Vec<Candidate>,
    query: &CenterQuery,
    epoch: &str,
    revision: u64,
) -> Result<CenterPage, HistoryError> {
    let mut groups = BTreeMap::<String, AppGroup>::new();
    for row in rows {
        let group = groups.entry(row.app_key.clone()).or_default();
        group.total_count += 1;
        if row.matches {
            group.count += 1;
            group.latest.get_or_insert(row);
        }
    }
    let mut apps: Vec<_> = groups
        .into_iter()
        .filter_map(|(key, group)| {
            Some(AppSummary {
                key,
                count: group.count,
                total_count: group.total_count,
                latest: group.latest?.preview,
            })
        })
        .collect();
    apps.sort_by_key(|app| std::cmp::Reverse((app.latest.created_unix_ms, app.latest.id)));
    let total_apps = apps.len();
    let end = (query.offset + APP_PAGE_SIZE).min(total_apps);
    let anchor_reached = query.app_anchor.as_ref().is_none_or(|key| {
        apps.iter()
            .position(|app| &app.key == key)
            .is_none_or(|index| index < end)
    });
    checked(CenterPage::Apps {
        epoch: epoch.into(),
        revision: revision.to_string(),
        query: query.query.clone(),
        apps: apps
            .into_iter()
            .skip(query.offset)
            .take(APP_PAGE_SIZE)
            .collect(),
        total_apps,
        offset: query.offset,
        next_offset: (end < total_apps).then_some(end),
        anchor_reached,
    })
}
fn checked(page: CenterPage) -> Result<CenterPage, HistoryError> {
    if serde_json::to_vec(&page)
        .map_err(|e| HistoryError::Unavailable(e.into()))?
        .len()
        > PAGE_BYTES
    {
        return Err(HistoryError::Unavailable(anyhow::anyhow!(
            "Notification center page exceeds byte limit"
        )));
    }
    Ok(page)
}
