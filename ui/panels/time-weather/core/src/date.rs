//! Clocks and dates in whole numbers. A moment is a minute since the first of January
//! 1970, UTC. A local minute is the same count as a clock in some place shows it, so a
//! day begins wherever 1440 divides it.

/// A whole minute since 1970, UTC.
pub type Minute = i64;

/// Minutes in an hour.
pub const HOUR: i64 = 60;
/// Minutes in a day.
pub const DAY: i64 = 1440;
/// Milliseconds in a minute.
pub const MINUTE_MS: i64 = 60_000;

/// How often `by` goes into `a`, counted downwards, and what is left, which is never
/// below 0. `(0, 0)` for a `by` of 0.
pub fn split(a: i64, by: i64) -> (i64, i64) {
    match (a.checked_div(by), a.checked_rem(by)) {
        (Some(times), Some(left)) => {
            if left < 0 {
                (times.saturating_sub(1), left.saturating_add(by))
            } else {
                (times, left)
            }
        }
        _ => (0, 0),
    }
}

/// The highest multiple of `by` that is not above `a`.
pub fn floor(a: i64, by: i64) -> i64 {
    a.saturating_sub(split(a, by).1)
}

/// The lowest multiple of `by` that is not below `a`.
pub fn ceil(a: i64, by: i64) -> i64 {
    let (_, left) = split(a, by);
    if left == 0 {
        a
    } else {
        a.saturating_sub(left).saturating_add(by)
    }
}

/// The multiple of `by` that is nearest to `a`; the higher one of two.
pub fn round(a: i64, by: i64) -> i64 {
    let (half, _) = split(by, 2);
    floor(a.saturating_add(half), by)
}

/// The minute a wall clock is in, from its milliseconds.
pub fn minute(utc_ms: i64) -> Minute {
    split(utc_ms, MINUTE_MS).0
}

/// What a clock shows that is `offset` minutes ahead of UTC.
pub fn local(at: Minute, offset: i32) -> i64 {
    at.saturating_add(offset as i64)
}

/// When a clock that is `offset` minutes ahead of UTC shows this.
pub fn moment(local: i64, offset: i32) -> Minute {
    local.saturating_sub(offset as i64)
}

/// The day a local minute is in, counted from 1970.
pub fn day_of(local: i64) -> i64 {
    split(local, DAY).0
}

/// The minute of the day.
pub fn time_of(local: i64) -> u32 {
    split(local, DAY).1 as u32
}

/// A day of the calendar.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Date {
    /// The year.
    pub year: i64,
    /// The month, 1 to 12.
    pub month: u32,
    /// The day of the month, 1 to 31.
    pub day: u32,
    /// The day of the week; 0 is Sunday.
    pub weekday: u32,
}

/// The day of the week; 0 is Sunday. The first of January 1970 was a Thursday.
pub fn weekday(day: i64) -> u32 {
    split(day.saturating_add(4), 7).1 as u32
}

/// The date of a day counted from 1970.
///
/// The year is taken to begin in March, so that the day that is sometimes there comes
/// last. 400 years have 146 097 days.
pub fn date(day: i64) -> Date {
    // The first of March of the year 0.
    let from = day.saturating_add(719_468);
    let (era, left) = split(from, 146_097);
    // Leap days are left out: one in 1460 days, but for one in 36 524, but for the last.
    let years = left
        .saturating_sub(split(left, 1460).0)
        .saturating_add(split(left, 36_524).0)
        .saturating_sub(split(left, 146_096).0);
    let year = split(years, 365).0;
    let before = year
        .saturating_mul(365)
        .saturating_add(split(year, 4).0)
        .saturating_sub(split(year, 100).0);
    let of_year = left.saturating_sub(before);
    // From March on the months have 31, 30, 31, 30, 31 days, over and over.
    let month = split(of_year.saturating_mul(5).saturating_add(2), 153).0;
    let begins = split(month.saturating_mul(153).saturating_add(2), 5).0;
    let of_month = of_year.saturating_sub(begins).saturating_add(1);
    let since = era.saturating_mul(400).saturating_add(year);
    let (month, year) = if month < 10 {
        (month.saturating_add(3), since)
    } else {
        (month.saturating_sub(9), since.saturating_add(1))
    };
    Date {
        year,
        month: month as u32,
        day: of_month as u32,
        weekday: weekday(day),
    }
}
