//! The sun over a place, as far as it was told.

use crate::date::{Minute, day_of, local};
use crate::seam::{Clock, Light, Told};

/// Does the clock of a place still hold then?
pub fn is_sure(clock: Clock, at: Minute) -> bool {
    match clock.until {
        Some(until) => at < until,
        None => true,
    }
}

/// What a clock shows, as a local minute. `None` once it has changed.
pub fn shows(clock: Clock, at: Minute) -> Option<i64> {
    if is_sure(clock, at) {
        Some(local(at, clock.offset))
    } else {
        None
    }
}

/// The sun on a day.
pub fn light(city: &Told, day: i64) -> Light {
    let mut i = 0;
    while i < city.sun.len() {
        if let Some(sun) = city.sun.get(i) {
            if sun.day == day {
                return sun.light;
            }
        }
        i = i.saturating_add(1);
    }
    Light::Unknown
}

/// Is the sun up? `None` if nobody knows.
pub fn is_light(city: &Told, at: Minute) -> Option<bool> {
    let Some(clock) = city.clock else {
        return None;
    };
    let Some(shown) = shows(clock, at) else {
        return None;
    };
    match light(city, day_of(shown)) {
        Light::Unknown => None,
        Light::Always => Some(true),
        Light::Never => Some(false),
        Light::Day { up, down } => Some(at >= up && at < down),
    }
}

/// The next time that the sun rises (`true`) or sets, on this day or the next.
pub fn next(city: &Told, at: Minute) -> Option<(bool, Minute)> {
    let Some(clock) = city.clock else {
        return None;
    };
    let today = day_of(local(at, clock.offset));
    let mut i: i64 = 0;
    while i < 2 {
        match light(city, today.saturating_add(i)) {
            Light::Day { up, down } => {
                if up > at {
                    return if is_sure(clock, up) {
                        Some((true, up))
                    } else {
                        None
                    };
                }
                if down > at {
                    return if is_sure(clock, down) {
                        Some((false, down))
                    } else {
                        None
                    };
                }
            }
            _ => return None,
        }
        i = i.saturating_add(1);
    }
    None
}

/// The sun does not set on this day (`true`), or does not rise.
pub fn stays(city: &Told, at: Minute) -> Option<bool> {
    let Some(clock) = city.clock else {
        return None;
    };
    match light(city, day_of(local(at, clock.offset))) {
        Light::Always => Some(true),
        Light::Never => Some(false),
        _ => None,
    }
}
