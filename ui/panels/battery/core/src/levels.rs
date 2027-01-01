//! The five lines on the battery, and what a number at each of them may be.

use crate::clock::between;
use crate::seam::{Levels, Reserve};

/// A line across the battery.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Line {
    /// Charging stops here.
    Stop,
    /// It begins again below this.
    Resume,
    /// The low level.
    Low,
    /// The critical level.
    Critical,
    /// The computer hibernates here.
    Hibernate,
}

/// Why a number cannot be saved.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Rule {
    /// There is none.
    NeedsNumber,
    /// Stop is between 1 and 100.
    Stop,
    /// Resume is below stop.
    ResumeBelow,
    /// It is between these two.
    Takes(u32, u32),
    /// Low is not below critical, which is here.
    CriticalAt(u32),
    /// Critical is not above low, which is here.
    LowAt(u32),
    /// No idle time is longer than seven days.
    SevenDays,
    /// It suspends before it hibernates.
    Order,
    /// This computer cannot hibernate.
    Cannot,
}

/// Which number cannot be asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Wrong {
    /// Stop is not between 1 and 100.
    Stop,
    /// Resume is not below stop.
    Resume,
    /// Critical is above low.
    Critical,
    /// Low is above 100.
    Low,
    /// It would hibernate above or below where it can.
    Reserve,
    /// The warning is too short or too long.
    Warning,
    /// It would wait for more than seven days.
    Times,
}

/// The lowest charge at which a computer hibernates by itself.
pub const RESERVE_LOW: u32 = 1;
/// The highest.
pub const RESERVE_HIGH: u32 = 20;
/// The shortest warning, in seconds.
pub const WARN_LOW: u32 = 30;
/// The longest.
pub const WARN_HIGH: u32 = 300;

/// What two limits may not be.
pub fn limits_rule(resume: Option<u32>, stop: Option<u32>) -> Option<Rule> {
    let (Some(resume), Some(stop)) = (resume, stop) else {
        return Some(Rule::NeedsNumber);
    };
    if stop < 1 || stop > 100 {
        Some(Rule::Stop)
    } else if resume >= stop {
        Some(Rule::ResumeBelow)
    } else {
        None
    }
}

/// What a level may not be.
pub fn level_rule(line: Line, at: Option<u32>, levels: &Levels) -> Option<Rule> {
    let (low, high) = match line {
        Line::Hibernate => (RESERVE_LOW, RESERVE_HIGH),
        _ => (0, 100),
    };
    let Some(at) = at else {
        return Some(Rule::Takes(low, high));
    };
    if at < low || at > high {
        return Some(Rule::Takes(low, high));
    }
    match line {
        Line::Low if at < levels.critical.at => Some(Rule::CriticalAt(levels.critical.at)),
        Line::Critical if at > levels.low.at => Some(Rule::LowAt(levels.low.at)),
        _ => None,
    }
}

/// The nearest number a level can have.
pub fn level_within(line: Line, at: u32, levels: &Levels) -> u32 {
    match line {
        Line::Low => between(at, levels.critical.at, 100),
        Line::Critical => between(at, 0, levels.low.at),
        Line::Hibernate => between(at, RESERVE_LOW, RESERVE_HIGH),
        _ => between(at, 0, 100),
    }
}

/// The nearest number resume can have for this stop. Whatever was typed for stop, it stays
/// below 100.
pub fn resume_within(at: u32, stop: u32) -> u32 {
    between(at, 0, between(stop.saturating_sub(1), 0, 99))
}

/// The nearest number stop can have for this resume. For a resume of 100, which cannot be,
/// there is none; it is 100 then, and the rule says why.
pub fn stop_within(at: u32, resume: u32) -> u32 {
    between(at, between(resume.saturating_add(1), 0, 100), 100)
}

/// What of these limits cannot be asked for.
pub fn limits_wrong(resume: u32, stop: u32) -> Option<Wrong> {
    match limits_rule(Some(resume), Some(stop)) {
        None => None,
        Some(Rule::Stop) => Some(Wrong::Stop),
        Some(_) => Some(Wrong::Resume),
    }
}

/// What of these levels cannot be asked for.
pub fn levels_wrong(levels: &Levels) -> Option<Wrong> {
    if levels.low.at > 100 {
        Some(Wrong::Low)
    } else if levels.critical.at > levels.low.at {
        Some(Wrong::Critical)
    } else {
        None
    }
}

/// What of this cannot be asked for.
pub fn reserve_wrong(reserve: &Reserve) -> Option<Wrong> {
    if reserve.at < RESERVE_LOW || reserve.at > RESERVE_HIGH {
        Some(Wrong::Reserve)
    } else if reserve.warn < WARN_LOW || reserve.warn > WARN_HIGH {
        Some(Wrong::Warning)
    } else {
        None
    }
}
