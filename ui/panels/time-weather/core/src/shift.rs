//! What the page shows instead of now: a moved time, or a day. Nothing here is asked of
//! the daemon.

use crate::date::{DAY, HOUR, Minute, ceil, day_of, floor, local, moment, round};
use crate::model::{Model, Tab};
use crate::seam::{Clock, Told};
use crate::show::{Why, Word};
use crate::sky::{days, end, has_hours, last_hour};

/// The time can be moved this far, in minutes.
pub const REACH: i64 = DAY - 1;
/// The hand and the arrows move the time by so many minutes.
pub const STEP: i64 = 15;

/// What the page shows instead of now.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Shift {
    /// A moment that lies ahead.
    pub at: Option<Minute>,
    /// A day there, counted from 1970. Only the Weather tab knows it.
    pub day: Option<i64>,
}

impl Shift {
    /// Now.
    pub fn none() -> Shift {
        Shift {
            at: None,
            day: None,
        }
    }

    /// Is it now?
    pub fn is_now(&self) -> bool {
        self.at.is_none() && self.day.is_none()
    }

    /// A moment.
    pub fn at(at: Minute) -> Shift {
        Shift {
            at: Some(at),
            day: None,
        }
    }
}

/// The digits of a time that is being typed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Typed {
    /// The digits as one number.
    pub number: u32,
    /// How many there are, zeros in front included. 0 to 4.
    pub count: u32,
    /// What was shown before the first of them.
    pub before: Option<Minute>,
    /// Why they lead to no time.
    pub bad: Option<Bad>,
}

/// Why digits lead to no time.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Bad {
    /// No clock shows this.
    NoTime,
    /// It is this time now.
    IsNow(u32),
    /// The clocks change before this time.
    ClockChanges(u32),
    /// Nothing is known of the weather at this time.
    NotKnown(u32),
}

impl Typed {
    /// Nothing was typed.
    pub fn nothing() -> Typed {
        Typed {
            number: 0,
            count: 0,
            before: None,
            bad: None,
        }
    }

    /// The time of day that the digits mean: one or two are hours, three are `930` or
    /// `12:3`, four are all of it. `None` if no clock shows that.
    pub fn time(&self) -> Option<u32> {
        let (hour, minute) = if self.count < 3 {
            (self.number, 0)
        } else if self.count == 3 {
            let (front, last) = split(self.number, 10);
            if front < 24 && last < 6 {
                (front, last.saturating_mul(10))
            } else {
                split(self.number, 100)
            }
        } else {
            split(self.number, 100)
        };
        if hour > 23 || minute > 59 {
            return None;
        }
        Some(hour.saturating_mul(60).saturating_add(minute))
    }
}

/// How often `by` goes into `a`, and what is left.
fn split(a: u32, by: u32) -> (u32, u32) {
    match (a.checked_div(by), a.checked_rem(by)) {
        (Some(times), Some(left)) => (times, left),
        _ => (0, 0),
    }
}

/// A key that moves the time.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum MoveKey {
    /// The arrow to the right (`on`) or to the left, `far` with Shift.
    Along {
        /// To the right.
        on: bool,
        /// With Shift.
        far: bool,
    },
    /// The arrow up.
    Up,
    /// The arrow down.
    Down,
    /// Now, or the first day.
    First,
    /// The last moment, or the last day.
    Last,
    /// A digit.
    Digit(u32),
    /// The sign between hours and minutes.
    Colon,
    /// The last digit goes.
    Back,
}

/// Where the hand or the pointer is on the picture of the weather.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Hit {
    /// Over this moment.
    Moment(Minute),
    /// Over this day.
    Day(i64),
}

/// The hand has the picture.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Hand {
    /// What was shown when it came.
    pub from: Shift,
    /// It has moved.
    pub moved: bool,
}

/// The smaller one.
fn least(a: i64, b: i64) -> i64 {
    if a < b { a } else { b }
}

/// Keeps a day in the list of days.
fn inside(day: i64, first: i64, last: i64) -> i64 {
    if day < first {
        first
    } else if day > last {
        last
    } else {
        day
    }
}

impl Model {
    /// The clock of the chosen place.
    pub(crate) fn clock(&self) -> Option<Clock> {
        match self.this() {
            Some(city) => city.told.clock,
            None => None,
        }
    }

    /// What was told of the chosen place.
    fn told(&self) -> Option<&Told> {
        match self.this() {
            Some(city) => Some(&city.told),
            None => None,
        }
    }

    /// The last moment that can be shown for the chosen place.
    pub fn last_moment(&self) -> Option<Minute> {
        let Some(clock) = self.clock() else {
            return None;
        };
        let last = self.minute().saturating_add(REACH);
        match clock.until {
            Some(until) => Some(least(last, until.saturating_sub(1))),
            None => Some(last),
        }
    }

    /// The last moment that the open tab can show.
    fn last_here(&self) -> Option<Minute> {
        let Some(last) = self.last_moment() else {
            return None;
        };
        if self.tab == Tab::Weather {
            if let Some(told) = self.told() {
                if has_hours(told, self.minute()) {
                    if let Some(end) = end(told) {
                        return Some(least(last, end.saturating_sub(1)));
                    }
                }
            }
        }
        Some(last)
    }

    /// The seven days of the chosen place: the first and the last.
    fn reach_of_days(&self) -> Option<(i64, i64)> {
        let Some(told) = self.told() else {
            return None;
        };
        let days = days(told, self.minute());
        match (days.get(0), days.get(days.len().saturating_sub(1))) {
            (Some(first), Some(last)) => Some((first.day, last.day)),
            _ => None,
        }
    }

    /// What the page shows: what the pointer is over, or the moved time, or now.
    pub fn shown(&self) -> Shift {
        match self.look {
            Some(look) => look,
            None => self.shift,
        }
    }

    /// The moment that the page shows.
    pub fn moment(&self) -> Minute {
        match self.shown().at {
            Some(at) => at,
            None => self.minute(),
        }
    }

    /// Shows a moment, or the nearest one that can be shown. One that is over is now.
    fn go(&mut self, at: Option<Minute>) {
        self.shift.at = match (at, self.last_here()) {
            (Some(at), Some(last)) if at > self.minute() => {
                let at = least(at, last);
                if at > self.minute() { Some(at) } else { None }
            }
            _ => None,
        };
    }

    /// What is shown must be possible: time has passed, another place is chosen, or
    /// something else is known of it.
    pub(crate) fn settle(&mut self) {
        let now = self.minute();
        let last = self.last_moment();
        self.shift = settled(self.shift, now, last);
        if let Some(before) = self.before {
            self.before = Some(settled(before, now, last));
        }
        if let Some(hand) = self.hand {
            self.hand = Some(Hand {
                from: settled(hand.from, now, last),
                moved: hand.moved,
            });
        }
        if let Some(look) = self.look {
            self.look = Some(settled(look, now, last));
        }
        if let Some(at) = self.typed.before {
            if at <= now {
                self.typed.before = None;
            }
        }
        if let Some(day) = self.shift.day {
            let fine = match self.reach_of_days() {
                Some((first, last)) => day >= first && day <= last,
                None => false,
            };
            if !fine {
                self.shift.day = None;
            }
        }
    }

    /// The picture is opened. What it shows now comes back with Escape.
    pub fn take(&mut self) {
        if self.before.is_none() {
            self.before = Some(self.shift);
        }
        self.typed = Typed::nothing();
        self.look = None;
    }

    /// What is shown stays.
    pub fn keep(&mut self) {
        self.before = None;
        self.typed = Typed::nothing();
    }

    /// What was shown before comes back.
    pub fn give_back(&mut self) {
        if let Some(before) = self.before {
            self.shift = before;
        }
        self.before = None;
        self.hand = None;
        self.typed = Typed::nothing();
        self.settle();
    }

    /// The page shows now.
    pub fn back_to_now(&mut self) {
        self.shift = Shift::none();
        if self.before.is_some() {
            self.before = Some(Shift::none());
        }
        self.look = None;
        self.typed = Typed::nothing();
    }

    /// Another tab is opened. A day belongs to the Weather tab only.
    pub fn open_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.shift.day = None;
        if let Some(before) = &mut self.before {
            before.day = None;
        }
        self.hand = None;
        self.look = None;
        self.typed = Typed::nothing();
    }

    /// A key moves the time, or the day. What there is to say about it, if anything.
    pub fn move_key(&mut self, key: MoveKey) -> Option<Word> {
        self.look = None;
        match key {
            MoveKey::Digit(digit) => {
                self.shift.day = None;
                self.type_digit(digit);
                return None;
            }
            MoveKey::Colon => {
                // `9:` is as good as `09`.
                if self.typed.count == 1 {
                    self.typed.count = 2;
                }
                return None;
            }
            MoveKey::Back => {
                self.type_back();
                return None;
            }
            _ => {}
        }
        self.typed = Typed::nothing();
        if self.tab == Tab::Weather {
            self.move_in_weather(key)
        } else {
            self.move_in_time(key)
        }
    }

    /// The keys on the Time tab.
    fn move_in_time(&mut self, key: MoveKey) -> Option<Word> {
        let Some(clock) = self.clock() else {
            return None;
        };
        let was = self.moment();
        let shown = local(was, clock.offset);
        let mut back = false;
        let to = match key {
            MoveKey::Along { on, far } => {
                let step = if far { HOUR } else { STEP };
                back = !on;
                moment(stepped(shown, on, step, step), clock.offset)
            }
            MoveKey::Up => was.saturating_add(HOUR),
            MoveKey::Down => {
                back = true;
                was.saturating_sub(HOUR)
            }
            MoveKey::Last => was.saturating_add(DAY),
            _ => self.minute(),
        };
        if back && self.shift.at.is_none() {
            return Some(Word::Why(Why::IsNow));
        }
        self.go(Some(to));
        None
    }

    /// The keys on the Weather tab.
    fn move_in_weather(&mut self, key: MoveKey) -> Option<Word> {
        let Some(clock) = self.clock() else {
            return None;
        };
        let reach = self.reach_of_days();
        match key {
            MoveKey::Up => {
                self.shift.day = None;
                return None;
            }
            MoveKey::Down => {
                let Some((first, last)) = reach else {
                    return Some(Word::Why(Why::NoDays));
                };
                if self.shift.day.is_none() {
                    let day = day_of(local(self.moment(), clock.offset));
                    self.shift.day = Some(inside(day, first, last));
                }
                return None;
            }
            _ => {}
        }
        if let (Some(day), Some((first, last))) = (self.shift.day, reach) {
            let to = match key {
                MoveKey::First => first,
                MoveKey::Last => last,
                MoveKey::Along { on: true, .. } => day.saturating_add(1),
                _ => day.saturating_sub(1),
            };
            self.shift.day = Some(inside(to, first, last));
            return None;
        }
        let now = self.minute();
        let mut last = None;
        if let Some(told) = self.told() {
            if has_hours(told, now) {
                last = last_hour(told);
            }
        }
        let Some(last) = last else {
            return Some(Word::Why(Why::NoHours));
        };
        let was = self.moment();
        let shown = local(was, clock.offset);
        match key {
            MoveKey::First => self.go(None),
            MoveKey::Last => self.go(Some(last)),
            MoveKey::Along { on, far } => {
                if !on && self.shift.at.is_none() {
                    return Some(Word::Why(Why::IsNow));
                }
                if on && was >= last {
                    return self.word_for_the_end();
                }
                let far = if far { HOUR.saturating_mul(3) } else { HOUR };
                let to = moment(stepped(shown, on, HOUR, far), clock.offset);
                self.go(Some(least(to, last)));
            }
            _ => {}
        }
        None
    }

    /// Why the hours go no further.
    fn word_for_the_end(&self) -> Option<Word> {
        let Some(clock) = self.clock() else {
            return None;
        };
        let mut known = None;
        if let Some(told) = self.told() {
            known = end(told);
        }
        match (known, clock.until) {
            (Some(end), Some(until)) if until < end => Some(Word::Why(Why::ClockChanges(
                crate::date::time_of(local(until, clock.offset)),
            ))),
            (Some(end), _) => Some(Word::Why(Why::NothingAfter(crate::sky::when(
                clock,
                self.minute(),
                end,
            )))),
            _ => None,
        }
    }

    /// Another digit of a time.
    fn type_digit(&mut self, digit: u32) {
        if digit > 9 {
            return;
        }
        if self.typed.count == 0 {
            self.typed.before = self.shift.at;
        }
        if self.typed.count >= 4 {
            self.typed.count = 0;
            self.typed.number = 0;
        }
        self.typed.number = self.typed.number.saturating_mul(10).saturating_add(digit);
        self.typed.count = self.typed.count.saturating_add(1);
        self.go_to_typed();
    }

    /// The last digit goes.
    fn type_back(&mut self) {
        if self.typed.count == 0 {
            return;
        }
        self.typed.number = split(self.typed.number, 10).0;
        self.typed.count = self.typed.count.saturating_sub(1);
        if self.typed.count == 0 {
            let before = self.typed.before;
            self.typed = Typed::nothing();
            self.go(before);
            return;
        }
        self.go_to_typed();
    }

    /// Goes to the next moment at which the clocks show what was typed, or notes why
    /// that is not possible.
    fn go_to_typed(&mut self) {
        self.typed.bad = None;
        let Some(clock) = self.clock() else {
            return;
        };
        let Some(time) = self.typed.time() else {
            self.typed.bad = Some(Bad::NoTime);
            return;
        };
        let now = local(self.minute(), clock.offset);
        let mut to = floor(now, DAY).saturating_add(time as i64);
        if to <= now {
            to = to.saturating_add(DAY);
        }
        let to = moment(to, clock.offset);
        let (last, here) = match (self.last_moment(), self.last_here()) {
            (Some(last), Some(here)) => (last, here),
            _ => return,
        };
        if to <= here {
            self.go(Some(to));
            return;
        }
        let changed = match clock.until {
            Some(until) => to >= until,
            None => false,
        };
        self.typed.bad = Some(if to <= last {
            Bad::NotKnown(time)
        } else if changed {
            Bad::ClockChanges(time)
        } else {
            Bad::IsNow(time)
        });
    }

    // ---- The hand and the pointer ----

    /// The hand takes the picture.
    pub fn grab(&mut self) {
        self.hand = Some(Hand {
            from: self.shift,
            moved: false,
        });
        self.look = None;
        self.typed = Typed::nothing();
    }

    /// The hand has turned the day by so many minutes since it took it.
    pub fn roll(&mut self, by: i64) {
        let (Some(hand), Some(clock)) = (self.hand, self.clock()) else {
            return;
        };
        self.hand = Some(Hand {
            from: hand.from,
            moved: true,
        });
        let from = match hand.from.at {
            Some(at) => at,
            None => self.minute(),
        };
        let to = local(from, clock.offset).saturating_add(by);
        self.go(Some(moment(round(to, STEP), clock.offset)));
    }

    /// The hand has moved along the hours or the days. `None`: it is off the picture, and
    /// what was there before is shown again.
    pub fn drag_to(&mut self, hit: Option<Hit>) {
        let Some(hand) = self.hand else {
            return;
        };
        self.hand = Some(Hand {
            from: hand.from,
            moved: true,
        });
        match hit {
            Some(hit) => self.shift = self.of(hit),
            None => self.shift = hand.from,
        }
    }

    /// The hand lets go of the picture. If it has moved, what was there before is shown
    /// again. A press without moving holds what it is on, or lets go of that day.
    pub fn let_go(&mut self, hit: Option<Hit>) -> Option<Word> {
        let Some(hand) = self.hand.take() else {
            return None;
        };
        self.shift = hand.from;
        self.before = None;
        if hand.moved {
            self.settle();
            return None;
        }
        let Some(hit) = hit else {
            return None;
        };
        if let Hit::Moment(at) = hit {
            let mut last = None;
            if let Some(told) = self.told() {
                last = last_hour(told);
            }
            if let Some(last) = last {
                if at >= last.saturating_add(HOUR) {
                    return self.word_for_the_end();
                }
            }
        }
        let to = self.of(hit);
        self.shift = if to.day.is_some() && to.day == hand.from.day {
            Shift {
                at: hand.from.at,
                day: None,
            }
        } else {
            to
        };
        None
    }

    /// The pointer is over an hour or a day, or over nothing any more.
    pub fn point(&mut self, hit: Option<Hit>) {
        self.look = None;
        if self.hand.is_some() || self.before.is_some() {
            return;
        }
        if let Some(hit) = hit {
            let look = self.of(hit);
            if look != self.shift {
                self.look = Some(look);
            }
        }
    }

    /// The hour or the day that is meant. A held moment stays behind a day.
    fn of(&self, hit: Hit) -> Shift {
        match hit {
            // The other tab knows no days.
            Hit::Day(day) => Shift {
                at: self.shift.at,
                day: if self.tab == Tab::Weather {
                    Some(day)
                } else {
                    None
                },
            },
            Hit::Moment(at) => {
                let (Some(clock), Some(told)) = (self.clock(), self.told()) else {
                    return Shift::none();
                };
                let mut to = crate::sky::hour_begins(clock, at);
                match (last_hour(told), self.last_moment()) {
                    (Some(hour), Some(last)) => to = least(to, least(hour, last)),
                    _ => return Shift::none(),
                }
                if to <= self.minute() {
                    Shift::none()
                } else {
                    Shift::at(to)
                }
            }
        }
    }
}

/// What can still be shown of it.
fn settled(shift: Shift, now: Minute, last: Option<Minute>) -> Shift {
    let fine = match (shift.at, last) {
        (Some(at), Some(last)) => at > now && at <= last,
        _ => false,
    };
    Shift {
        at: if fine { shift.at } else { None },
        day: shift.day,
    }
}

/// The next local minute that `by` divides, or the one before; `far` beyond that.
fn stepped(shown: i64, on: bool, by: i64, far: i64) -> i64 {
    if on {
        floor(shown, by).saturating_add(far)
    } else {
        ceil(shown, by).saturating_sub(far)
    }
}
