//! Rulers: where a value stands on a line, and which value stands under a
//! point. Whole numbers only.

/// One fixed place on an uneven ruler.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Stop {
    /// The value.
    pub value: i64,
    /// Where it stands, in percent of the length.
    pub percent: i32,
}

/// Places are given in millionths of a percent.
pub const PERCENT: i128 = 1_000_000;

/// `v`, but not below `low` and not above `high`. If the limits cross, `low`
/// wins, as in the original.
pub fn clamp(v: i64, low: i64, high: i64) -> i64 {
    let v = if v > high { high } else { v };
    if v < low { low } else { v }
}

/// The distance between two numbers.
fn apart(a: i128, b: i128) -> i128 {
    if a > b {
        a.saturating_sub(b)
    } else {
        b.saturating_sub(a)
    }
}

/// Straight line between two stops.
fn between(from: Stop, to: Stop, v: i64) -> i128 {
    let start = i128::from(from.percent).saturating_mul(PERCENT);
    let span = i128::from(to.value).saturating_sub(i128::from(from.value));
    if span == 0 {
        return start;
    }
    let rise = i128::from(to.percent).saturating_sub(i128::from(from.percent));
    let run = i128::from(v).saturating_sub(i128::from(from.value));
    let product = run.saturating_mul(rise).saturating_mul(PERCENT);
    match product.checked_div(span) {
        Some(extra) => start.saturating_add(extra),
        None => start,
    }
}

/// Where a value stands on an uneven ruler, in millionths of a percent.
/// Beyond the last stop the last piece goes on straight. A ruler with fewer
/// than two stops puts everything at its start.
pub fn place(stops: &[Stop], v: i64) -> i128 {
    let mut j: usize = 1;
    while j < stops.len() {
        if let (Some(a), Some(b)) = (stops.get(j.saturating_sub(1)), stops.get(j)) {
            let last = j.saturating_add(1) >= stops.len();
            if v <= b.value || last {
                return between(*a, *b, v);
            }
        }
        j = j.saturating_add(1);
    }
    0
}

/// A point on a line: `x` pixels from its start, on a line `width` long.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Point {
    /// Pixels from the start of the line. May lie outside it.
    pub x: i32,
    /// The length of the line in pixels.
    pub width: u32,
}

impl Point {
    /// The point's `x`, kept on the line.
    fn inside(self) -> i64 {
        clamp(i64::from(self.x), 0, i64::from(self.width))
    }

    /// The point in millionths of a percent, 0 to 100 percent.
    pub fn percent(self) -> i128 {
        if self.width == 0 {
            return 0;
        }
        let part = i128::from(self.inside())
            .saturating_mul(100)
            .saturating_mul(PERCENT);
        match part.checked_div(i128::from(self.width)) {
            Some(p) => p,
            None => 0,
        }
    }

    /// `round(x / width * whole)`, halves go up. `whole` must not be negative.
    pub fn share(self, whole: i64) -> i64 {
        if self.width == 0 || whole <= 0 {
            return 0;
        }
        let width = i128::from(self.width);
        let twice = i128::from(self.inside())
            .saturating_mul(i128::from(whole))
            .saturating_mul(2)
            .saturating_add(width);
        match twice.checked_div(width.saturating_mul(2)) {
            Some(n) => small(n, whole),
            None => 0,
        }
    }
}

/// A result known to lie between 0 and `most`, as a 64-bit number.
fn small(n: i128, most: i64) -> i64 {
    match i64::try_from(n) {
        Ok(n) => clamp(n, 0, most),
        Err(_) => most,
    }
}

/// The value nearest to a point on an uneven ruler, among `min`, `min + step`
/// and so on up to `max`. Of two equally near ones the smaller is taken.
pub fn nearest(stops: &[Stop], point: Point, min: i64, max: i64, step: i64) -> i64 {
    let step = if step < 1 { 1 } else { step };
    let target = point.percent();
    let mut best = min;
    let mut best_far = apart(place(stops, min), target);
    let mut v = min;
    while v < max {
        v = match v.checked_add(step) {
            Some(next) if next <= max => next,
            _ => return best,
        };
        let far = apart(place(stops, v), target);
        if far < best_far {
            best = v;
            best_far = far;
        }
    }
    best
}

/// The value under a point on an even ruler, in whole steps from `min`.
/// It may be a part of a step beyond `max`; the field keeps it inside.
pub fn even(point: Point, min: i64, max: i64, step: i64) -> i64 {
    let step = if step < 1 { 1 } else { step };
    let span = max.saturating_sub(min);
    if span <= 0 || point.width == 0 {
        return min;
    }
    // round(x * span / (width * step)) * step
    let down = i128::from(point.width).saturating_mul(i128::from(step));
    let up = i128::from(point.inside())
        .saturating_mul(i128::from(span))
        .saturating_mul(2)
        .saturating_add(down);
    let steps = match up.checked_div(down.saturating_mul(2)) {
        Some(n) => small(n, i64::MAX),
        None => 0,
    };
    min.saturating_add(steps.saturating_mul(step))
}
