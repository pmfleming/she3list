//! What the owner has in the hand: a line on the battery, a handle on the line of idle
//! time, or a point of a picture that is being read. Nothing of it is asked for before it
//! is saved.

use crate::idle::{Hand, MOST, Pair, Step, is_soon, moved, pair, span, stepped, typed};
use crate::levels::{
    Line, Rule, level_rule, level_within, limits_rule, resume_within, stop_within,
};
use crate::model::Model;
use crate::seam::{Can, Levels, Want};
use crate::used::Sums;

/// Two limits in the hand. A number is `None` while its digits were taken away.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct LimitsDraft {
    /// The keys move stop, or else resume.
    pub stops: bool,
    /// Resume.
    pub resume: Option<u32>,
    /// Stop.
    pub stop: Option<u32>,
    /// The next digit begins a new number.
    pub fresh: bool,
    /// As they were.
    pub before: (u32, u32),
}

/// A level in the hand.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct LevelDraft {
    /// Which.
    pub line: Line,
    /// Where it is.
    pub at: Option<u32>,
    /// The next digit begins a new number.
    pub fresh: bool,
    /// As it was.
    pub before: u32,
}

/// A handle on the line of idle time.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct IdleDraft {
    /// The times when plugged in, or else those on battery.
    pub plugged: bool,
    /// The handle.
    pub hand: Hand,
    /// The times now.
    pub pair: Pair,
    /// The times when this handle was taken.
    pub from: Pair,
    /// The digits that were typed, if any.
    pub digits: Option<i64>,
    /// As they were.
    pub before: Pair,
}

/// What is in the hand.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Draft {
    /// A place of the history.
    Moment(usize),
    /// A line of the energy.
    App(usize),
    /// The limits.
    Limits(LimitsDraft),
    /// A level.
    Level(LevelDraft),
    /// Idle times.
    Idle(IdleDraft),
}

/// A key, as far as the pictures know it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Digit(u32),
    /// Takes the last digit away.
    Back,
}

/// The number after another digit, at most three of them.
fn digit(at: Option<u32>, fresh: bool, new: u32) -> Option<u32> {
    match at {
        Some(at) if !fresh => {
            if at >= 100 {
                Some(at)
            } else {
                Some(at.saturating_mul(10).saturating_add(new))
            }
        }
        _ => Some(new),
    }
}

/// The number without its last digit.
fn undigit(at: Option<u32>, fresh: bool) -> Option<u32> {
    match at {
        Some(at) if !fresh && at >= 10 => at.checked_div(10),
        _ => None,
    }
}

/// A number some steps up or down.
fn stepped_by(at: Option<u32>, up: bool, big: bool) -> u32 {
    let by = if big { 5 } else { 1 };
    let at = at.unwrap_or(0);
    if up {
        at.saturating_add(by)
    } else {
        at.saturating_sub(by)
    }
}

impl LimitsDraft {
    /// A key was pressed. Does it mean anything?
    fn key(&mut self, key: Key, big: bool) -> bool {
        match key {
            Key::Left | Key::Right => {
                self.stops = !self.stops;
                self.fresh = true;
            }
            Key::Up | Key::Down => {
                let up = key == Key::Up;
                self.fresh = true;
                if self.stops {
                    let at = stepped_by(self.stop, up, big);
                    self.stop = Some(stop_within(at, self.resume.unwrap_or(0)));
                } else {
                    let at = stepped_by(self.resume, up, big);
                    self.resume = Some(resume_within(at, self.stop.unwrap_or(100)));
                }
            }
            Key::Digit(new) => {
                if self.stops {
                    self.stop = digit(self.stop, self.fresh, new);
                } else {
                    self.resume = digit(self.resume, self.fresh, new);
                }
                self.fresh = false;
            }
            Key::Back => {
                if self.stops {
                    self.stop = undigit(self.stop, self.fresh);
                } else {
                    self.resume = undigit(self.resume, self.fresh);
                }
                self.fresh = false;
            }
            Key::Home | Key::End => return false,
        }
        true
    }
}

impl LevelDraft {
    fn key(&mut self, key: Key, big: bool, levels: &Levels) -> bool {
        match key {
            Key::Up | Key::Down => {
                let at = stepped_by(self.at, key == Key::Up, big);
                self.at = Some(level_within(self.line, at, levels));
                self.fresh = true;
            }
            Key::Digit(new) => {
                self.at = digit(self.at, self.fresh, new);
                self.fresh = false;
            }
            Key::Back => {
                self.at = undigit(self.at, self.fresh);
                self.fresh = false;
            }
            _ => return false,
        }
        true
    }
}

impl IdleDraft {
    /// Takes the other handle, or this one anew.
    fn take(&mut self, hand: Hand) {
        self.hand = hand;
        self.from = self.pair;
        self.digits = None;
    }

    /// Moves the handle to a time.
    fn move_to(&mut self, time: i64) {
        if self.digits.is_some() {
            self.take(self.hand);
        }
        self.pair = moved(self.from, self.hand, time);
    }

    fn step(&mut self, step: Step) {
        if let Some(to) = stepped(self.pair, self.hand, step) {
            self.move_to(to);
        }
    }

    fn key(&mut self, key: Key) -> bool {
        match key {
            Key::Up | Key::Down => match self.hand {
                Hand::Suspend => self.take(Hand::Hibernate),
                Hand::Hibernate => self.take(Hand::Suspend),
            },
            Key::Left => self.step(Step::Shorter),
            Key::Right => self.step(Step::Longer),
            Key::Home => self.step(Step::First),
            Key::End => self.step(Step::Never),
            Key::Digit(new) => {
                let digits = match self.digits {
                    Some(digits) if digits >= 10_000 => digits,
                    Some(digits) => digits.saturating_mul(10).saturating_add(new as i64),
                    None => {
                        self.from = self.pair;
                        new as i64
                    }
                };
                self.digits = Some(digits);
                self.pair = typed(self.from, self.hand, digits);
            }
            Key::Back => {
                let digits = match self.digits {
                    Some(digits) => digits.checked_div(10).unwrap_or(0),
                    None => {
                        self.from = self.pair;
                        0
                    }
                };
                self.digits = Some(digits);
                self.pair = typed(self.from, self.hand, digits);
            }
        }
        true
    }
}

impl Draft {
    /// The same with the old value. A place that is only read stays.
    pub fn unmoved(mut self) -> Draft {
        match &mut self {
            Draft::Limits(draft) => {
                draft.resume = Some(draft.before.0);
                draft.stop = Some(draft.before.1);
                draft.fresh = true;
            }
            Draft::Level(draft) => {
                draft.at = Some(draft.before);
                draft.fresh = true;
            }
            Draft::Idle(draft) => {
                draft.pair = draft.before;
                draft.from = draft.before;
                draft.digits = None;
            }
            Draft::Moment(_) | Draft::App(_) => {}
        }
        self
    }
}

impl Model {
    /// Takes the point of the history that is now. Without a battery there is no history.
    pub fn hold_moment(&mut self) {
        self.draft = if self.battery.is_some() {
            Some(Draft::Moment(self.present_place()))
        } else {
            None
        };
    }

    /// Takes the first line of the energy, if there is one.
    pub fn hold_app(&mut self) {
        self.draft = match self.sums() {
            Sums::Known(_) => Some(Draft::App(0)),
            _ => None,
        };
    }

    /// Takes one of the limits. While the battery is calibrated they are not in use.
    pub fn hold_limits(&mut self, stops: bool) {
        self.draft = match self.limits() {
            Some(limits) if !self.is_calibrating() => Some(Draft::Limits(LimitsDraft {
                stops,
                resume: Some(limits.resume),
                stop: Some(limits.stop),
                fresh: true,
                before: (limits.resume, limits.stop),
            })),
            _ => None,
        };
    }

    /// Where a level is as it was saved last.
    pub fn level_at(&self, line: Line) -> Option<u32> {
        match line {
            Line::Low => match self.levels() {
                Some(levels) => Some(levels.low.at),
                None => None,
            },
            Line::Critical => match self.levels() {
                Some(levels) => Some(levels.critical.at),
                None => None,
            },
            Line::Hibernate => match self.reserve() {
                Some(reserve) => Some(reserve.at),
                None => None,
            },
            Line::Stop => match self.limits() {
                Some(limits) => Some(limits.stop),
                None => None,
            },
            Line::Resume => match self.limits() {
                Some(limits) => Some(limits.resume),
                None => None,
            },
        }
    }

    /// Can this level be set at all?
    fn has_line(&self, line: Line) -> bool {
        let known = self.battery.is_some() && self.level_at(line).is_some();
        known && (line != Line::Hibernate || !self.cannot_hibernate())
    }

    /// Takes a line of the battery.
    pub fn hold_line(&mut self, line: Line) {
        match line {
            Line::Stop => self.hold_limits(true),
            Line::Resume => self.hold_limits(false),
            _ if !self.has_line(line) => self.draft = None,
            _ => {
                self.draft = match self.level_at(line) {
                    Some(at) => Some(Draft::Level(LevelDraft {
                        line,
                        at: Some(at),
                        fresh: true,
                        before: at,
                    })),
                    None => None,
                };
            }
        }
    }

    /// Takes a handle on the line of idle time.
    pub fn hold_idle(&mut self, plugged: bool, hand: Hand) {
        if !self.dozes() {
            return;
        }
        self.draft = match self.times() {
            Some(times) => {
                let now = pair(if plugged {
                    &times.plugged
                } else {
                    &times.battery
                });
                Some(Draft::Idle(IdleDraft {
                    plugged,
                    hand,
                    pair: now,
                    from: now,
                    digits: None,
                    before: now,
                }))
            }
            None => None,
        };
    }

    /// Lets go. Nothing is asked for.
    pub fn let_go(&mut self) {
        self.draft = None;
    }

    /// The old value is in the hand again.
    pub fn put_back(&mut self) {
        if let Some(draft) = &mut self.draft {
            *draft = draft.unmoved();
        }
    }

    /// A key for what is in the hand. Does it mean anything there?
    pub fn key(&mut self, key: Key, big: bool) -> bool {
        let Some(draft) = self.draft else {
            return false;
        };
        let mut next = draft;
        let used = match &mut next {
            Draft::Moment(place) => match self.walk(*place, key, big) {
                Some(to) => {
                    *place = to;
                    true
                }
                None => false,
            },
            Draft::App(place) => match self.read_on(*place, key) {
                Some(to) => {
                    *place = to;
                    true
                }
                None => false,
            },
            Draft::Limits(limits) => limits.key(key, big),
            Draft::Level(level) => match self.levels() {
                Some(levels) => level.key(key, big, &levels),
                None => false,
            },
            Draft::Idle(idle) => {
                let other = key == Key::Up || key == Key::Down;
                if other && self.cannot_hibernate() {
                    // There is no other handle.
                    true
                } else {
                    let used = idle.key(key);
                    if self.cannot_hibernate() {
                        idle.pair.more = idle.before.more;
                    }
                    used
                }
            }
        };
        self.draft = Some(next);
        used
    }

    /// The line of the energy a key goes to.
    fn read_on(&self, place: usize, key: Key) -> Option<usize> {
        let Sums::Known(sum) = self.sums() else {
            return None;
        };
        let last = sum.lines.len().saturating_sub(1);
        let to = match key {
            Key::Up => place.saturating_sub(1),
            Key::Down => place.saturating_add(1),
            Key::Home => 0,
            Key::End => last,
            _ => return None,
        };
        Some(if to > last { last } else { to })
    }

    /// The hand is over this line of the energy.
    pub fn point_at_app(&mut self, place: usize) {
        if let (Some(Draft::App(_)), Sums::Known(sum)) = (self.draft, self.sums()) {
            if place < sum.rows {
                self.draft = Some(Draft::App(place));
            }
        }
    }

    /// The hand is over this place of the history.
    pub fn point_at_moment(&mut self, place: usize) {
        if let Some(Draft::Moment(_)) = self.draft {
            if place < self.places() {
                self.draft = Some(Draft::Moment(place));
            }
        }
    }

    /// The hand has moved a line of the battery to this charge.
    pub fn drag_line(&mut self, percent: u32) {
        let levels = self.levels();
        match &mut self.draft {
            Some(Draft::Limits(draft)) => {
                draft.fresh = true;
                if draft.stops {
                    let resume = draft.resume.unwrap_or(draft.before.0);
                    draft.resume = Some(resume);
                    draft.stop = Some(stop_within(percent, resume));
                } else {
                    let stop = draft.stop.unwrap_or(draft.before.1);
                    draft.stop = Some(stop);
                    draft.resume = Some(resume_within(percent, stop));
                }
            }
            Some(Draft::Level(draft)) => {
                if let Some(levels) = levels {
                    draft.at = Some(level_within(draft.line, percent, &levels));
                    draft.fresh = true;
                }
            }
            _ => {}
        }
    }

    /// The hand has moved a handle to this many minutes; 0 is never.
    pub fn drag_idle(&mut self, minutes: u32) {
        let cannot = self.cannot_hibernate();
        if let Some(Draft::Idle(draft)) = &mut self.draft {
            draft.move_to(minutes as i64);
            if cannot {
                draft.pair.more = draft.before.more;
            }
        }
    }

    /// The next digit begins a new number.
    pub fn type_anew(&mut self) {
        match &mut self.draft {
            Some(Draft::Limits(draft)) => draft.fresh = true,
            Some(Draft::Level(draft)) => draft.fresh = true,
            Some(Draft::Idle(draft)) => {
                let hand = draft.hand;
                draft.take(hand);
            }
            _ => {}
        }
    }

    /// Can the computer not hibernate at all?
    pub fn cannot_hibernate(&self) -> bool {
        match &self.sleep {
            Some(sleep) => sleep.hibernate == Can::No,
            None => true,
        }
    }

    /// Why what is in the hand cannot be saved.
    pub fn rule(&self) -> Option<Rule> {
        match &self.draft {
            Some(Draft::Limits(draft)) => limits_rule(draft.resume, draft.stop),
            Some(Draft::Level(draft)) => match self.levels() {
                Some(levels) => level_rule(draft.line, draft.at, &levels),
                None => Some(Rule::NeedsNumber),
            },
            Some(Draft::Idle(draft)) => {
                let pair = draft.pair;
                let late = !is_soon(pair) && draft.pair != draft.before && !self.cannot_hibernate();
                if pair.suspend > MOST || pair.more > MOST || late {
                    Some(Rule::SevenDays)
                } else if pair.suspend < 0 || pair.more < 0 {
                    Some(Rule::Order)
                } else if pair.more > 0 && pair.more != draft.before.more && self.cannot_hibernate()
                {
                    Some(Rule::Cannot)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Is what is in the hand something else than what was saved last?
    pub fn is_changed(&self) -> bool {
        match &self.draft {
            Some(Draft::Limits(draft)) => {
                draft.resume != Some(draft.before.0) || draft.stop != Some(draft.before.1)
            }
            Some(Draft::Level(draft)) => draft.at != Some(draft.before),
            Some(Draft::Idle(draft)) => draft.pair != draft.before,
            _ => false,
        }
    }

    /// What saving asks for. `None` if nothing is in the hand, if nothing has changed, or
    /// if it cannot be.
    pub fn draft_want(&self) -> Option<Want> {
        if self.rule().is_some() || !self.is_changed() {
            return None;
        }
        match &self.draft {
            Some(Draft::Limits(draft)) => match (draft.resume, draft.stop) {
                (Some(resume), Some(stop)) => Some(Want::Limits(self.pack, resume, stop)),
                _ => None,
            },
            Some(Draft::Level(draft)) => {
                let Some(at) = draft.at else {
                    return None;
                };
                if draft.line == Line::Hibernate {
                    let Some(mut reserve) = self.reserve() else {
                        return None;
                    };
                    reserve.at = at;
                    return Some(Want::Reserve(reserve));
                }
                let Some(mut levels) = self.levels() else {
                    return None;
                };
                if draft.line == Line::Low {
                    levels.low.at = at;
                } else {
                    levels.critical.at = at;
                }
                Some(Want::Levels(levels))
            }
            Some(Draft::Idle(draft)) => {
                let (Some(mut times), Some(span)) = (self.times(), span(draft.pair)) else {
                    return None;
                };
                if draft.plugged {
                    times.plugged = span;
                } else {
                    times.battery = span;
                }
                Some(Want::Idle(times))
            }
            _ => None,
        }
    }

    /// Where a line is, with the number in the hand if that can be.
    pub fn line_at(&self, line: Line) -> Option<u32> {
        let told = self.level_at(line);
        if self.rule().is_some() {
            return told;
        }
        match &self.draft {
            Some(Draft::Limits(draft)) if line == Line::Stop => draft.stop,
            Some(Draft::Limits(draft)) if line == Line::Resume => draft.resume,
            Some(Draft::Level(draft)) if draft.line == line => draft.at,
            _ => told,
        }
    }

    /// The line that is in the hand.
    pub fn line_held(&self) -> Option<Line> {
        match &self.draft {
            Some(Draft::Limits(draft)) => Some(if draft.stops {
                Line::Stop
            } else {
                Line::Resume
            }),
            Some(Draft::Level(draft)) => Some(draft.line),
            _ => None,
        }
    }

    /// What is in the hand hears what holds now. A number that nobody has moved follows it,
    /// one that was moved stays, and the old value that comes back is the new one.
    fn follow_draft(&mut self) {
        let Some(mut draft) = self.draft else {
            return;
        };
        let still = !self.is_changed();
        match &mut draft {
            Draft::Limits(it) => {
                if let Some(limits) = self.limits() {
                    it.before = (limits.resume, limits.stop);
                    if still {
                        (it.resume, it.stop) = (Some(limits.resume), Some(limits.stop));
                    }
                }
            }
            Draft::Level(it) => {
                if let Some(at) = self.level_at(it.line) {
                    it.before = at;
                    if still {
                        it.at = Some(at);
                    }
                }
            }
            Draft::Idle(it) => {
                if let Some(times) = self.times() {
                    it.before = pair(if it.plugged {
                        &times.plugged
                    } else {
                        &times.battery
                    });
                    if still && it.pair != it.before {
                        (it.pair, it.from) = (it.before, it.before);
                        it.digits = None;
                    }
                }
            }
            Draft::Moment(_) | Draft::App(_) => {}
        }
        self.draft = Some(draft);
    }

    /// Drops what is in the hand if it is about something that is gone.
    pub(crate) fn settle_draft(&mut self) {
        let stays = match &self.draft {
            None => true,
            Some(Draft::Moment(_)) => self.battery.is_some(),
            Some(Draft::App(place)) => match self.sums() {
                Sums::Known(sum) => *place < sum.lines.len(),
                _ => false,
            },
            Some(Draft::Limits(_)) => self.limits().is_some() && !self.is_calibrating(),
            Some(Draft::Level(draft)) => self.has_line(draft.line),
            Some(Draft::Idle(_)) => self.dozes(),
        };
        if !stays {
            self.draft = None;
        }
        self.follow_draft();
        if let Some(Draft::Moment(place)) = self.draft {
            let last = self.places().saturating_sub(1);
            if place > last {
                self.draft = Some(Draft::Moment(last));
            }
        }
    }
}
