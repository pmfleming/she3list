//! Which points of a history are kept when there are more than anybody can see.
//!
//! The daemon keeps a point each minute of the last day and one each quarter of an hour of
//! the days before, about 2,000 of a week. Those are kept as they are. If there are more,
//! time is cut into stretches and of each stretch stays what stands out in it, so that no
//! hour loses anything because another one has too much.

use crate::clock::{DAY, MINUTE};
use crate::past::{Range, span_of};
use crate::seam::Point;

/// A history that has no more points than this is not thinned.
pub const POINTS: usize = 2_500;
/// So many are left at most of one that is: six of each stretch, the first and the last.
pub const MOST: usize = 5_200;
/// A stretch of the last day is so long.
const SHORT: i64 = 5_i64.saturating_mul(MINUTE);
/// And one of the days before.
const LONG: i64 = 15_i64.saturating_mul(MINUTE);

/// A point that has more of something than the others of its stretch.
#[derive(Clone, Copy)]
struct Best {
    place: usize,
    much: i64,
}

/// The one of the two that has more. The older one, if they have the same.
fn better(best: Option<Best>, place: usize, much: i64) -> Option<Best> {
    match best {
        Some(best) if best.much >= much => Some(best),
        _ => Some(Best { place, much }),
    }
}

/// What stands out in a stretch.
struct Stretch {
    high: Option<Best>,
    low: Option<Best>,
    into: Option<Best>,
    out: Option<Best>,
    /// The point after the longest time in which it was off.
    off: Option<Best>,
}

impl Stretch {
    fn empty() -> Stretch {
        Stretch {
            high: None,
            low: None,
            into: None,
            out: None,
            off: None,
        }
    }

    /// Looks at the point at this place, and how long before it the last one was. That is
    /// not known of the first one.
    fn add(&mut self, place: usize, point: &Point, since: Option<i64>) {
        let percent = point.percent as i64;
        self.high = better(self.high, place, percent);
        self.low = better(self.low, place, 0_i64.saturating_sub(percent));
        let flow = point.flow.unwrap_or(0);
        if flow > 0 {
            self.into = better(self.into, place, flow);
        } else if flow < 0 {
            self.out = better(self.out, place, 0_i64.saturating_sub(flow));
        }
        if let (false, Some(since)) = (point.follows, since) {
            self.off = better(self.off, place, since);
        }
    }

    /// Marks what is kept of it.
    fn mark(&self, kept: &mut [bool]) {
        set(kept, self.high, 0);
        set(kept, self.low, 0);
        set(kept, self.into, 0);
        set(kept, self.out, 0);
        // Both ends of the time in which it was off.
        set(kept, self.off, 0);
        set(kept, self.off, 1);
    }
}

/// Marks the point, or the one so many before it.
fn set(kept: &mut [bool], best: Option<Best>, before: usize) {
    if let Some(best) = best {
        if let Some(kept) = kept.get_mut(best.place.saturating_sub(before)) {
            *kept = true;
        }
    }
}

/// The stretch in which a point lies that is so long ago, in use.
fn stretch_of(ago: i64) -> i64 {
    if ago < DAY {
        return ago.div_euclid(SHORT);
    }
    let day = DAY.div_euclid(SHORT);
    day.saturating_add(ago.saturating_sub(DAY).div_euclid(LONG))
}

/// The first of the points that can be shown: the one before the longest window, from which
/// the line comes.
fn first_shown(all: &[Point], last: &Point) -> usize {
    let begins = last.used.saturating_sub(span_of(Range::Week));
    let mut first: usize = 0;
    while let Some(next) = all.get(first.saturating_add(1)) {
        if next.used >= begins {
            break;
        }
        first = first.saturating_add(1);
    }
    first
}

/// The points that are kept of these, which are in their order: those that the longest window
/// can show, with the one before it. Of more than [`POINTS`] the first and the last one stay,
/// and of each stretch of time the highest and the lowest charge, the strongest flow each way
/// and the ends of the longest time in which the computer was off.
pub fn thinned(all: Vec<Point>) -> Vec<Point> {
    let Some(last) = all.last() else {
        return all;
    };
    let last = *last;
    let first = first_shown(&all, &last);
    let count = all.len().saturating_sub(first);
    if first == 0 && count <= POINTS {
        return all;
    }
    let mut marks: Vec<bool> = Vec::new();
    let all_stay = count <= POINTS;
    while marks.len() < all.len() {
        let place = marks.len();
        let end = place == first || place.saturating_add(1) == all.len();
        marks.push(place >= first && (all_stay || end));
    }
    if !all_stay {
        let mut stretch = Stretch::empty();
        let mut number: i64 = -1;
        let mut before: Option<i64> = None;
        let mut i = first;
        while let Some(point) = all.get(i) {
            let is = stretch_of(last.used.saturating_sub(point.used));
            if is != number {
                stretch.mark(&mut marks);
                stretch = Stretch::empty();
                number = is;
            }
            let since = match before {
                Some(before) => Some(point.at.saturating_sub(before)),
                None => None,
            };
            stretch.add(i, point, since);
            before = Some(point.at);
            i = i.saturating_add(1);
        }
        stretch.mark(&mut marks);
    }
    joined(&all, &marks)
}

/// The points with a mark. One before which others were left out still says whether it was
/// off since the last one that is kept.
fn joined(all: &[Point], marks: &[bool]) -> Vec<Point> {
    let mut kept: Vec<Point> = Vec::new();
    let mut off = false;
    let mut i = 0;
    while let (Some(point), Some(mark)) = (all.get(i), marks.get(i)) {
        if !point.follows {
            off = true;
        }
        if *mark {
            let mut point = *point;
            // Before the first one nothing is known.
            point.follows = if kept.is_empty() { point.follows } else { !off };
            kept.push(point);
            off = false;
        }
        i = i.saturating_add(1);
    }
    kept
}
