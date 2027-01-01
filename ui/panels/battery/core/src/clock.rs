//! Moments, and what the clock on the wall shows at them. A moment is a count of
//! milliseconds since 1970.

/// A minute.
pub const MINUTE: i64 = 60_000;
/// An hour.
pub const HOUR: i64 = 3_600_000;
/// A day.
pub const DAY: i64 = 86_400_000;

/// A moment on the clock on the wall, counted the same way.
pub fn local(at: i64, offset: i32) -> i64 {
    at.saturating_add((offset as i64).saturating_mul(MINUTE))
}

/// The day a time on the wall falls in, counted from the first day of 1970.
pub fn day_of(local: i64) -> i64 {
    local.div_euclid(DAY)
}

/// The minute of the day.
pub fn minute_of(local: i64) -> u32 {
    let rest = local.rem_euclid(DAY);
    // Below 1440.
    rest.checked_div(MINUTE).unwrap_or(0) as u32
}

/// The weekday of a day; Monday is 0.
pub fn weekday(day: i64) -> u32 {
    // The first day of 1970 was a Thursday.
    day.saturating_add(3).rem_euclid(7) as u32
}

/// `part` of `whole`, of an amount. Nothing of nothing is nothing.
pub fn share(amount: i64, part: i64, whole: i64) -> i64 {
    if whole == 0 {
        return 0;
    }
    let product = (amount as i128).saturating_mul(part as i128);
    let share = product.checked_div(whole as i128).unwrap_or(0);
    if share > i64::MAX as i128 {
        i64::MAX
    } else if share < i64::MIN as i128 {
        i64::MIN
    } else {
        share as i64
    }
}

/// `n`, but not less than `low` and not more than `high`.
pub fn within(n: i64, low: i64, high: i64) -> i64 {
    let n = if n > high { high } else { n };
    if n < low { low } else { n }
}

/// The same for a small number.
pub fn between(n: u32, low: u32, high: u32) -> u32 {
    let n = if n > high { high } else { n };
    if n < low { low } else { n }
}
