//! The line through the points of a chart.
//!
//! No component: it holds a line through values.

/// A smooth line through points that go on to the right. It passes through each of them
/// and between two neighbours never goes higher or lower than they are: it makes up no
/// hill and no valley. What it says anywhere is what is drawn there.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    points: Vec<(f64, f64)>,
    slopes: Vec<f64>,
}

impl Curve {
    /// `None` for fewer than two points, or if one does not lie to the right of the one
    /// before.
    pub fn new(points: Vec<(f64, f64)>) -> Option<Self> {
        let rises = (points.windows(2)).map(|it| (it[1].1 - it[0].1) / (it[1].0 - it[0].0));
        let rises: Vec<f64> = rises.collect();
        let forward = points.windows(2).all(|it| it[1].0 > it[0].0);
        if rises.is_empty() || !forward {
            return None;
        }
        let last = points.len() - 1;
        let slope = |at: usize| match at {
            0 => rises[0],
            at if at == last => rises[last - 1],
            // Level where it turns; else the harmonic mean, which no steep neighbour
            // can carry beyond the points.
            at if rises[at - 1] * rises[at] <= 0. => 0.,
            at => 2. * rises[at - 1] * rises[at] / (rises[at - 1] + rises[at]),
        };
        let slopes = (0..=last).map(slope).collect();
        Some(Self { points, slopes })
    }

    /// Where it begins.
    pub fn from(&self) -> f64 {
        self.points[0].0
    }

    /// Where it ends.
    pub fn to(&self) -> f64 {
        self.points[self.points.len() - 1].0
    }

    /// The points it goes through.
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// Its height there. Beyond an end it stays as it is at the end.
    pub fn at(&self, x: f64) -> f64 {
        let last = self.points.len() - 1;
        let right = self.points.partition_point(|(at, _)| *at <= x);
        let left = right.clamp(1, last) - 1;
        let ((x0, y0), (x1, y1)) = (self.points[left], self.points[left + 1]);
        let wide = x1 - x0;
        let t = ((x - x0) / wide).clamp(0., 1.);
        let (t2, t3) = (t * t, t * t * t);
        let y = (2. * t3 - 3. * t2 + 1.) * y0
            + (t3 - 2. * t2 + t) * wide * self.slopes[left]
            + (3. * t2 - 2. * t3) * y1
            + (t3 - t2) * wide * self.slopes[left + 1];
        // Counting in halves of halves is not exact.
        y.clamp(y0.min(y1), y0.max(y1))
    }
}

/// The lines through points of which some are not known: one for every stretch without a
/// gap. A point that stands alone has none.
pub fn curves(points: impl IntoIterator<Item = (f64, Option<f64>)>) -> Vec<Curve> {
    let mut curves = Vec::new();
    let mut stretch = Vec::new();
    for (x, y) in points {
        match y {
            Some(y) => stretch.push((x, y)),
            None => curves.extend(Curve::new(std::mem::take(&mut stretch))),
        }
    }
    curves.extend(Curve::new(stretch));
    curves
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// `chart.line.true`
        #[test]
        fn it_passes_through_its_points_and_stays_between_them(
            steps in proptest::collection::vec((0.1..100f64, -50.0..50f64), 2..30),
            share in 0..=1000u32,
        ) {
            let mut x = 0.;
            let points: Vec<_> = steps.iter().map(|(by, y)| { x += by; (x, *y) }).collect();
            let curve = Curve::new(points.clone()).unwrap();
            for (x, y) in &points {
                prop_assert!((curve.at(*x) - y).abs() < 1e-6);
            }
            for pair in points.windows(2) {
                let x = pair[0].0 + (pair[1].0 - pair[0].0) * f64::from(share) / 1000.;
                let y = curve.at(x);
                let (low, high) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
                prop_assert!(low <= y && y <= high, "{y} is not between {low} and {high}");
            }
            prop_assert_eq!(curve.at(points[0].0 - 5.), points[0].1);
            prop_assert_eq!(curve.at(x + 5.), points[points.len() - 1].1);
        }

        #[test]
        fn what_is_not_known_has_no_line(
            known in proptest::collection::vec(proptest::option::of(-9.0..9f64), 0..40),
        ) {
            let points = known.iter().enumerate().map(|(x, y)| (x as f64, *y));
            let curves = curves(points);
            for (x, y) in known.iter().enumerate() {
                let over = curves.iter().any(|it| it.from() <= x as f64 && it.to() >= x as f64);
                let near = |at: Option<usize>| at.and_then(|at| known.get(at)).is_some_and(Option::is_some);
                let alone = !near(x.checked_sub(1)) && !near(Some(x + 1));
                prop_assert_eq!(over, y.is_some() && !alone);
            }
        }
    }

    #[test]
    fn points_must_go_on() {
        assert_eq!(Curve::new(vec![]), None);
        assert_eq!(Curve::new(vec![(1., 1.)]), None);
        assert_eq!(Curve::new(vec![(1., 1.), (1., 2.)]), None);
        assert_eq!(Curve::new(vec![(1., 1.), (0., 2.)]), None);
    }
}
