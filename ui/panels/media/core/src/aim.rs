//! Choosing another place. Nothing here is asked of a player: that is
//! [`crate::show::Wish::Jump`].

use crate::model::Model;
use crate::seam::PlayerId;
use crate::time::{Typed, least, next_mark, seconds, step_of_marks, under_the_hand};

/// The place that is being chosen.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Aim {
    /// In which player.
    pub player: PlayerId,
    /// In which of its pieces.
    pub piece: u32,
    /// The second.
    pub to: u64,
    /// The digits that made it.
    pub typed: Typed,
    /// It was moved since it was opened.
    pub moved: bool,
    /// Where it was when the hand took it; `None` if it had not been moved.
    pub before: Option<u64>,
    /// The hand is too far from the line.
    pub off: bool,
}

/// A key that moves the aim.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum AimKey {
    /// So many seconds on, or back if below 0.
    By(i64),
    /// To the small mark after it, or to the one before.
    Mark(bool),
    /// To the start.
    Start,
    /// To the last second.
    End,
    /// A digit.
    Digit(u32),
    /// The last digit goes.
    Back,
}

/// Seconds on or back. Not below 0.
pub(crate) fn moved(second: u64, by: i64) -> u64 {
    let way = by.unsigned_abs();
    if by < 0 {
        second.saturating_sub(way)
    } else {
        second.saturating_add(way)
    }
}

impl Model {
    /// The second at which the chosen player is, or 0 if nobody knows.
    fn second_now(&self) -> u64 {
        match self.here() {
            Some(p) => match self.place(p) {
                Some(place) => seconds(place),
                None => 0,
            },
            None => 0,
        }
    }

    /// The length of the chosen piece and its last second.
    fn reach(&self) -> Option<(u64, u64)> {
        let Some(p) = self.here() else {
            return None;
        };
        match (p.length_s(), p.last_second()) {
            (Some(length), Some(last)) => Some((length, last)),
            _ => None,
        }
    }

    /// Begins to choose, where the player is now. Does nothing if that is not
    /// possible, or has begun.
    pub fn take_aim(&mut self) {
        if self.aim.is_some() {
            return;
        }
        let Some((_, last)) = self.reach() else {
            return;
        };
        let to = least(self.second_now(), last);
        let mut aim = None;
        if let Some(p) = self.here() {
            if p.can.seek && !p.closed {
                aim = Some(Aim {
                    player: p.id,
                    piece: p.piece,
                    to,
                    typed: Typed::nothing(),
                    moved: false,
                    before: None,
                    off: false,
                });
            }
        }
        self.aim = aim;
    }

    /// Nothing is chosen any more, and nothing was asked.
    pub fn drop_aim(&mut self) {
        self.aim = None;
    }

    /// A key moves the aim. Always to a second in the piece.
    pub fn aim_key(&mut self, key: AimKey) {
        let Some((length, last)) = self.reach() else {
            return;
        };
        let now = self.second_now();
        let Some(aim) = &mut self.aim else {
            return;
        };
        let typed = aim.typed;
        aim.typed = Typed::nothing();
        let to = match key {
            AimKey::By(by) => moved(aim.to, by),
            AimKey::Mark(up) => next_mark(aim.to, step_of_marks(length), up),
            AimKey::Start => 0,
            AimKey::End => last,
            AimKey::Digit(digit) => {
                aim.typed = typed.and(digit, length);
                aim.typed.seconds()
            }
            AimKey::Back => {
                aim.typed = typed.without_last();
                if aim.typed.count == 0 {
                    now
                } else {
                    aim.typed.seconds()
                }
            }
        };
        aim.to = least(to, last);
        aim.moved = true;
    }

    /// The hand takes the line, or moves on it: it is at `x` on a line from `from` to
    /// `to`. Too far off, the aim goes back to where it was.
    pub fn aim_hand(&mut self, first: bool, off: bool, x: i32, from: i32, to: i32) {
        let Some((length, last)) = self.reach() else {
            return;
        };
        let now = self.second_now();
        let Some(aim) = &mut self.aim else {
            return;
        };
        if first {
            aim.before = if aim.moved { Some(aim.to) } else { None };
        }
        aim.off = off;
        aim.typed = Typed::nothing();
        if off {
            aim.to = match aim.before {
                Some(before) => before,
                None => least(now, last),
            };
            aim.moved = aim.before.is_some();
            return;
        }
        aim.to = least(under_the_hand(x, from, to, length), last);
        aim.moved = true;
    }
}
