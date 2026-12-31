//! The history, on an axis that has only the time in which the computer was in use.
//!
//! Every place on that axis is told as the time in use *before now*, in milliseconds: 0 is
//! now, and more is longer ago.

use crate::charge::{Ahead, OLD};
use crate::clock::{DAY, HOUR, MINUTE, day_of, local, share, within};
use crate::draft::Key;
use crate::model::{Kind, Model, PAST_MS, Service};
use crate::news::Turn;
use crate::seam::{Point, Want};

/// Now stands no farther behind the last point than this.
pub const GAP: i64 = 1_200_000;
/// So many points of a history are kept at most. The daemon makes one every quarter of an
/// hour, which are 672 of a week.
pub const POINTS: usize = 1_500;
/// The axis is at least so long.
pub const LEAST: i64 = HOUR;
/// The flow that the bars reach the edge with, in milliwatts.
pub const STRONG: i64 = 60_000;

/// How much of the history is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Range {
    /// Six hours in use.
    Hours,
    /// A day in use.
    Day,
    /// Seven days in use.
    Week,
}

/// A place one can stand on.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Spot {
    /// A reading.
    Point {
        /// How long ago, in use.
        ago: i64,
        /// When.
        at: i64,
        /// The charge.
        percent: u32,
        /// The flow.
        flow: Option<i64>,
    },
    /// The time in which it was off.
    Off {
        /// How long ago, in use.
        ago: i64,
        /// From this moment.
        from: i64,
        /// Until this one.
        to: i64,
        /// The charge before.
        was: u32,
        /// The charge after.
        is: u32,
    },
    /// Something that comes.
    Ahead(Ahead),
}

/// A bar of the flow.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Bar {
    /// It begins so long ago, in use.
    pub from: i64,
    /// And ends so long ago.
    pub to: i64,
    /// Milliwatts, more than 0 for what went in.
    pub flow: i64,
}

/// A moment that has a line at the axis.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Tick {
    /// How long ago, in use.
    pub ago: i64,
    /// Its time.
    pub at: i64,
    /// A day begins.
    pub day: bool,
}

/// How much time in use a range has.
pub fn span_of(range: Range) -> i64 {
    match range {
        Range::Hours => 6_i64.saturating_mul(HOUR),
        Range::Day => DAY,
        Range::Week => 7_i64.saturating_mul(DAY),
    }
}

/// How much of it one bar tells of.
fn bin_of(range: Range) -> i64 {
    match range {
        Range::Hours => 15_i64.saturating_mul(MINUTE),
        Range::Day => 30_i64.saturating_mul(MINUTE),
        Range::Week => 4_i64.saturating_mul(HOUR),
    }
}

/// How long ago a spot is. What comes is not ago.
pub fn ago_of(spot: &Spot) -> i64 {
    match spot {
        Spot::Point { ago, .. } | Spot::Off { ago, .. } => *ago,
        Spot::Ahead(_) => 0,
    }
}

/// The points that are kept of these, which are in their order: those that the longest window
/// can show, with the one before it, from which the line comes; and of more than [`POINTS`]
/// only every second or third one and so on, with the last one always.
pub fn thinned(all: Vec<Point>) -> Vec<Point> {
    let Some(last) = all.last() else {
        return all;
    };
    let begins = last.used.saturating_sub(span_of(Range::Week));
    let mut first: usize = 0;
    while let Some(next) = all.get(first.saturating_add(1)) {
        if next.used >= begins {
            break;
        }
        first = first.saturating_add(1);
    }
    let count = all.len().saturating_sub(first);
    if first == 0 && count <= POINTS {
        return all;
    }
    // One of so many is kept, counted from the last one.
    let each = count.saturating_sub(1).checked_div(POINTS).unwrap_or(0);
    let each = each.saturating_add(1);
    let mut kept: Vec<Point> = Vec::new();
    // It was off since the point that was kept last.
    let mut off = false;
    let mut i = first;
    while let Some(point) = all.get(i) {
        if !point.follows {
            off = true;
        }
        let behind = all.len().saturating_sub(1).saturating_sub(i);
        if behind.checked_rem(each) == Some(0) {
            let mut point = *point;
            point.follows = !off;
            kept.push(point);
            off = false;
        }
        i = i.saturating_add(1);
    }
    kept
}

/// The readings that count, see [`Model::reading`].
struct Readings {
    /// So many of the points that were told.
    count: usize,
    /// The present one, which comes after them.
    last: Option<Point>,
}

/// Flows in one direction.
struct Flows {
    sum: i64,
    count: i64,
}

impl Flows {
    fn none() -> Flows {
        Flows { sum: 0, count: 0 }
    }

    fn add(&mut self, flow: i64) {
        self.sum = self.sum.saturating_add(flow);
        self.count = self.count.saturating_add(1);
    }
}

/// What there is of a history.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Recorded {
    /// It is there.
    Known,
    /// It was told, and is empty.
    Nothing,
    /// It is asked for the first time.
    Reading,
    /// It did not come.
    NotKnown,
}

impl Model {
    /// Shows another range.
    pub fn look_back(&mut self, range: Range) {
        self.range = range;
        self.settle_draft();
    }

    /// The moment that the present reading counts for: now, or when it was read if that is
    /// long ago.
    fn present(&self) -> i64 {
        match &self.battery {
            Some(battery) if self.age() >= OLD => battery.read,
            _ => self.now.utc,
        }
    }

    /// The time in use at a moment after the last point.
    fn used_at_moment(&self, last: &Point, at: i64) -> i64 {
        let more = within(at.saturating_sub(last.at), 0, GAP);
        last.used.saturating_add(more)
    }

    /// How many of the points count, and the present reading that comes after them. Those
    /// later than the present one are left out. Nothing is copied: a week has many points,
    /// and this is asked for with every drawing.
    fn readings(&self) -> Readings {
        let none = Readings {
            count: 0,
            last: None,
        };
        let (Some(battery), Some(past)) = (&self.battery, &self.past) else {
            return none;
        };
        let present = self.present();
        let mut count = past.len();
        while count > 0 {
            match past.get(count.saturating_sub(1)) {
                Some(point) if point.at > present => count = count.saturating_sub(1),
                _ => break,
            }
        }
        if count == 0 {
            return none;
        }
        let Some(last) = past.get(count.saturating_sub(1)) else {
            return none;
        };
        let same = last.at == present;
        Readings {
            count: if same { count.saturating_sub(1) } else { count },
            last: Some(Point {
                at: present,
                used: self.used_at_moment(last, present),
                percent: battery.percent,
                flow: battery.flow,
                follows: if same { last.follows } else { true },
            }),
        }
    }

    /// One of the readings: the oldest is the first, and the present one the last.
    fn reading(&self, all: &Readings, place: usize) -> Option<Point> {
        if place == all.count {
            return all.last;
        }
        match &self.past {
            Some(past) if place < all.count => match past.get(place) {
                Some(point) => Some(*point),
                None => None,
            },
            _ => None,
        }
    }

    /// The first reading that is within the window. If there is none, how many there are.
    fn first_of(&self, all: &Readings) -> usize {
        let now = self.used_now(all);
        let range = span_of(self.range);
        let mut place = 0;
        while let Some(point) = self.reading(all, place) {
            if now.saturating_sub(point.used) <= range {
                break;
            }
            place = place.saturating_add(1);
        }
        place
    }

    /// The time in use up to now. It is after the last reading if that is old.
    fn used_now(&self, all: &Readings) -> i64 {
        match &all.last {
            Some(last) => self.used_at_moment(last, self.now.utc),
            None => 0,
        }
    }

    /// How long the axis is, in milliseconds in use.
    pub fn width(&self) -> i64 {
        let readings = self.readings();
        let range = span_of(self.range);
        match self.reading(&readings, 0) {
            Some(first) => {
                let all = self.used_now(&readings).saturating_sub(first.used);
                within(all, LEAST, range)
            }
            None => range,
        }
    }

    /// What is known of the past.
    pub fn recorded(&self) -> Recorded {
        if self.readings().last.is_some() {
            Recorded::Known
        } else if self.past.is_some() {
            Recorded::Nothing
        } else if self.past_failed.is_some() {
            Recorded::NotKnown
        } else {
            Recorded::Reading
        }
    }

    /// When a history that did not come has to be asked for again. `None` if it came, if it
    /// is being asked for, or if nobody looks.
    pub fn past_at(&self) -> Option<u64> {
        let looks = self.open && self.service == Service::Well && self.gone.is_none();
        if !looks || self.battery.is_none() || self.is_busy(Kind::Past) {
            return None;
        }
        match self.past_failed {
            Some(at) => Some(at.saturating_add(PAST_MS)),
            None => None,
        }
    }

    /// Asks for the history again if it is time for that.
    pub(crate) fn look_at_past(&mut self, turn: &mut Turn) {
        if let Some(at) = self.past_at() {
            if self.now.ms >= at {
                self.fetch(Want::Past, turn);
            }
        }
    }

    /// The time in which it was off before this reading, if that is shown.
    fn off_before(&self, all: &Readings, first: usize, place: usize) -> Option<Spot> {
        if place <= first {
            return None;
        }
        let before = self.reading(all, place.saturating_sub(1));
        match (before, self.reading(all, place)) {
            (Some(before), Some(point)) if !point.follows => Some(Spot::Off {
                ago: self.used_now(all).saturating_sub(point.used),
                from: before.at,
                to: point.at,
                was: before.percent,
                is: point.percent,
            }),
            _ => None,
        }
    }

    /// The places of the past, the oldest first. The last one is now, or the old reading.
    pub fn spots(&self) -> Vec<Spot> {
        let all = self.readings();
        let now = self.used_now(&all);
        let first = self.first_of(&all);
        let mut spots: Vec<Spot> = Vec::new();
        let mut i = first;
        while let Some(point) = self.reading(&all, i) {
            if let Some(off) = self.off_before(&all, first, i) {
                spots.push(off);
            }
            spots.push(Spot::Point {
                ago: now.saturating_sub(point.used),
                at: point.at,
                percent: point.percent,
                flow: point.flow,
            });
            i = i.saturating_add(1);
        }
        spots
    }

    /// How many places the past has.
    fn past_places(&self) -> usize {
        let all = self.readings();
        let first = self.first_of(&all);
        let mut count: usize = 0;
        let mut i = first;
        while self.reading(&all, i).is_some() {
            let off = self.off_before(&all, first, i).is_some();
            count = count.saturating_add(if off { 2 } else { 1 });
            i = i.saturating_add(1);
        }
        count
    }

    /// The line of the charge: how long ago, and hundredths of a per cent. It begins at the
    /// left edge if there is something before it.
    pub fn line(&self) -> Vec<(i64, i64)> {
        let readings = self.readings();
        let now = self.used_now(&readings);
        let range = span_of(self.range);
        let mut line: Vec<(i64, i64)> = Vec::new();
        let mut before: Option<(i64, i64)> = None;
        let mut i = 0;
        while let Some(point) = self.reading(&readings, i) {
            let ago = now.saturating_sub(point.used);
            let high = (point.percent as i64).saturating_mul(100);
            if ago > range {
                before = Some((ago, high));
            } else {
                if let Some((then, was)) = before {
                    if ago < range {
                        let rise = high.saturating_sub(was);
                        let part = then.saturating_sub(range);
                        let way = then.saturating_sub(ago);
                        line.push((range, was.saturating_add(share(rise, part, way))));
                    }
                }
                before = None;
                line.push((ago, high));
            }
            i = i.saturating_add(1);
        }
        line
    }

    /// The bars, the oldest first. In and out are never set off against each other. The
    /// oldest stretch goes to the left end of the axis: it is as long as what is left over,
    /// or, if that is too little for a bar, longer than the others by it.
    pub fn bars(&self) -> Vec<Bar> {
        let mut bars: Vec<Bar> = Vec::new();
        let all = self.readings();
        let now = self.used_now(&all);
        let bin = bin_of(self.range);
        let width = self.width();
        let mut left = width.checked_div(bin).unwrap_or(0);
        let over = width.saturating_sub(left.saturating_mul(bin));
        if left > 0 && over.saturating_mul(2) < bin {
            left = left.saturating_sub(1);
        }
        let mut from = width;
        // The readings are in their order, so each stretch goes on where the last one ended.
        // What is just between two of them belongs to the older one.
        let mut place = self.first_of(&all);
        while left >= 0 {
            let to = left.saturating_mul(bin);
            let (mut into, mut out) = (Flows::none(), Flows::none());
            while let Some(point) = self.reading(&all, place) {
                if now.saturating_sub(point.used) < to {
                    break;
                }
                let flow = point.flow.unwrap_or(0);
                if flow > 0 {
                    into.add(flow);
                } else if flow < 0 {
                    out.add(flow);
                }
                place = place.saturating_add(1);
            }
            self.bars_of(from, to, &into, &out, &mut bars);
            from = to;
            left = left.saturating_sub(1);
        }
        bars
    }

    /// The bars of one stretch of time, up to two.
    fn bars_of(&self, from: i64, to: i64, into: &Flows, out: &Flows, bars: &mut Vec<Bar>) {
        let both = into.count.saturating_add(out.count);
        let (mut in_by, mut out_by) = (both, both);
        if self.range == Range::Hours {
            // A short stretch: what was measured in it, not how long it lasted.
            in_by = into.count;
            out_by = out.count;
        }
        let up = into.sum.checked_div(in_by).unwrap_or(0);
        let down = out.sum.checked_div(out_by).unwrap_or(0);
        if up > 0 {
            bars.push(Bar { from, to, flow: up });
        }
        if down < 0 {
            bars.push(Bar {
                from,
                to,
                flow: down,
            });
        }
    }

    /// The flow at the edge of the picture: 60 W, or 120 W if there was more.
    pub fn measure(&self) -> i64 {
        let all = self.readings();
        let mut i = self.first_of(&all);
        while let Some(point) = self.reading(&all, i) {
            let flow = point.flow.unwrap_or(0);
            if flow > STRONG || flow < 0_i64.saturating_sub(STRONG) {
                return STRONG.saturating_mul(2);
            }
            i = i.saturating_add(1);
        }
        STRONG
    }

    /// Where a moment stands on the axis. One at which the computer was off stands where it
    /// was switched on again.
    fn ago_at(&self, spots: &[Spot], at: i64) -> i64 {
        let mut before: Option<(i64, i64)> = None;
        let mut i = 0;
        while i < spots.len() {
            match spots.get(i) {
                Some(Spot::Point {
                    ago: near,
                    at: here,
                    ..
                }) => {
                    if *here >= at {
                        return match before {
                            Some((then, was)) => {
                                let after = at.saturating_sub(was);
                                let ago = then.saturating_sub(after);
                                within(ago, *near, then)
                            }
                            None => *near,
                        };
                    }
                    before = Some((*near, *here));
                }
                Some(Spot::Off { .. }) => before = None,
                _ => {}
            }
            i = i.saturating_add(1);
        }
        0
    }

    /// The moments that may have a line at the axis, those that matter most first: the
    /// beginnings of the days, then full hours. The picture leaves out what is too close.
    pub fn ticks(&self) -> Vec<Tick> {
        let mut ticks: Vec<Tick> = Vec::new();
        let spots = self.spots();
        let offset = self.now.offset;
        let Some(Spot::Point { at: first, .. }) = spots.first() else {
            return ticks;
        };
        let first = *first;
        let end = self.present();
        // Back from the last midnight. No more of them than the history can have.
        let mut day = day_of(local(end, offset));
        let mut left: u32 = 400;
        while left > 0 {
            let at = utc_of(day.saturating_mul(DAY), offset);
            if at <= first {
                break;
            }
            ticks.push(Tick {
                ago: self.ago_at(&spots, at),
                at,
                day: true,
            });
            day = day.saturating_sub(1);
            left = left.saturating_sub(1);
        }
        let step = match self.range {
            Range::Hours => HOUR,
            Range::Day => 6_i64.saturating_mul(HOUR),
            Range::Week => return ticks,
        };
        self.hours(&spots, step, &mut ticks);
        ticks
    }

    /// The full hours at which it was in use, the oldest first.
    fn hours(&self, spots: &[Spot], step: i64, ticks: &mut Vec<Tick>) {
        let offset = self.now.offset;
        let mut before: Option<i64> = None;
        let mut i = 0;
        while i < spots.len() {
            match spots.get(i) {
                Some(Spot::Point { at, .. }) => {
                    if let Some(from) = before {
                        // The full hours after `from` up to this point.
                        let begun = local(from, offset).div_euclid(step);
                        let mut n = begun.saturating_add(1);
                        let mut left: u32 = 200;
                        while left > 0 {
                            let hour = utc_of(n.saturating_mul(step), offset);
                            if hour > *at {
                                break;
                            }
                            ticks.push(Tick {
                                ago: self.ago_at(spots, hour),
                                at: hour,
                                day: false,
                            });
                            n = n.saturating_add(1);
                            left = left.saturating_sub(1);
                        }
                    }
                    before = Some(*at);
                }
                Some(Spot::Off { .. }) => before = None,
                _ => {}
            }
            i = i.saturating_add(1);
        }
    }

    /// The place of now among those one can walk to.
    pub fn present_place(&self) -> usize {
        self.past_places().saturating_sub(1)
    }

    /// How many places there are, with those that come.
    pub fn places(&self) -> usize {
        self.past_places().saturating_add(self.ahead().len())
    }

    /// A place by its number: first the past, then what comes.
    pub fn spot(&self, place: usize) -> Option<Spot> {
        let spots = self.spots();
        if let Some(spot) = spots.get(place) {
            return Some(*spot);
        }
        let ahead = self.ahead();
        match ahead.get(place.saturating_sub(spots.len())) {
            Some(ahead) => Some(Spot::Ahead(*ahead)),
            None => None,
        }
    }

    /// The place a key goes to. `None` if the key means nothing here.
    pub fn walk(&self, place: usize, key: Key, big: bool) -> Option<usize> {
        let now = self.present_place();
        let last = self.places().saturating_sub(1);
        let to = match key {
            Key::Left => {
                let far = big && place <= now;
                place.saturating_sub(if far { 4 } else { 1 })
            }
            Key::Right => {
                let far = big && place < now;
                place.saturating_add(if far { 4 } else { 1 })
            }
            Key::Home => 0,
            Key::End => now,
            _ => return None,
        };
        Some(if to > last { last } else { to })
    }

    /// The place in the past that is nearest to one on the axis.
    pub fn nearest(&self, ago: i64) -> Option<usize> {
        let spots = self.spots();
        let mut best: Option<(usize, i64)> = None;
        let mut i = 0;
        while i < spots.len() {
            if let Some(Spot::Point { ago: here, .. }) = spots.get(i) {
                let far = here.saturating_sub(ago).saturating_abs();
                let nearer = match best {
                    Some((_, best)) => far < best || far == best && ago <= *here,
                    None => true,
                };
                if nearer {
                    best = Some((i, far));
                }
            }
            i = i.saturating_add(1);
        }
        match best {
            Some((place, _)) => Some(place),
            None => None,
        }
    }
}

/// The moment at which the clock on the wall shows this.
fn utc_of(shown: i64, offset: i32) -> i64 {
    shown.saturating_sub((offset as i64).saturating_mul(MINUTE))
}
