//! Idle times: when the computer suspends by itself, and when it hibernates.
//!
//! The picture has two handles on one line of idle time. The second one stands at the time
//! from the last key on, while [`Span::more`] counts from the first: the daemon wants it
//! so, for the lid needs that time even if the computer never suspends by itself.

use crate::clock::within;
use crate::seam::Span;

/// The times a handle goes to, in minutes. After the last one comes never.
pub const STEPS: [u32; 15] = [
    5, 10, 15, 20, 25, 30, 45, 60, 90, 120, 180, 240, 360, 480, 720,
];
/// Seven days. No time is longer.
pub const MOST: i64 = 10_080;

/// One of the two handles.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Hand {
    /// When it suspends.
    Suspend,
    /// When it hibernates.
    Hibernate,
}

/// Two times in the hand. While digits are typed the second one can be before the first:
/// then `more` is less than 0, by one more than it is too early, so that 0 stays "never".
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Pair {
    /// As in [`Span`].
    pub suspend: i64,
    /// As in [`Span`], or less than 0.
    pub more: i64,
}

/// Where a handle is moved to.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Step {
    Longer,
    Shorter,
    First,
    Never,
}

/// The same times as a pair.
pub fn pair(span: &Span) -> Pair {
    Pair {
        suspend: span.suspend as i64,
        more: span.more as i64,
    }
}

/// Does it hibernate within seven days from the last key? The daemon takes each of the two
/// times by itself, so what it tells may well be longer.
pub fn is_soon(pair: Pair) -> bool {
    total(pair) <= MOST
}

/// Can the daemon have these times?
pub fn can_be(span: &Span) -> bool {
    span.suspend as i64 <= MOST && span.more as i64 <= MOST
}

/// The times of a pair, if the daemon takes them.
pub fn span(pair: Pair) -> Option<Span> {
    if pair.suspend < 0 || pair.more < 0 || pair.suspend > MOST || pair.more > MOST {
        return None;
    }
    // Both are between 0 and MOST.
    Some(Span {
        suspend: pair.suspend as u32,
        more: pair.more as u32,
    })
}

/// When it hibernates, from the last key on. 0 is never.
pub fn total(pair: Pair) -> i64 {
    if pair.more < 0 {
        pair.suspend.saturating_add(pair.more).saturating_add(1)
    } else if pair.suspend > 0 && pair.more > 0 {
        pair.suspend.saturating_add(pair.more)
    } else {
        0
    }
}

/// The second time for a first one and a time from the last key on.
fn after(suspend: i64, total: i64) -> i64 {
    if total <= 0 {
        0
    } else if total > suspend {
        total.saturating_sub(suspend)
    } else {
        total.saturating_sub(suspend).saturating_sub(1)
    }
}

/// The step at this place of the list.
fn step_at(place: usize) -> i64 {
    match STEPS.get(place) {
        Some(step) => *step as i64,
        None => 0,
    }
}

/// The first step after a time.
pub fn next(time: i64) -> Option<i64> {
    let mut i = 0;
    while i < STEPS.len() {
        if step_at(i) > time {
            return Some(step_at(i));
        }
        i = i.saturating_add(1);
    }
    None
}

/// The last step before a time.
pub fn previous(time: i64) -> Option<i64> {
    let mut found = None;
    let mut i = 0;
    while i < STEPS.len() {
        if step_at(i) < time {
            found = Some(step_at(i));
        }
        i = i.saturating_add(1);
    }
    found
}

/// The pair after a handle was moved to a time; 0 is never. `from` is the pair as it was
/// when the handle was taken: a handle that is moved out and back in one go leaves the
/// other one where it was. No handle goes beyond [`MOST`], and the second one is not pushed
/// there either.
pub fn moved(from: Pair, hand: Hand, to: i64) -> Pair {
    let stands = match hand {
        Hand::Suspend => from.suspend,
        Hand::Hibernate if from.suspend > 0 => total(from),
        Hand::Hibernate => from.more,
    };
    if to == stands && from.more >= 0 {
        return from;
    }
    let to = within(to, 0, MOST);
    let whole = within(total(from), 0, MOST);
    match hand {
        Hand::Suspend => {
            if to <= 0 {
                let more = if from.more < 0 { whole } else { from.more };
                return Pair { suspend: 0, more };
            }
            if whole <= 0 {
                let more = within(from.more, 0, MOST.saturating_sub(to));
                return Pair { suspend: to, more };
            }
            let mut near = to;
            if to >= whole {
                // As close before the other one as it goes.
                near = if from.suspend < whole {
                    from.suspend
                } else {
                    0
                };
                let last = match previous(whole) {
                    Some(step) => step,
                    None => whole.saturating_sub(1),
                };
                if last > near {
                    near = last;
                }
            }
            if near > 0 && near < whole {
                Pair {
                    suspend: near,
                    more: whole.saturating_sub(near),
                }
            } else {
                from
            }
        }
        Hand::Hibernate => {
            if from.suspend <= 0 {
                return Pair {
                    suspend: 0,
                    more: to,
                };
            }
            if to <= 0 {
                return Pair {
                    suspend: from.suspend,
                    more: 0,
                };
            }
            let mut near = to;
            if to <= from.suspend {
                near = match next(from.suspend) {
                    Some(step) => step,
                    None => within(from.suspend.saturating_add(60), 0, MOST),
                };
            }
            if near <= from.suspend {
                // There is no time left for it.
                near = from.suspend;
            }
            Pair {
                suspend: from.suspend,
                more: near.saturating_sub(from.suspend),
            }
        }
    }
}

/// Where a key brings the handle, or `None` if it stays.
pub fn stepped(pair: Pair, hand: Hand, step: Step) -> Option<i64> {
    let whole = total(pair);
    let here = match hand {
        Hand::Suspend => pair.suspend,
        Hand::Hibernate => {
            if pair.suspend > 0 {
                whole
            } else {
                pair.more
            }
        }
    };
    let to = match step {
        Step::First => step_at(0),
        Step::Never => 0,
        Step::Longer => {
            if here <= 0 {
                0
            } else {
                next(here).unwrap_or(0)
            }
        }
        Step::Shorter => {
            if here <= 0 {
                step_at(STEPS.len().saturating_sub(1))
            } else {
                previous(here).unwrap_or(here)
            }
        }
    };
    let longer = step == Step::Longer;
    let stays = match hand {
        // It does not push the other one along.
        Hand::Suspend => {
            pair.suspend > 0 && to > 0 && whole > 0 && to >= whole && (pair.more >= 0 || longer)
        }
        Hand::Hibernate => {
            pair.suspend > 0 && to > 0 && to <= pair.suspend && !(pair.more < 0 && longer)
        }
    };
    if stays { None } else { Some(to) }
}

/// The pair when these minutes are typed for a handle.
pub fn typed(from: Pair, hand: Hand, minutes: i64) -> Pair {
    let whole = total(from);
    match hand {
        Hand::Suspend => {
            let more = if whole <= 0 {
                if from.more < 0 { 0 } else { from.more }
            } else if minutes > 0 {
                after(minutes, whole)
            } else if from.more < 0 {
                whole
            } else {
                from.more
            };
            Pair {
                suspend: minutes,
                more,
            }
        }
        Hand::Hibernate => {
            let more = if from.suspend > 0 {
                after(from.suspend, minutes)
            } else {
                minutes
            };
            Pair {
                suspend: from.suspend,
                more,
            }
        }
    }
}
