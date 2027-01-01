//! A stretch of time with up to two handles on it: what holds until the first one, what
//! between them, and what after the second one.
//!
//! The times are far apart, so the line has a [`Ruler`] that is not even. A handle that
//! never comes stands at the right end.
//!
//! [`Handles`] has all of its geometry, as plain functions that need no window. [`Lane`]
//! draws it and is the field.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba, SharedString,
    Styled as _, Window, div, px,
};

use crate::chart::{Area, Drawing, From, Letters, Mark, Paint, Pen, Wide, measured, slice};
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::Sign;
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot as On};
use crate::theme::palette;
use crate::tokens::Palette;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Lane>];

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
    /// What the words say is not valid, or was not saved.
    pub invalid: bool,
    /// The hand or the keys have it.
    pub editing: bool,
}

/// What stands over the line in the place of the names of its handles.
#[derive(Debug, Clone, PartialEq)]
pub struct Aside {
    /// Its signs.
    pub signs: Vec<Sign>,
    /// Its words.
    pub text: SharedString,
    /// See [`Handle::invalid`].
    pub invalid: bool,
}

/// What a line holds: its handles and the parts between them.
#[derive(Debug, Clone, PartialEq)]
pub struct Handles {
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
}

/// What is drawn of a line.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// Its handles.
    Handles(Box<Handles>),
    /// Only its edge and this sign, for a line that has no values of its own: the same as
    /// another one's, or not known.
    Empty(Sign),
}

/// The data of a line.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneData {
    /// Reported as [`Part::Field`], and as what is dragged.
    pub id: Id,
    /// What it sets, for assistive technology.
    pub name: SharedString,
    /// Its values in words, for the same.
    pub value: SharedString,
    /// Why it does not count now. It is drawn in grey then.
    pub asleep: Option<Reason>,
    /// The sign before it.
    pub sign: Sign,
    /// What is drawn of it.
    pub shown: Shown,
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

impl Handles {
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

    /// Everything that is drawn of it, in grey if it `sleeps`.
    fn marks(&self, sleeps: bool, colours: &Palette, wide: Wide) -> Vec<Mark> {
        let (high, middle) = (LINE.bottom - LINE.top, (LINE.top + LINE.bottom) / 2.);
        let (first, second) = self.places();
        let quiet = |ink, off| if sleeps { off } else { ink };
        let end = second.unwrap_or(LINE.right);
        let mut marks = Vec::new();
        let parts = [(LINE.left, first), (first, end), (end, LINE.right)];
        let inside = [LINE.left, LINE.top, LINE.right - LINE.left, high];
        for ((from, to), (_, ink)) in parts.into_iter().zip(self.parts) {
            let paint = Paint::Flat(quiet(ink, colours.control));
            let part = slice(inside, ROUND, (from, to));
            if !part.is_empty() {
                marks.push(Mark::Fill(part, paint));
            }
        }
        if sleeps {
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
            marks.extend(handle.marks((x, two), sleeps, colours));
        }
        marks.extend(self.first.marks((first, one), sleeps, colours));
        if let Some(aside) = &self.aside {
            marks.extend(aside.marks(sleeps, colours));
        }
        marks
    }
}

/// The colour of words over the line.
fn ink(invalid: bool, sleeps: bool, colours: &Palette) -> Rgba {
    match (invalid, sleeps) {
        (true, _) => colours.error_soft,
        (_, true) => colours.ink_strong,
        _ => colours.ink,
    }
}

impl Handle {
    /// Its stroke at `x`, and its name with its middle there.
    fn marks(&self, (x, middle): (f32, f32), sleeps: bool, colours: &Palette) -> [Mark; 2] {
        let (width, stroke) = match (self.editing, sleeps) {
            (true, _) => (6., colours.accent_over),
            (_, true) => (4., colours.ink_faint),
            _ => (4., colours.ink),
        };
        let line = vec![(x, LINE.top - 9.), (x, LINE.bottom + 9.)];
        let words = match (self.invalid, self.editing) {
            (false, true) => colours.accent_over,
            (invalid, _) => ink(invalid, sleeps, colours),
        };
        [
            Mark::Line(line, Pen::new(width, stroke)),
            Mark::Words {
                at: (middle, LINE.top - 18.),
                from: From::Middle,
                text: self.name.clone(),
                letters: NAME,
                ink: words,
            },
        ]
    }
}

impl Aside {
    fn marks(&self, sleeps: bool, colours: &Palette) -> Vec<Mark> {
        let quiet = if sleeps {
            colours.ink_faint
        } else {
            colours.ink_soft
        };
        let mut x = LINE.left + 2.;
        let mut marks = Vec::new();
        for sign in &self.signs {
            marks.push(Mark::Sign(*sign, (x, 9.), 18., quiet));
            x += 23.;
        }
        marks.push(Mark::Words {
            at: (x + 2., LINE.top - 18.),
            from: From::Start,
            text: self.text.clone(),
            letters: Letters::new(14., 620.),
            ink: ink(self.invalid, sleeps, colours),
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

/// Has the hand gone so far up or down that it lets the handle go?
pub fn is_beside(y: f32) -> bool {
    !(-60. ..=SIZE.1 + 60.).contains(&y)
}

impl LaneData {
    /// Everything that is drawn, in pixels.
    pub fn marks(&self, colours: &Palette, wide: Wide) -> Vec<Mark> {
        let middle = (LINE.top + LINE.bottom) / 2.;
        let sleeps = self.asleep.is_some();
        let (ink, more) = match &self.shown {
            Shown::Handles(handles) => {
                let ink = match sleeps {
                    true => colours.ink_faint,
                    false => colours.ink_strong,
                };
                (ink, handles.marks(sleeps, colours, wide))
            }
            Shown::Empty(sign) => {
                let corner = ((LINE.left + LINE.right) / 2. - 12., middle - 12.);
                let sign = Mark::Sign(*sign, corner, 24., colours.ink_faint);
                (colours.ink_faint, vec![outline(colours), sign])
            }
        };
        let mut marks = vec![Mark::Sign(self.sign, (0., middle - 13.), 26., ink)];
        marks.extend(more);
        marks
    }
}

/// A stretch of time with up to two handles on it. Draws a [`LaneData`]. The hand takes it
/// anywhere on its picture; which handle that is, [`Handles::taken`] knows.
#[derive(IntoElement)]
pub struct Lane {
    data: LaneData,
    reporter: Reporter,
}

impl Lane {
    /// It is as large as [`SIZE`].
    pub fn new(data: LaneData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Lane {
    type Data = LaneData;
    const PURPOSE: &'static str =
        "A long stretch of time with up to two handles: when one thing ends and the next begins.";
    const SCENES: &'static [&'static str] = &["lanes"];

    fn describe(data: &LaneData) -> Described {
        let editing = match &data.shown {
            Shown::Handles(all) => {
                all.first.editing || all.second.as_ref().is_some_and(|it| it.editing)
            }
            Shown::Empty(_) => false,
        };
        Described::new(Kind::Slider {
            name: data.name.clone(),
            value: data.value.clone(),
        })
        .asleep(data.asleep.clone())
        .is(State::Editing, editing)
        .reports(Reports::Press(Part::Field(data.id, On::Whole)))
        .with_picture(data.id)
    }
}

impl RenderOnce for Lane {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let marks = data.marks(palette(cx), &measured(cx));
        let place = div().id(("lane", data.id)).relative().flex_none();
        let place = place.w(px(SIZE.0)).h(px(SIZE.1));
        let place = place
            .child(Drawing::new(marks))
            .child(said.track(&reporter));
        said.put_on(place, Some(&reporter))
    }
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

    fn handles(first: u32, second: Option<u32>) -> Handles {
        let handle = |at: u32| Handle {
            at,
            name: at.to_string().into(),
            invalid: false,
            editing: false,
        };
        Handles {
            ruler: RULER,
            parts: [Hue::Sage, Hue::Lilac, Hue::Teal].map(|hue| (Sign::Clock, hue.rgba())),
            first: handle(first),
            second: second.map(handle),
            aside: None,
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
            let handles = handles(first, Some(first + more));
            let (one, two) = handles.places();
            let two = two.unwrap();
            prop_assert_eq!(handles.taken((one - 9., 60.)), Some(0));
            prop_assert_eq!(handles.taken((two + 9., 60.)), Some(1));
            prop_assert_eq!(handles.taken((one, 5.)), None);
            prop_assert!(!handles.marks(false, &DARK, &half).is_empty());
        }
    }

    #[test]
    fn nothing_is_taken_beside_a_handle() {
        let handles = handles(40, None);
        let (x, _) = handles.places();
        assert_eq!(handles.taken((x, 60.)), Some(0));
        assert_eq!(handles.taken((x + 27., 60.)), None);
        assert!(is_beside(-61.) && is_beside(200.) && !is_beside(0.));
    }
}
