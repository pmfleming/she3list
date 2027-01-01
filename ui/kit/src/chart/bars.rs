//! A second measure behind the line: bars from a middle line, up for what goes in and
//! down for what goes out.
//!
//! No component: it holds a second measure on a chart. `marks` is drawn by `Chart`.

use gpui::{Rgba, SharedString};

use super::drawing::{Mark, Paint};
use super::graph::Plan;

/// A stroke that a bar must not run through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Upright {
    /// Where it stands.
    pub x: f32,
    /// Its two ends, in any order.
    pub ends: (f32, f32),
}

/// The bars of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Bars {
    /// From, to, and the value.
    pub list: Vec<(f64, f64, f64)>,
    /// The value that reaches the edge.
    pub most: f64,
    /// The colours of what is over the middle and of what is under it.
    pub inks: (Rgba, Rgba),
    /// What stands at the right of the two edges.
    pub names: (SharedString, SharedString),
    /// So wide is a bar in the stretch it tells of, 0 to 1.
    pub share: f32,
}

/// A bar from `left` to `right` between two heights, without what an upright stroke needs
/// to stand alone. `None` if only a sliver is left.
pub fn clear(
    (left, right): (f32, f32),
    (top, bottom): (f32, f32),
    uprights: &[Upright],
) -> Option<(f32, f32)> {
    /// From a stroke to a bar.
    const OFF: f32 = 6.;
    /// A bar that is drawn is at least this wide, unless it was meant to be thinner.
    const SLIVER: f32 = 4.;
    let least = SLIVER.min(right - left);
    let (mut from, mut to) = (left, right);
    for Upright { x, ends } in uprights {
        let (high, low) = (ends.0.min(ends.1), ends.0.max(ends.1));
        if low - high < 4. || *x < from - OFF || *x > to + OFF || low < top || high > bottom {
            continue;
        }
        if x - from > to - x {
            to = to.min(x - OFF);
        } else {
            from = from.max(x + OFF);
        }
    }
    (to - from >= least - 0.001).then_some((from, to))
}

impl Bars {
    /// The bars on a plan, clear of these strokes.
    pub(super) fn marks(&self, plan: &Plan, uprights: &[Upright]) -> Vec<Mark> {
        /// What is so small is still seen.
        const LEAST: f32 = 1.5;
        let half = (plan.ground.bottom - plan.ground.top) / 2.;
        let middle = plan.ground.top + half;
        let mut marks = Vec::new();
        for (from, to, value) in &self.list {
            let (start, end) = (plan.x(*from), plan.x(*to));
            let wide = ((end - start) * self.share).max(3.);
            let left = (start + end - wide) / 2.;
            let high = ((value.abs() / self.most) as f32).min(1.) * half;
            let (top, bottom) = if *value > 0. {
                (middle - high, middle)
            } else {
                (middle, middle + high)
            };
            let Some((left, right)) = clear((left, left + wide), (top, bottom), uprights) else {
                continue;
            };
            let ink = if *value > 0. {
                self.inks.0
            } else {
                self.inks.1
            };
            let area = [left, top, right - left, high.max(LEAST)];
            let round = (wide / 2.).min(2.5);
            marks.push(Mark::Box(area, round, Paint::Flat(ink)));
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// `chart.bars.clear`
        #[test]
        fn no_bar_touches_an_upright_stroke(
            left in 0.0..300f32, wide in 3.0..60f32,
            top in 0.0..250f32, high in 0.0..250f32,
            uprights in proptest::collection::vec((0.0..360f32, 0.0..500f32, 0.0..500f32), 0..5),
        ) {
            let uprights: Vec<_> = (uprights.into_iter())
                .map(|(x, from, to)| Upright { x, ends: (from, to) })
                .collect();
            let area = (top, top + high);
            if let Some((from, to)) = clear((left, left + wide), area, &uprights) {
                prop_assert!(from >= left && to <= left + wide);
                prop_assert!(to - from >= 2.99);
                for Upright { x, ends } in &uprights {
                    let (up, down) = (ends.0.min(ends.1), ends.0.max(ends.1));
                    let beside = down < area.0 || up > area.1 || down - up < 4.;
                    prop_assert!(beside || *x <= from - 5.99 || *x >= to + 5.99);
                }
            }
        }
    }

    #[test]
    fn a_bar_ends_before_a_stroke() {
        let stroke = |x| {
            [Upright {
                x,
                ends: (0., 100.),
            }]
        };
        let bar = |x| clear((10., 30.), (20., 60.), &stroke(x));
        assert_eq!(bar(50.), Some((10., 30.)));
        assert_eq!(bar(28.), Some((10., 22.)));
        assert_eq!(bar(12.), Some((18., 30.)));
        // Beside it, but too near.
        assert_eq!(bar(33.), Some((10., 27.)));
        // Neither half is wide enough to be a bar.
        assert_eq!(clear((10., 20.), (20., 60.), &stroke(15.)), None);
    }
}
