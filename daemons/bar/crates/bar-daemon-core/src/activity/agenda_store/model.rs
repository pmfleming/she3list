//! Persisted facts only: inferred dates and system timezone never enter this model.
use anyhow::{Result, ensure};
pub(crate) use bar_api::activity::agenda::{
    Capabilities, EventDetails, ItemKind, ItemPatch, Link, MutationResult, NewItem, Record,
    Schedule, ScheduleMode, TaskDetails,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub items: Vec<Record>,
    pub catalog_revision: u64,
}

pub(super) fn bounded(value: &str, max: usize, name: &str) -> Result<()> {
    ensure!(
        value.len() <= max && !value.contains('\0'),
        "invalid {name}: exceeds bound or contains NUL"
    );
    Ok(())
}
pub(super) fn identifier(value: &str) -> Result<()> {
    bounded(value, 512, "identifier")?;
    ensure!(!value.trim().is_empty(), "empty identifier");
    Ok(())
}
pub(crate) fn validate(record: &Record) -> Result<()> {
    identifier(&record.id)?;
    identifier(&record.source_id)?;
    ensure!(
        record.revision > 0 && record.revision <= i64::MAX as u64,
        "invalid revision"
    );
    bounded(&record.title, 4096, "title")?;
    ensure!(!record.title.trim().is_empty(), "title required");
    bounded(&record.notes, 262144, "notes")?;
    if let Some(uid) = &record.source_uid {
        identifier(uid)?;
    }
    validate_schedule(
        &record.schedule,
        record.kind == ItemKind::Event && !record.capabilities.write,
    )?;
    ensure!(record.links.len() <= 128, "too many links");
    let mut ids = HashSet::new();
    for link in &record.links {
        identifier(&link.id)?;
        ensure!(ids.insert(&link.id), "duplicate link id");
        bounded(&link.label, 4096, "link label")?;
        bounded(&link.url, 8192, "link URL")?;
        ensure!(
            link.url.starts_with("https://")
                || link.url.starts_with("http://")
                || link.url.starts_with("mailto:"),
            "unsupported link URL scheme"
        );
    }
    match record.kind {
        ItemKind::Event => {
            ensure!(
                !record.capabilities.complete,
                "event cannot have completion capability"
            );
            ensure!(record.task.is_none(), "event cannot contain task details");
            let event = record
                .event
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("event details required"))?;
            bounded(&event.location, 8192, "location")?;
            bounded(&event.status, 128, "status")?;
            ensure!(event.people.len() <= 256, "too many people");
            for person in &event.people {
                bounded(person, 4096, "person")?;
            }
        }
        ItemKind::Task => {
            ensure!(record.event.is_none(), "task cannot contain event details");
            let task = record
                .task
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("task details required"))?;
            bounded(&task.status, 128, "status")?;
            // Historical completed=true/null timestamps are preserved, not invented.
            ensure!(
                task.completed || task.completed_unix_ms.is_none(),
                "open task has completion timestamp"
            );
            ensure!(task.checklist.len() <= 512, "too many checklist steps");
            let mut ids = HashSet::new();
            for step in &task.checklist {
                identifier(&step.id)?;
                ensure!(ids.insert(&step.id), "duplicate checklist id");
                bounded(&step.text, 8192, "checklist text")?;
            }
        }
    }
    ensure!(
        serde_json::to_vec(record)?.len() <= 1048576,
        "record payload too large"
    );
    Ok(())
}
fn collection_bounds(
    links: Option<&Vec<Link>>,
    event: Option<&EventDetails>,
    task: Option<&TaskDetails>,
) -> Result<()> {
    if let Some(links) = links {
        ensure!(links.len() <= 128, "too many links");
        for link in links {
            identifier(&link.id)?;
            bounded(&link.label, 4096, "link label")?;
            bounded(&link.url, 8192, "link URL")?;
        }
    }
    if let Some(event) = event {
        bounded(&event.location, 8192, "location")?;
        bounded(&event.status, 128, "status")?;
        ensure!(event.people.len() <= 256, "too many people");
        for person in &event.people {
            bounded(person, 4096, "person")?;
        }
    }
    if let Some(task) = task {
        bounded(&task.status, 128, "status")?;
        ensure!(task.checklist.len() <= 512, "too many checklist steps");
        for step in &task.checklist {
            identifier(&step.id)?;
            bounded(&step.text, 8192, "checklist text")?;
        }
    }
    Ok(())
}
pub(super) fn validate_new(item: &NewItem) -> Result<()> {
    bounded(&item.title, 4096, "title")?;
    bounded(&item.notes, 262144, "notes")?;
    validate_schedule(&item.schedule, false)?;
    collection_bounds(Some(&item.links), item.event.as_ref(), item.task.as_ref())
}
pub(super) fn validate_patch(patch: &ItemPatch) -> Result<()> {
    if let Some(title) = &patch.title {
        bounded(title, 4096, "title")?;
    }
    if let Some(notes) = &patch.notes {
        bounded(notes, 262144, "notes")?;
    }
    if let Some(schedule) = &patch.schedule {
        validate_schedule(schedule, false)?;
    }
    collection_bounds(
        patch.links.as_ref(),
        patch.event.as_ref(),
        patch.task.as_ref(),
    )
}
/// Historical dual due fields prefer the civil date. Original bytes remain
/// in migration provenance; an absent due value stays an undated schedule.
pub(crate) fn legacy_due(end_date: Option<String>, end_unix_ms: Option<i64>) -> Schedule {
    if end_date.is_none() && end_unix_ms.is_some() {
        Schedule {
            mode: ScheduleMode::Timed,
            end_unix_ms,
            timezone: Some("UTC".into()),
            ..Schedule::default()
        }
    } else {
        Schedule {
            end_date,
            ..Schedule::default()
        }
    }
}
pub(crate) fn validate_schedule(schedule: &Schedule, allow_instant: bool) -> Result<()> {
    match schedule.mode {
        ScheduleMode::Date => {
            ensure!(
                schedule.start_unix_ms.is_none()
                    && schedule.end_unix_ms.is_none()
                    && schedule.timezone.is_none(),
                "date schedule contains timed values"
            );
            for value in [&schedule.start_date, &schedule.end_date]
                .into_iter()
                .flatten()
            {
                ensure!(
                    value.len() == 10
                        && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok(),
                    "invalid civil date"
                );
            }
            if let (Some(start), Some(end)) = (&schedule.start_date, &schedule.end_date) {
                ensure!(start <= end, "reversed date range");
            }
        }
        ScheduleMode::Timed => {
            if let Some(zone) = &schedule.timezone {
                bounded(zone, 128, "timezone")?;
            }
            ensure!(
                schedule.start_date.is_none() && schedule.end_date.is_none(),
                "timed schedule contains civil dates"
            );
            schedule
                .timezone
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("timed schedule needs IANA zone"))?
                .parse::<chrono_tz::Tz>()?;
            for value in [schedule.start_unix_ms, schedule.end_unix_ms]
                .into_iter()
                .flatten()
            {
                ensure!(
                    chrono::DateTime::from_timestamp_millis(value).is_some(),
                    "invalid instant"
                );
            }
            if let (Some(start), Some(end)) = (schedule.start_unix_ms, schedule.end_unix_ms) {
                ensure!(
                    start < end || (allow_instant && start == end),
                    "reversed or empty timed range"
                );
            }
        }
    }
    Ok(())
}
