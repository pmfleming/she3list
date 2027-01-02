//! The days that a range of times covers, and what is on them. Which item is on a day,
//! `agenda_projection` says.
use std::collections::HashMap;

use super::{
    agenda::Catalog,
    agenda_adapter,
    agenda_projection::Projection,
    agenda_store::model::Record,
    model::{ActivityDay, ActivityEvent, ActivityRange, TodoItem, chronological},
    refusal::{check, wrong},
};
use anyhow::{Context, Result};
use bar_api::activity::calendar::QueryRange as Asked;
use chrono::{NaiveDate, TimeZone};
use serde::Serialize;
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Body, FieldName, Rule},
};

const MOST_MS: i64 = 370 * 24 * 60 * 60 * 1000;
/// As much of the items as one answer has.
const MOST_BYTES: u32 = Asked::MOST_ANSWER - DATES;
/// More than 370 days take, each twice and with its two lists.
const DATES: u32 = 64 * 1024;

/// An item as a calendar shows it.
enum Shown {
    Event(ActivityEvent),
    /// It is on its days, but nobody can say when it begins.
    Timeless(String),
    Todo(TodoItem),
}

impl Shown {
    fn new<T: TimeZone>(
        item: &Record,
        imported: &HashMap<String, &ActivityEvent>,
        projection: &Projection<T>,
    ) -> Self {
        let todo = || agenda_adapter::todo(item).map(Self::Todo);
        let event = match imported.get(&item.id) {
            Some(event) => Some((*event).clone()),
            None => agenda_adapter::legacy_event(item, projection),
        };
        event
            .map(Self::Event)
            .or_else(todo)
            .unwrap_or_else(|| Self::Timeless(item.id.clone()))
    }

    fn id(&self) -> &str {
        match self {
            Self::Event(event) => &event.id,
            Self::Timeless(id) => id,
            Self::Todo(todo) => &todo.id,
        }
    }

    /// How much of an answer it takes, with its name on each of its days.
    fn length(&self, days: u32) -> Result<u32> {
        fn of(value: &impl Serialize) -> Result<u32> {
            let written = Body::write(value, MOST_BYTES);
            Ok(written
                .context("an item is larger than an answer")?
                .length())
        }
        let item = match self {
            Self::Event(event) => of(event)?,
            Self::Timeless(_) => 0,
            Self::Todo(todo) => of(todo)?,
        };
        Ok(item.saturating_add(of(&self.id())?.saturating_mul(days)))
    }
}

pub(super) struct QueryRange {
    pub first: NaiveDate,
    pub last: NaiveDate,
    from_unix_ms: i64,
    to_unix_ms: i64,
}
impl QueryRange {
    pub fn new<T: TimeZone>(from: i64, to: i64, zone: &T) -> Result<Self> {
        let end = field_name!("to_unix_ms");
        let against_start = || Rule::Against {
            other: field_name!("from_unix_ms"),
        };
        check(
            to > from,
            end.clone(),
            against_start(),
            "to_unix_ms must be greater than from_unix_ms",
        )?;
        check(
            to.checked_sub(from).is_some_and(|length| length <= MOST_MS),
            end.clone(),
            against_start(),
            "activity range cannot exceed 370 days",
        )?;
        let day = |at, field: FieldName, sentence| {
            let time = zone.timestamp_millis_opt(at).single();
            time.map(|time| time.date_naive())
                .ok_or_else(|| wrong(field, Rule::Form, sentence))
        };
        Ok(Self {
            from_unix_ms: from,
            to_unix_ms: to,
            first: day(
                from,
                field_name!("from_unix_ms"),
                "activity range start is outside supported dates",
            )?,
            last: day(to - 1, end, "activity range end is outside supported dates")?,
        })
    }

    /// What is on these days, from the first one on, as far as one answer holds it.
    pub fn read<T: TimeZone>(
        &self,
        catalog: &Catalog,
        imported: &HashMap<String, &ActivityEvent>,
        projection: &Projection<T>,
    ) -> Result<ActivityRange> {
        let all = std::iter::successors(Some(self.first), |day| day.succ_opt());
        let on_days: Vec<(NaiveDate, Vec<&Record>)> = all
            .take_while(|day| *day <= self.last)
            .map(|day| (day, catalog.on_day(day, projection.bounds(day)).collect()))
            .collect();

        let mut found: Vec<&Record> = Vec::new();
        let mut days_of: HashMap<&str, u32> = HashMap::new();
        for item in on_days.iter().flat_map(|(_, items)| items) {
            let days = days_of.entry(&item.id).or_insert_with(|| {
                found.push(item);
                0
            });
            *days += 1;
        }

        let mut shown: HashMap<&str, Shown> = HashMap::new();
        let mut room = MOST_BYTES;
        for item in &found {
            let it = Shown::new(item, imported, projection);
            let Some(rest) = room.checked_sub(it.length(days_of[item.id.as_str()])?) else {
                break;
            };
            room = rest;
            shown.insert(&item.id, it);
        }

        let mut range = ActivityRange {
            from_unix_ms: self.from_unix_ms,
            to_unix_ms: self.to_unix_ms,
            left_out: u32::try_from(found.len() - shown.len()).unwrap_or(u32::MAX),
            local_date: projection.today.to_string(),
            ..ActivityRange::default()
        };
        for (day, items) in &on_days {
            let mut on_day = ActivityDay::default();
            for it in items.iter().filter_map(|item| shown.get(item.id.as_str())) {
                match it {
                    Shown::Todo(todo) => on_day.todo_ids.push(todo.id.clone()),
                    event => on_day.event_ids.push(event.id().to_owned()),
                }
            }
            on_day.event_ids.sort();
            on_day.todo_ids.sort();
            if !items.is_empty() {
                range.busy_dates.push(day.to_string());
            }
            range.days.insert(day.to_string(), on_day);
        }
        for item in &catalog.items {
            match shown.remove(item.id.as_str()) {
                Some(Shown::Event(event)) => range.events.push(event),
                Some(Shown::Todo(todo)) => range.todos.push(todo),
                Some(Shown::Timeless(_)) | None => {}
            }
        }
        range.events.sort_by(chronological);
        Ok(range)
    }
}

#[cfg(test)]
#[path = "day_tests.rs"]
mod tests;
