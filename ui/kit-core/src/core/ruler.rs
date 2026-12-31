//! Rulers: where a value stands on a line, and which value stands under a
//! point. Whole numbers only.

use super::plain::{times, times_wide};
use tv_contract::contract;

/// One fixed place on an uneven ruler.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Stop {
    /// The value.
    pub value: i64,
    /// Where it stands, in percent of the length.
    pub percent: i32,
}

/// Places are given in millionths of a percent.
pub const PERCENT: i128 = 1_000_000;
/// The whole length, in the same measure.
const HUNDRED: i128 = 100_000_000;

/// `v`, but not below `low` and not above `high`. If the limits cross, `low`
/// wins, as in the original.
#[contract(
    id = "kit.ruler.clamp",
    promise = "The result is inside the limits, and a value that is inside stays as it is.",
    statement = r#"
        ∀ (v low high : Std.I64), low.val ≤ high.val →
          ∃ r, core.ruler.clamp v low high = ok r ∧ r.val = max low.val (min v.val high.val) ∧
            low.val ≤ r.val ∧ r.val ≤ high.val ∧
            (low.val ≤ v.val → v.val ≤ high.val → r = v)
    "#,
    tier = T4,
)]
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
    let start = times_wide(from.percent as i128, PERCENT);
    let span = (to.value as i128).saturating_sub(from.value as i128);
    if span == 0 {
        return start;
    }
    let rise = (to.percent as i128).saturating_sub(from.percent as i128);
    let run = (v as i128).saturating_sub(from.value as i128);
    let product = times_wide(times_wide(run, rise), PERCENT);
    match product.checked_div(span) {
        Some(extra) => start.saturating_add(extra),
        None => start,
    }
}

/// Where a value stands on an uneven ruler, in millionths of a percent.
/// Beyond the last stop the last piece goes on straight. A ruler with fewer
/// than two stops puts everything at its start.
#[contract(
    id = "kit.ruler.forward",
    promise = "A larger value never stands before a smaller one.",
    statement = r#"
        ∀ (stops : Slice core.ruler.Stop) (v w : Std.I64),
          (∀ (j : Nat) (a b : core.ruler.Stop), stops.val[j]? = some a → stops.val[j+1]? = some b →
            a.value.val < b.value.val ∧ a.percent.val ≤ b.percent.val) →
          v.val ≤ w.val → ∃ p q, core.ruler.place stops v = ok p ∧ core.ruler.place stops w = ok q ∧
            p.val ≤ q.val
    "#,
    tier = T4,
)]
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
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Point {
    /// Pixels from the start of the line. May lie outside it.
    pub x: i32,
    /// The length of the line in pixels.
    pub width: u32,
}

impl Point {
    /// The point's `x`, kept on the line.
    fn inside(self) -> i64 {
        clamp(self.x as i64, 0, self.width as i64)
    }

    /// The point in millionths of a percent, 0 to 100 percent.
    pub fn percent(self) -> i128 {
        if self.width == 0 {
            return 0;
        }
        let part = times_wide(self.inside() as i128, HUNDRED);
        part.checked_div(self.width as i128).unwrap_or(0)
    }

    /// `round(x / width * whole)`, halves go up. `whole` must not be negative.
    pub fn share(self, whole: i64) -> i64 {
        if self.width == 0 || whole <= 0 {
            return 0;
        }
        let width = self.width as i128;
        let share = times_wide(self.inside() as i128, whole as i128);
        let twice = times_wide(share, 2).saturating_add(width);
        match twice.checked_div(times_wide(width, 2)) {
            Some(n) => small(n, whole),
            None => 0,
        }
    }
}

/// A result known to lie between 0 and `most`, as a 64-bit number.
fn small(n: i128, most: i64) -> i64 {
    if n <= 0 {
        0
    } else if n >= (most as i128) {
        most
    } else {
        n as i64
    }
}

/// The value nearest to a point on an uneven ruler, among `min`, `min + step`
/// and so on up to `max`. Distances are taken in millionths of a percent; of two
/// equally near values the smaller is taken.
#[contract(
    id = "kit.ruler.nearest",
    promise = "Of the values the field can take, the one nearest to the hand is chosen, and the smallest of equally near ones.",
    statement = r#"
        ∀ (stops : Slice core.ruler.Stop) (q : core.ruler.Point)
          (min max step : Std.I64), min.val ≤ max.val → 1 ≤ step.val →
          ∃ r p a, core.ruler.nearest stops q min max step = ok r ∧
            core.ruler.Point.percent q = ok p ∧ core.ruler.place stops r = ok a ∧
            (∃ k : Nat, r.val = min.val + k * step.val) ∧ r.val ≤ max.val ∧
            ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → v.val ≤ max.val →
              ∃ b, core.ruler.place stops v = ok b ∧ |a.val - p.val| ≤ |b.val - p.val| ∧
                (v.val < r.val → |a.val - p.val| < |b.val - p.val|)
    "#,
    tier = T4,
)]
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
#[contract(
    id = "kit.ruler.even",
    promise = "On an even ruler the result is a whole number of steps from the start and at most half a step beyond the end.",
    statement = r#"
        ∀ (q : core.ruler.Point) (min max step : Std.I64),
          min.val ≤ max.val → 1 ≤ step.val →
          -2^61 < min.val → max.val < 2^61 → step.val < 2^61 →
          ∃ r, core.ruler.even q min max step = ok r ∧ min.val ≤ r.val ∧
            2 * (r.val - max.val) ≤ step.val ∧ step.val ∣ (r.val - min.val)
    "#,
    tier = T4,
)]
pub fn even(point: Point, min: i64, max: i64, step: i64) -> i64 {
    let step = if step < 1 { 1 } else { step };
    let span = max.saturating_sub(min);
    if span <= 0 || point.width == 0 {
        return min;
    }
    // round(x * span / (width * step)) * step
    let down = times_wide(point.width as i128, step as i128);
    let along = times_wide(point.inside() as i128, span as i128);
    let up = times_wide(along, 2).saturating_add(down);
    let steps = match up.checked_div(times_wide(down, 2)) {
        Some(n) => small(n, i64::MAX),
        None => 0,
    };
    min.saturating_add(times(steps, step))
}
