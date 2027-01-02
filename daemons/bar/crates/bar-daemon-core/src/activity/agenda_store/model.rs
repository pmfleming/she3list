//! Persisted facts only: inferred dates and system timezone never enter this model.
use super::super::refusal::{check, wrong};
use anyhow::{Result, ensure};
pub(crate) use bar_api::activity::agenda::{
    Capabilities, EventDetails, ItemKind, ItemPatch, Link, MutationResult, NewItem, NotChanged,
    Record, Schedule, ScheduleMode, TaskDetails,
};
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub items: Vec<Record>,
    pub catalog_revision: u64,
}

/// A text of at most `most` bytes.
pub(super) fn bounded(value: &str, most: u32, field: FieldName) -> Result<()> {
    let rule = if value.len() > most as usize {
        Rule::Length { least: 0, most }
    } else if value.contains('\0') {
        Rule::Form
    } else {
        return Ok(());
    };
    let sentence = format!("invalid {}: exceeds bound or contains NUL", field.as_str());
    Err(wrong(field, rule, sentence))
}
pub(crate) fn identifier(value: &str, field: FieldName) -> Result<()> {
    bounded(value, 512, field.clone())?;
    check(
        !value.trim().is_empty(),
        field,
        Rule::Empty,
        "empty identifier",
    )
}
/// `len` is at most `most`.
fn few(len: usize, most: u32, field: FieldName, sentence: &'static str) -> Result<()> {
    check(
        len <= most as usize,
        field,
        Rule::Length { least: 0, most },
        sentence,
    )
}
pub(crate) fn validate(record: &Record) -> Result<()> {
    identifier(&record.id, field_name!("id"))?;
    identifier(&record.source_id, field_name!("source_id"))?;
    ensure!(
        record.revision > 0 && record.revision <= i64::MAX as u64,
        "invalid revision"
    );
    bounded(&record.title, 4096, field_name!("title"))?;
    check(
        !record.title.trim().is_empty(),
        field_name!("title"),
        Rule::Empty,
        "title required",
    )?;
    bounded(&record.notes, 262_144, field_name!("notes"))?;
    if let Some(uid) = &record.source_uid {
        identifier(uid, field_name!("source_uid"))?;
    }
    validate_schedule(
        &record.schedule,
        record.kind == ItemKind::Event && !record.capabilities.write,
    )?;
    bounded_links(&record.links)?;
    let mut ids = HashSet::new();
    for link in &record.links {
        check(
            ids.insert(&link.id),
            field_name!("links.id"),
            Rule::Repeated,
            "duplicate link id",
        )?;
        check(
            ["https://", "http://", "mailto:"]
                .iter()
                .any(|scheme| link.url.starts_with(scheme)),
            field_name!("links.url"),
            Rule::Form,
            "unsupported link URL scheme",
        )?;
    }
    match record.kind {
        ItemKind::Event => {
            ensure!(
                !record.capabilities.complete,
                "event cannot have completion capability"
            );
            if record.task.is_some() {
                let sentence = "event cannot contain task details";
                return Err(say(NotChanged::OtherKind, sentence));
            }
            let event = record
                .event
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("event details required"))?;
            bounded_event(event)?;
        }
        ItemKind::Task => {
            if record.event.is_some() {
                let sentence = "task cannot contain event details";
                return Err(say(NotChanged::OtherKind, sentence));
            }
            let task = record
                .task
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("task details required"))?;
            bounded_task(task)?;
            // Historical completed=true/null timestamps are preserved, not invented.
            check(
                task.completed || task.completed_unix_ms.is_none(),
                field_name!("task.completed_unix_ms"),
                Rule::Against {
                    other: field_name!("task.completed"),
                },
                "open task has completion timestamp",
            )?;
            let mut ids = HashSet::new();
            for step in &task.checklist {
                check(
                    ids.insert(&step.id),
                    field_name!("task.checklist.id"),
                    Rule::Repeated,
                    "duplicate checklist id",
                )?;
            }
        }
    }
    few(
        serde_json::to_vec(record)?.len(),
        1_048_576,
        field_name!("item"),
        "record payload too large",
    )
}
fn bounded_links(links: &[Link]) -> Result<()> {
    few(links.len(), 128, field_name!("links"), "too many links")?;
    for link in links {
        identifier(&link.id, field_name!("links.id"))?;
        bounded(&link.label, 4096, field_name!("links.label"))?;
        bounded(&link.url, 8192, field_name!("links.url"))?;
    }
    Ok(())
}
fn bounded_event(event: &EventDetails) -> Result<()> {
    bounded(&event.location, 8192, field_name!("event.location"))?;
    bounded(&event.status, 128, field_name!("event.status"))?;
    few(
        event.people.len(),
        256,
        field_name!("event.people"),
        "too many people",
    )?;
    for person in &event.people {
        bounded(person, 4096, field_name!("event.people"))?;
    }
    Ok(())
}
fn bounded_task(task: &TaskDetails) -> Result<()> {
    bounded(&task.status, 128, field_name!("task.status"))?;
    few(
        task.checklist.len(),
        512,
        field_name!("task.checklist"),
        "too many checklist steps",
    )?;
    for step in &task.checklist {
        identifier(&step.id, field_name!("task.checklist.id"))?;
        bounded(&step.text, 8192, field_name!("task.checklist.text"))?;
    }
    Ok(())
}
pub(super) fn validate_new(item: &NewItem) -> Result<()> {
    bounded(&item.title, 4096, field_name!("title"))?;
    bounded(&item.notes, 262_144, field_name!("notes"))?;
    validate_schedule(&item.schedule, false)?;
    bounded_links(&item.links)?;
    item.event.as_ref().map_or(Ok(()), bounded_event)?;
    item.task.as_ref().map_or(Ok(()), bounded_task)
}
pub(super) fn validate_patch(patch: &ItemPatch) -> Result<()> {
    if let Some(title) = &patch.title {
        bounded(title, 4096, field_name!("title"))?;
    }
    if let Some(notes) = &patch.notes {
        bounded(notes, 262_144, field_name!("notes"))?;
    }
    if let Some(schedule) = &patch.schedule {
        validate_schedule(schedule, false)?;
    }
    patch.links.as_deref().map_or(Ok(()), bounded_links)?;
    patch.event.as_ref().map_or(Ok(()), bounded_event)?;
    patch.task.as_ref().map_or(Ok(()), bounded_task)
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
    let against_mode = || Rule::Against {
        other: field_name!("schedule.mode"),
    };
    match schedule.mode {
        ScheduleMode::Date => {
            check(
                schedule.start_unix_ms.is_none()
                    && schedule.end_unix_ms.is_none()
                    && schedule.timezone.is_none(),
                field_name!("schedule"),
                against_mode(),
                "date schedule contains timed values",
            )?;
            for (value, field) in [
                (&schedule.start_date, field_name!("schedule.start_date")),
                (&schedule.end_date, field_name!("schedule.end_date")),
            ] {
                let is_day = |value: &String| {
                    value.len() == 10
                        && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
                };
                check(
                    value.as_ref().is_none_or(is_day),
                    field,
                    Rule::Form,
                    "invalid civil date",
                )?;
            }
            if let (Some(start), Some(end)) = (&schedule.start_date, &schedule.end_date) {
                check(
                    start <= end,
                    field_name!("schedule.end_date"),
                    Rule::Against {
                        other: field_name!("schedule.start_date"),
                    },
                    "reversed date range",
                )?;
            }
        }
        ScheduleMode::Timed => {
            let field = field_name!("schedule.timezone");
            if let Some(zone) = &schedule.timezone {
                bounded(zone, 128, field.clone())?;
            }
            check(
                schedule.start_date.is_none() && schedule.end_date.is_none(),
                field_name!("schedule"),
                against_mode(),
                "timed schedule contains civil dates",
            )?;
            let Some(zone) = &schedule.timezone else {
                let sentence = "timed schedule needs IANA zone";
                return Err(wrong(field, Rule::Missing, sentence));
            };
            if let Err(error) = zone.parse::<chrono_tz::Tz>() {
                return Err(wrong(field, Rule::Form, error.to_string()));
            }
            for (value, field) in [
                (
                    schedule.start_unix_ms,
                    field_name!("schedule.start_unix_ms"),
                ),
                (schedule.end_unix_ms, field_name!("schedule.end_unix_ms")),
            ] {
                let is_instant = |value| chrono::DateTime::from_timestamp_millis(value).is_some();
                check(
                    value.is_none_or(is_instant),
                    field,
                    Rule::Form,
                    "invalid instant",
                )?;
            }
            if let (Some(start), Some(end)) = (schedule.start_unix_ms, schedule.end_unix_ms) {
                check(
                    start < end || (allow_instant && start == end),
                    field_name!("schedule.end_unix_ms"),
                    Rule::Against {
                        other: field_name!("schedule.start_unix_ms"),
                    },
                    "reversed or empty timed range",
                )?;
            }
        }
    }
    Ok(())
}
/// Refuses what would be more than the agenda can have.
pub(crate) fn within(it_is: bool, sentence: &'static str) -> Result<()> {
    if it_is {
        Ok(())
    } else {
        Err(say(NotChanged::Full, sentence))
    }
}
