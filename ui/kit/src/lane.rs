//! A stretch of time with up to two handles on it: what holds until the first one, what
//! between them, and what after the second one.
//!
//! The times are far apart, so the line has a [`Ruler`] that is not even. A handle that
//! never comes stands at the right end.

use gpui::{Rgba, SharedString};

use crate::chart::{Area, From, Letters, Mark, Paint, Pen, Wide, slice};
use crate::icons::Sign;
use crate::tokens::Palette;

/// How large the picture is.
pub const SIZE: (f32, f32) = (514., 118.);
/// The line inside of it.
const LINE: Area = Area {
    left: 44.,
    top: 40.,
    right: 502.,
    bottom: 98.,
};
const ROUND: f32 = 24.;
/// The hand takes a handle that is not farther than this.
const NEAR: f32 = 26.;
const NAME: Letters = Letters::new(15., 620.);

/// Where values lie on an uneven line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ruler {
    /// Values and their places, in per cent of the line; both only go up. What lies
    /// between two of them is spread evenly, what is beyond the last one ever closer.
    pub stops: &'static [(u32, f32)],
    /// Where the largest value lies, and which one it is.
    pub last: (u32, f32),
}

impl Ruler {
    /// The place of a value, in per cent.
    fn share(&self, value: u32) -> f32 {
        let Some((end, at_end)) = self.stops.last() else {
            return 0.;
        };
        if value > *end {
            let far = |value: u32| (value as f32 / *end as f32).ln();
            let part = (far(value) / far(self.last.0)).min(1.);
            return at_end + (self.last.1 - at_end) * part;
        }
        let part = self.stops.windows(2).find_map(|two| {
            let ((from, start), (to, stop)) = (two[0], two[1]);
            let part = (value.checked_sub(from)?) as f32 / (to - from) as f32;
            (value <= to).then_some(start + (stop - start) * part)
        });
        part.unwrap_or(0.)
    }

    /// Where a value is on the picture. 0 is never, at the right end.
    pub fn at(&self, value: u32) -> f32 {
        let share = if value == 0 { 100. } else { self.share(value) };
        LINE.left + (LINE.right - LINE.left) * share / 100.
    }

    /// Which of these values is nearest to a place.
    pub fn nearest(&self, x: f32, values: &[u32]) -> Option<u32> {
        let far = |value: &u32| (self.at(*value) - x).abs();
        let values = values.iter().copied();
        values.min_by(|a, b| far(a).total_cmp(&far(b)))
    }
}

/// A handle.
#[derive(Debug, Clone, PartialEq)]
pub struct Handle {
    /// Its value; 0 is never.
    pub at: u32,
    /// The same in words, over it.
    pub name: SharedString,
    /// What the words say cannot be, or was not saved.
    pub wrong: bool,
    /// It is in the hand.
    pub held: bool,
}

/// What stands over the line in the place of the names of its handles.
#[derive(Debug, Clone, PartialEq)]
pub struct Aside {
    /// Its signs.
    pub signs: Vec<Sign>,
    /// Its words.
    pub text: SharedString,
    /// See [`Handle::wrong`].
    pub wrong: bool,
}

/// The line with its handles.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    /// The sign before it.
    pub sign: Sign,
    /// Its measure.
    pub ruler: Ruler,
    /// The signs and the colours of its three parts.
    pub parts: [(Sign, Rgba); 3],
    /// The first handle.
    pub first: Handle,
    /// The second one, if there can be one. It is not before the first one.
    pub second: Option<Handle>,
    /// Said at the left, over the line.
    pub aside: Option<Aside>,
    /// It does not count now.
    pub off: bool,
}

/// The middles of two names over their places: they do not touch, and stay inside.
pub fn apart((first, second): (f32, f32), (wide, other): (f32, f32)) -> (f32, f32) {
    const EDGE: f32 = 2.;
    const ROOM: f32 = 12.;
    let last = |wide: f32| SIZE.0 - EDGE - wide / 2.;
    let gap = (wide + other) / 2. + ROOM;
    let (mut one, mut two) = (first.min(last(wide)), second.min(last(other)));
    let missing = gap - (two - one);
    if missing > 0. {
        two = (two + missing / 2.).min(last(other));
        one = two - gap;
    }
    let least = EDGE + wide / 2.;
    if one < least {
        one = least;
        two = two.max(one + gap);
    }
    (one, two)
}

impl Lane {
    /// Where the handles are.
    pub fn places(&self) -> (f32, Option<f32>) {
        let at = |handle: &Handle| self.ruler.at(handle.at);
        (at(&self.first), self.second.as_ref().map(at))
    }

    /// Which handle the hand takes: the first one is 0. `None` beside them.
    pub fn taken(&self, (x, y): (f32, f32)) -> Option<usize> {
        if !(LINE.top - 20. ..=LINE.bottom + 6.).contains(&y) {
            return None;
        }
        let (first, second) = self.places();
        // Where both are at one place, it is the one on whose side the hand is.
        let far = second.map_or(f32::MAX, |it| (x - it).abs());
        let near = (x - first).abs();
        let second = far < near || (far == near && x > first);
        (far.min(near) <= NEAR).then_some(usize::from(second))
    }

    /// Has the hand gone so far up or down that it lets the handle go?
    pub fn is_beside(y: f32) -> bool {
        !(-60. ..=SIZE.1 + 60.).contains(&y)
    }

    /// Everything that is drawn.
    pub fn marks(&self, colours: &Palette, wide: Wide) -> Vec<Mark> {
        let (high, middle) = (LINE.bottom - LINE.top, (LINE.top + LINE.bottom) / 2.);
        let (first, second) = self.places();
        let quiet = |ink, off| if self.off { off } else { ink };
        let end = second.unwrap_or(LINE.right);
        let mut marks = vec![Mark::Sign(
            self.sign,
            (0., middle - 13.),
            26.,
            quiet(colours.ink_strong, colours.ink_faint),
        )];
        let parts = [(LINE.left, first), (first, end), (end, LINE.right)];
        let inside = [LINE.left, LINE.top, LINE.right - LINE.left, high];
        for ((from, to), (_, ink)) in parts.into_iter().zip(self.parts) {
            let paint = Paint::Flat(quiet(ink, colours.control));
            let part = slice(inside, ROUND, (from, to));
            if !part.is_empty() {
                marks.push(Mark::Fill(part, paint));
            }
        }
        if self.off {
            marks.push(outline(colours));
        }
        for ((from, to), (sign, _)) in parts.into_iter().zip(self.parts) {
            if to - from >= 30. {
                let corner = ((from + to) / 2. - 11., middle - 11.);
                let ink = quiet(colours.ink, colours.ink_faint);
                marks.push(Mark::Sign(sign, corner, 22., ink));
            }
        }
        let half = |handle: &Handle| wide(&handle.name, NAME);
        let other = self.second.as_ref().map_or(0., half);
        let (one, two) = match second {
            Some(second) => apart((first, second), (half(&self.first), other)),
            None => {
                let room = half(&self.first) / 2.;
                (first.min(SIZE.0 - 2. - room).max(2. + room), 0.)
            }
        };
        if let (Some(handle), Some(x)) = (&self.second, second) {
            marks.extend(self.handle(handle, x, two, colours));
        }
        marks.extend(self.handle(&self.first, first, one, colours));
        if let Some(aside) = &self.aside {
            marks.extend(self.beside(aside, colours));
        }
        marks
    }

    fn ink(&self, wrong: bool, colours: &Palette) -> Rgba {
        match (wrong, self.off) {
            (true, _) => colours.error_soft,
            (_, true) => colours.ink_strong,
            _ => colours.ink,
        }
    }

    fn handle(&self, handle: &Handle, x: f32, middle: f32, colours: &Palette) -> [Mark; 2] {
        let (width, ink) = match (handle.held, self.off) {
            (true, _) => (6., colours.accent_over),
            (_, true) => (4., colours.ink_faint),
            _ => (4., colours.ink),
        };
        let line = vec![(x, LINE.top - 9.), (x, LINE.bottom + 9.)];
        let words = match (handle.wrong, handle.held) {
            (false, true) => colours.accent_over,
            (wrong, _) => self.ink(wrong, colours),
        };
        [
            Mark::Line(line, Pen::new(width, ink)),
            Mark::Words {
                at: (middle, LINE.top - 18.),
                from: From::Middle,
                text: handle.name.clone(),
                letters: NAME,
                ink: words,
            },
        ]
    }

    fn beside(&self, aside: &Aside, colours: &Palette) -> Vec<Mark> {
        let ink = if self.off {
            colours.ink_faint
        } else {
            colours.ink_soft
        };
        let mut x = LINE.left + 2.;
        let mut marks = Vec::new();
        for sign in &aside.signs {
            marks.push(Mark::Sign(*sign, (x, 9.), 18., ink));
            x += 23.;
        }
        marks.push(Mark::Words {
            at: (x + 2., LINE.top - 18.),
            from: From::Start,
            text: aside.text.clone(),
            letters: Letters::new(14., 620.),
            ink: self.ink(aside.wrong, colours),
        });
        marks
    }
}

/// The edge of a line that does not count.
fn outline(colours: &Palette) -> Mark {
    let (wide, high) = (LINE.right - LINE.left, LINE.bottom - LINE.top);
    let area = [LINE.left, LINE.top, wide, high];
    Mark::Frame(area, ROUND, Pen::dashes(1.4, (4., 5.), colours.outline))
}

/// A line that is the same as another one: only its edge, and a sign that says so.
pub fn like_another(sign: Sign, same: Sign, colours: &Palette) -> Vec<Mark> {
    let middle = (LINE.top + LINE.bottom) / 2.;
    let across = (LINE.left + LINE.right) / 2.;
    vec![
        Mark::Sign(sign, (0., middle - 13.), 26., colours.ink_faint),
        outline(colours),
        Mark::Sign(same, (across - 12., middle - 12.), 24., colours.ink_faint),
    ]
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::tokens::{DARK, Hue};

    const RULER: Ruler = Ruler {
        stops: &[(0, 0.), (10, 20.), (100, 60.), (1000, 90.)],
        last: (10_000, 97.),
    };

    fn half(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size / 2.
    }

    fn lane(first: u32, second: Option<u32>) -> Lane {
        let handle = |at: u32| Handle {
            at,
            name: at.to_string().into(),
            wrong: false,
            held: false,
        };
        Lane {
            sign: Sign::Clock,
            ruler: RULER,
            parts: [Hue::Sage, Hue::Lilac, Hue::Teal].map(|hue| (Sign::Clock, hue.rgba())),
            first: handle(first),
            second: second.map(handle),
            aside: None,
            off: false,
        }
    }

    proptest! {
        /// `slider.value.back`, on an uneven line.
        #[test]
        fn the_place_of_a_step_leads_back_to_it(step in 0usize..8) {
            let steps = [5, 10, 40, 100, 300, 1000, 5000, 0];
            let x = RULER.at(steps[step]);
            prop_assert_eq!(RULER.nearest(x.round(), &steps), Some(steps[step]));
        }

        /// `slider.value.limits`, on an uneven line.
        #[test]
        fn a_larger_value_is_never_further_left(a in 1u32..100_000, b in 1u32..100_000) {
            let (small, large) = (a.min(b), a.max(b));
            prop_assert!(RULER.at(small) <= RULER.at(large));
            prop_assert!(RULER.at(large) <= RULER.at(0));
            prop_assert!(RULER.at(small) >= LINE.left);
        }

        #[test]
        fn the_two_names_never_touch(
            first in 44.0..502f32, on in 0.0..458f32,
            wide in 8.0..90f32, other in 8.0..90f32,
        ) {
            let second = (first + on).min(502.);
            let (one, two) = apart((first, second), (wide, other));
            prop_assert!(two - one >= (wide + other) / 2. + 11.99);
            prop_assert!(one - wide / 2. >= 1.99 && two + other / 2. <= SIZE.0 - 1.99);
        }

        /// `slider.grips.apart`, for the handles of a line.
        #[test]
        fn each_handle_is_taken_on_its_own_side(first in 1u32..5000, more in 0u32..5000) {
            let lane = lane(first, Some(first + more));
            let (one, two) = lane.places();
            let two = two.unwrap();
            prop_assert_eq!(lane.taken((one - 9., 60.)), Some(0));
            prop_assert_eq!(lane.taken((two + 9., 60.)), Some(1));
            prop_assert_eq!(lane.taken((one, 5.)), None);
            prop_assert!(!lane.marks(&DARK, &half).is_empty());
        }
    }

    #[test]
    fn nothing_is_taken_beside_a_handle() {
        let lane = lane(40, None);
        let (x, _) = lane.places();
        assert_eq!(lane.taken((x, 60.)), Some(0));
        assert_eq!(lane.taken((x + 27., 60.)), None);
        assert!(Lane::is_beside(-61.) && Lane::is_beside(200.) && !Lane::is_beside(0.));
    }
}
