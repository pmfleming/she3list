//! The days that a range of times covers. Which item is on a day, `agenda_projection` says.
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, TimeZone};

pub(super) struct QueryRange {
    pub first: NaiveDate,
    pub last: NaiveDate,
}
impl QueryRange {
    pub fn new<T: TimeZone>(from: i64, to: i64, zone: &T) -> Result<Self> {
        ensure!(to > from, "to_unix_ms must be greater than from_unix_ms");
        let duration = to
            .checked_sub(from)
            .context("activity range duration overflows")?;
        ensure!(
            duration <= 370 * 24 * 60 * 60 * 1000,
            "activity range cannot exceed 370 days"
        );
        let first = zone
            .timestamp_millis_opt(from)
            .single()
            .context("activity range start is outside supported dates")?
            .date_naive();
        let last = zone
            .timestamp_millis_opt(to - 1)
            .single()
            .context("activity range end is outside supported dates")?
            .date_naive();
        Ok(Self { first, last })
    }
}
