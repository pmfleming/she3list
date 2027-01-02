//! The days that a range of times covers. Which item is on a day, `agenda_projection` says.
use super::refusal::{check, wrong};
use anyhow::Result;
use chrono::{NaiveDate, TimeZone};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};

const MOST_MS: i64 = 370 * 24 * 60 * 60 * 1000;

pub(super) struct QueryRange {
    pub first: NaiveDate,
    pub last: NaiveDate,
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
            first: day(
                from,
                field_name!("from_unix_ms"),
                "activity range start is outside supported dates",
            )?,
            last: day(to - 1, end, "activity range end is outside supported dates")?,
        })
    }
}
