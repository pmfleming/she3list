//! How loud: what numbers mean, and how one leads to the next.
//!
//! A level is a number of percent. From 0 to 100 it is what the hand can set. Above 100
//! the sound is made louder than it was recorded, and may be distorted: something else can
//! do that, and the panel shows it as it is, but never asks for it. What was not told, or
//! cannot be true, is `None`. It is never a 0.

/// The highest level that the panel asks for.
pub const MOST: u32 = 100;
/// One step.
pub const STEP: u32 = 5;
/// One with Shift.
pub const FINE: u32 = 1;
/// So much louder at once is heard only if it is certainly meant.
pub const LEAP: u32 = 30;
/// Above this a number is taken for a mistake. `PipeWire` itself goes up to 1000%, but
/// every mixer ends long before this.
pub const ODD: i64 = 400;

/// The level that a number says, if it can be one.
pub fn known(told: Option<i64>) -> Option<u32> {
    match told {
        Some(told) => {
            if told >= 0 && told <= ODD {
                Some(told as u32)
            } else {
                None
            }
        }
        None => None,
    }
}

/// The level for the hand: no more than it can set.
pub fn settable(level: u32) -> u32 {
    if level > MOST { MOST } else { level }
}

/// So much louder. A level above 100 stays as it is: louder cannot make it quieter.
pub fn louder(level: u32, by: u32) -> u32 {
    if level >= MOST {
        return level;
    }
    settable(level.saturating_add(by))
}

/// So much quieter. From above 100 it goes to 100: there the panel can ask for it.
pub fn quieter(level: u32, by: u32) -> u32 {
    if level > MOST {
        return MOST;
    }
    level.saturating_sub(by)
}

/// A digit typed after others, or a new number if that would be more than 100.
pub fn typed(before: Option<u32>, digit: u32) -> u32 {
    let digit = if digit > 9 { 9 } else { digit };
    match before {
        Some(before) => {
            let all = before.saturating_mul(10).saturating_add(digit);
            if all > MOST { digit } else { all }
        }
        None => digit,
    }
}

/// The same without the last digit.
pub fn shorter(before: Option<u32>) -> Option<u32> {
    match before {
        Some(before) if before >= 10 => before.checked_div(10),
        _ => None,
    }
}
