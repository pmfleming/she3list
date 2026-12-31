//! Places in a piece, as whole numbers. `../SPECS.md`, section 3, says why.
//!
//! A place is counted in milliseconds from the start of the piece. A moment is counted
//! in milliseconds of a clock that only goes up; which clock is the caller's affair.

use crate::seam::Spot;

/// The usual speed, in thousandths.
pub const USUAL: u32 = 1000;

/// Longer than this no piece is taken to be: 99:59:59, the longest time that can be
/// typed.
pub const LONGEST_S: u64 = 359_999;

/// The product of two numbers, or the highest number.
fn times(a: u64, b: u64) -> u64 {
    a.checked_mul(b).unwrap_or(u64::MAX)
}

/// A quotient; 0 if it cannot be told.
fn parts(a: u64, b: u64) -> u64 {
    a.checked_div(b).unwrap_or(0)
}

/// What is left over of a division.
fn rest(a: u64, b: u64) -> u64 {
    a.checked_rem(b).unwrap_or(0)
}

/// The smaller one.
pub fn least(a: u64, b: u64) -> u64 {
    if a < b { a } else { b }
}

/// A place that is not past the end.
pub fn inside(place: u64, length: Option<u64>) -> u64 {
    match length {
        Some(end) => least(place, end),
        None => place,
    }
}

/// How far a player has come at `now`. While it does not run, the place stands still.
pub fn place_at(spot: Spot, speed: u32, runs: bool, length: Option<u64>, now: u64) -> u64 {
    if !runs {
        return inside(spot.at, length);
    }
    let passed = now.saturating_sub(spot.seen);
    let played = parts(times(passed, speed as u64), 1000);
    inside(spot.at.saturating_add(played), length)
}

/// When the shown second changes next. `None` if it does not: the player is at its
/// end, or does not move.
pub fn next_second(spot: Spot, speed: u32, length: Option<u64>, now: u64) -> Option<u64> {
    if speed == 0 {
        return None;
    }
    let place = place_at(spot, speed, true, length, now);
    let second = parts(place, 1000).saturating_add(1);
    let there = times(second, 1000);
    if let Some(end) = length {
        if place >= end {
            return None;
        }
        // The last piece of a second: the end itself is something to show.
        if there > end {
            return Some(reached(spot, speed, end));
        }
    }
    Some(reached(spot, speed, there))
}

/// The first moment at which the place is `there` or later.
fn reached(spot: Spot, speed: u32, there: u64) -> u64 {
    let way = times(there.saturating_sub(spot.at), 1000);
    let speed = speed as u64;
    let whole = parts(way, speed);
    let takes = if rest(way, speed) > 0 {
        whole.saturating_add(1)
    } else {
        whole
    };
    spot.seen.saturating_add(takes)
}

/// Whole seconds, cut off.
pub fn seconds(place: u64) -> u64 {
    parts(place, 1000)
}

/// Seconds as a place.
pub fn from_seconds(seconds: u64) -> u64 {
    times(seconds, 1000)
}

/// Hours, minutes and seconds.
pub fn parts_of(seconds: u64) -> (u64, u64, u64) {
    let minutes = parts(seconds, 60);
    (parts(minutes, 60), rest(minutes, 60), rest(seconds, 60))
}

/// How many thousandths of a piece are played. `None` for a piece without a length.
pub fn share(place: u64, length: Option<u64>) -> Option<u32> {
    match length {
        Some(end) if end > 0 => {
            let part = parts(times(inside(place, length), 1000), end);
            Some(least(part, 1000) as u32)
        }
        _ => None,
    }
}

/// The steps the small marks on the line can have, in seconds.
const STEPS: [u64; 13] = [
    1, 5, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14_400,
];

/// The step of the small marks on a line of this many seconds: the least one that
/// makes no more than six and a half of them.
pub fn step_of_marks(length: u64) -> u64 {
    let mut i = 0;
    while i < STEPS.len() {
        if let Some(step) = STEPS.get(i) {
            if times(length, 2) <= times(*step, 13) {
                return *step;
            }
        }
        i = i.saturating_add(1);
    }
    28_800
}

/// The small mark after this second, or the one before it.
pub fn next_mark(second: u64, step: u64, up: bool) -> u64 {
    if step == 0 {
        return second;
    }
    let below = times(parts(second, step), step);
    if up {
        below.saturating_add(step)
    } else if below < second {
        below
    } else {
        second.saturating_sub(step)
    }
}

/// The digits of a time, at most six, as they were typed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug, Default))]
pub struct Typed {
    /// How many there are.
    pub count: u32,
    /// The digits read as one number: `230` for 2:30.
    pub number: u64,
}

impl Typed {
    /// Nothing typed.
    pub fn nothing() -> Typed {
        Typed {
            count: 0,
            number: 0,
        }
    }

    /// The seconds: the last two digits, two for the minutes, two for the hours.
    pub fn seconds(self) -> u64 {
        let minutes = rest(parts(self.number, 100), 100);
        let hours = parts(self.number, 10_000);
        times(hours, 3600)
            .saturating_add(times(minutes, 60))
            .saturating_add(rest(self.number, 100))
    }

    /// One digit more. The oldest of six goes. If the time would lie past `length`
    /// seconds, the digit begins a new one.
    pub fn and(self, digit: u32, length: u64) -> Typed {
        let digit = rest(digit as u64, 10);
        let number = rest(times(self.number, 10), 1_000_000).saturating_add(digit);
        let longer = Typed {
            // Zeros before the first digit are none.
            count: if number < 10 {
                1
            } else {
                least(self.count.saturating_add(1) as u64, 6) as u32
            },
            number,
        };
        if longer.seconds() > length {
            Typed {
                count: 1,
                number: digit,
            }
        } else {
            longer
        }
    }

    /// Without the last digit.
    pub fn without_last(self) -> Typed {
        if self.count <= 1 {
            return Typed::nothing();
        }
        Typed {
            count: self.count.saturating_sub(1),
            number: parts(self.number, 10),
        }
    }
}

/// The second under a hand at `x` on a line from `from` to `to`, for a piece of
/// `length` seconds. Long pieces go by five seconds.
pub fn under_the_hand(x: i32, from: i32, to: i32, length: u64) -> u64 {
    let along = x.saturating_sub(from);
    let width = to.saturating_sub(from);
    if along <= 0 || width <= 0 {
        return 0;
    }
    if along >= width {
        return length;
    }
    let step = if length > 1800 { 5 } else { 1 };
    let (along, width) = (along as u64, width as u64);
    // Rounded to the nearest step.
    let twice = times(times(along, length), 2).saturating_add(times(width, step));
    let steps = parts(twice, times(times(width, step), 2));
    least(times(steps, step), length)
}
