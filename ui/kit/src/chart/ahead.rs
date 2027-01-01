//! What comes after the last value: a place called now, room after it, and the way the
//! value is expected to go.
//!
//! What comes keeps the measure of what was, so that the same change looks as steep on
//! both sides. When it would then end outside its room, or so near that it cannot be told
//! from now, it has a measure of its own; the axis is broken there to say so.
//!
//! No component: it holds what comes after the last value of a chart.

use gpui::{Rgba, SharedString};

use super::drawing::Spot;
use super::graph::Plan;
use crate::icons::Sign;

/// What comes ends at least this far after now, or the measure is another one.
const LEAST: f32 = 40.;
/// Signs stand this far apart.
const APART: f32 = 22.;

/// Something on the way.
#[derive(Debug, Clone, PartialEq)]
pub struct Mile {
    /// Where on the way it is.
    pub at: (f64, f64),
    /// What stands for it.
    pub sign: Sign,
    /// Its colour.
    pub ink: Rgba,
    /// It will be passed, but nothing happens there.
    pub vain: bool,
}

/// The way from now on. One that does not end after now is not drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Ahead {
    /// Where it ends.
    pub end: (f64, f64),
    /// Where it bends before that, in their order. It is straight in between.
    pub bends: Vec<(f64, f64)>,
    /// The words under its end.
    pub name: SharedString,
    /// What lies on it, in any order.
    pub miles: Vec<Mile>,
}

/// How far what comes reaches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Way {
    /// Now, as it was given, and in pixels.
    pub now: (f64, f32),
    /// From now to the end, in pixels.
    pub width: f32,
    /// From now to the end, as it was given.
    pub long: f64,
    /// It has a measure of its own.
    pub broken: bool,
}

impl Way {
    /// A way of `long` after now into `room` pixels. What was has so many pixels for
    /// each 1.
    pub fn new(now: (f64, f32), room: f32, long: f64, each: f64) -> Self {
        let same = (long * each) as f32;
        let broken = !(LEAST.min(room)..=room).contains(&same);
        Self {
            now,
            width: if broken { room } else { same },
            long,
            broken,
        }
    }

    /// Where a moment is. What is beyond the end is at the end.
    pub fn at(&self, moment: f64) -> f32 {
        let after = moment - self.now.0;
        let share = if self.long > 0. {
            (after / self.long).clamp(0., 1.)
        } else {
            1.
        };
        self.now.1 + share as f32 * self.width
    }
}

/// Where a mile is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Its dot on the way.
    pub dot: Spot,
    /// The middle of its sign.
    pub sign_at: Spot,
}

impl Place {
    /// Its sign had to go so far from its dot that a thread leads there.
    pub fn threaded(&self) -> bool {
        self.dot.1 - self.sign_at.1 > 14.
    }

    /// How far a place is from its dot or its sign, whichever is nearer.
    pub fn far(&self, (x, y): Spot) -> f32 {
        let to = |(a, b): Spot| (a - x).hypot(b - y);
        to(self.dot).min(to(self.sign_at))
    }
}

/// Where the signs of the miles stand: clear of the way, which falls at each dot by so much
/// for each pixel to the right, over `foot`, and clear of each other. In the order of the
/// miles.
pub fn places(dots: &[(Spot, f32)], foot: f32) -> Vec<Place> {
    let mut order: Vec<usize> = (0..dots.len()).collect();
    order.sort_by(|a, b| dots[*b].0.1.total_cmp(&dots[*a].0.1));
    let mut limit = foot - 18.;
    let mut places: Vec<_> = (dots.iter())
        .map(|(dot, _)| Place {
            dot: *dot,
            sign_at: *dot,
        })
        .collect();
    for at in order {
        let ((x, y), slope) = dots[at];
        // On a way that falls steeply the sign beside the dot is over the line already.
        let high = (y + 9. * slope - 13.).min(y).min(limit);
        limit = high - APART;
        places[at].sign_at = (x + 19., high);
    }
    places
}

impl Plan {
    /// Where a moment is: before now on the measure of what was, after it on the way.
    pub fn x(&self, at: f64) -> f32 {
        match self.way {
            Some(way) if at > way.now.0 => way.at(at),
            _ => self.along.at(at),
        }
    }

    /// The way that comes, from now on, when the value is so high, to its end.
    pub fn way_on(&self, now: f64, ahead: &Ahead) -> Vec<Spot> {
        let dot = |(x, y): (f64, f64)| (self.x(x), self.up.at(y));
        let mut line = vec![(self.ground.right, self.up.at(now))];
        for bend in ahead
            .bends
            .iter()
            .map(|it| dot(*it))
            .chain([dot(ahead.end)])
        {
            // It never goes back.
            if line.last().is_none_or(|last| bend.0 >= last.0) {
                line.push(bend);
            }
        }
        line
    }

    /// Where the miles of what comes are. Now the value is so high.
    pub fn miles(&self, now: f64, ahead: &Ahead) -> Vec<Place> {
        let line = self.way_on(now, ahead);
        let dots = ahead.miles.iter().map(|mile| {
            let (x, y) = (self.x(mile.at.0), self.up.at(mile.at.1));
            // How the way goes on from there.
            let piece = line.windows(2).find(|two| two[1].0 > x);
            let slope = match piece.or(line.windows(2).next_back()) {
                Some([a, b]) if b.0 > a.0 => (b.1 - a.1) / (b.0 - a.0),
                _ => 9.,
            };
            ((x, y), slope)
        });
        places(&dots.collect::<Vec<_>>(), self.ground.bottom)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::chart::{ChartData, Margins, Present};

    proptest! {
        /// `chart.ahead.ends`
        #[test]
        fn what_comes_ends_in_its_room_and_clear_of_now(
            now in 100.0..900f32, room in 60.0..300f32,
            long in 1.0..1e9f64, each in 1e-9..1f64,
            after in 0.0..2f64,
        ) {
            let way = Way::new((0., now), room, long, each);
            let end = way.at(long);
            prop_assert!(end <= now + room + 0.01 && end >= now + LEAST - 0.01);
            // The same measure as before now, unless it says that it has another.
            prop_assert!(way.broken || (f64::from(way.width) - long * each).abs() < 0.01);
            let part = way.at(long * after);
            prop_assert!(part >= now - 0.01 && part <= end + 0.01);
        }

        /// `chart.ahead.ends`, on a chart: also what comes at once, or should have come.
        #[test]
        fn a_chart_shows_what_comes_after_now_or_nothing(
            width in 400.0..1200f32, ahead in 80.0..200f32,
            was in 1.0..200f64, now in -5.0..5f64,
            long in prop_oneof![Just(0.), -2.0..0f64, 0.0..0.01f64, 0.0..400f64],
            (part, more) in (0.0..1f64, 0.0..1.5f64),
        ) {
            let margins = Margins { left: 44., top: 24., right: 44., foot: 38., ahead };
            let chart = ChartData {
                across: (now - was, now),
                up: Some((0., 100.)),
                margins: Some(margins),
                present: Some(Present {
                    name: "Now".into(),
                    last: (now, 40.),
                    ahead: Some(Ahead {
                        end: (now + long, 0.),
                        bends: vec![(now + long * part, 30.), (now + long * more, 10.)],
                        name: "End".into(),
                        miles: Vec::new(),
                    }),
                }),
                ..ChartData::default()
            };
            let plan = chart.plan((width, 400.));
            let x = |at| plan.x(at);
            prop_assert_eq!(x(now), plan.ground.right);
            prop_assert_eq!(plan.way.is_some(), now + long > now);
            if plan.way.is_some() {
                let end = x(now + long);
                prop_assert!(end >= plan.ground.right + LEAST - 0.01, "{end}");
                prop_assert!(end <= plan.ground.right + ahead - 14. + 0.01);
                prop_assert!((plan.ground.right..=end).contains(&x(now + long * part)));
                // chart.ahead.bends
                let present = chart.present.as_ref().unwrap();
                let line = plan.way_on(40., present.ahead.as_ref().unwrap());
                prop_assert_eq!(line[0], (plan.ground.right, plan.up.at(40.)));
                prop_assert_eq!(line[1], (x(now + long * part), plan.up.at(30.)));
                prop_assert_eq!(line.last(), Some(&(end, plan.up.at(0.))));
                prop_assert!(line.windows(2).all(|two| two[0].0 <= two[1].0));
            }
        }

        /// `chart.ahead.apart`
        #[test]
        fn no_two_signs_of_what_comes_touch(
            dots in proptest::collection::vec((400.0..480f32, 14.0..514f32), 0..5),
            slopes in proptest::collection::vec(-9.0..20f32, 5),
        ) {
            let both: Vec<_> = dots.iter().copied().zip(slopes).collect();
            let places = places(&both, 514.);
            for (at, place) in places.iter().enumerate() {
                prop_assert_eq!(place.dot, dots[at]);
                prop_assert!(place.sign_at.1 <= place.dot.1);
                prop_assert!(place.sign_at.1 <= 514. - 18.);
                for other in &places[at + 1..] {
                    prop_assert!((place.sign_at.1 - other.sign_at.1).abs() >= APART - 0.01);
                }
            }
        }
    }

    #[test]
    fn a_way_that_fits_keeps_the_measure() {
        let way = |long| Way::new((7., 388.), 80., long, 30.);
        let near = way(2.);
        assert_eq!((near.width, near.broken), (60., false));
        assert_eq!(near.at(8.), 418.);
        // Too near, and too far.
        assert!(way(1.).broken);
        assert!(way(5.).broken);
    }
}
