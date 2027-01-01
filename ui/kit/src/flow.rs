//! Where something goes: things side by side, each on a seat, and lines between them.
//! A line is as thick as what flows along it is loud.
//!
//! The seats are a [`Column`]. The lines and their ends are marks for the
//! [`crate::chart::Drawing`] that lies under it, made by plain functions. At most [`MOST`]
//! seats are seen at once; the owner says which, and how many there are before and after
//! them.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba,
    SharedString, Styled as _, Window, div,
};

use crate::chart::{
    Area, Drawing, Fitted, From, Letters, Mark, Paint, Pen, Spot, Wide, scaled, wide,
};
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::fitting::fitting;
use crate::icons::{Icon, Sign};
use crate::reason::Reason;
use crate::row::tone_colour;
use crate::seam::{Id, Part, Reporter, Spot as On};
use crate::status::Tone;
use crate::theme::{mix, palette};
use crate::tokens::{Hue, Palette, radius};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Column>];

/// From the middle of one seat to that of the next.
const PITCH: f32 = 72.;
/// How high a seat is.
const HIGH: f32 = 56.;
/// How high a column is: [`MOST`] seats, and a line above and below that counts the others.
pub const HEIGHT: f32 = 578.;
/// The middle of a column, around which its seats stand.
pub const MIDDLE: f32 = HEIGHT / 2.;
/// So many are seen at most.
pub const MOST: usize = 7;
/// How high the line is that counts those that are not seen.
const COUNT: f32 = 28.;

/// The middle of a seat, one of `count`, that stand around the height `middle`.
pub fn seat(count: usize, at: usize, middle: f32) -> f32 {
    let around = count.saturating_sub(1) as f32 / 2.;
    middle + (at as f32 - around) * PITCH
}

/// The seat at this height, if there is one.
pub fn seat_at(count: usize, y: f32, middle: f32) -> Option<usize> {
    (0..count).find(|at| (seat(count, *at, middle) - y).abs() <= HIGH / 2.)
}

/// How a line looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flow {
    /// Nothing flows.
    Still,
    /// It flows, in this colour.
    Moving(Hue),
    /// It would flow here.
    Meant,
    /// Nobody knows.
    Unsure,
}

impl Flow {
    fn ink(self, colours: &Palette) -> Rgba {
        match self {
            Self::Still => colours.outline,
            Self::Moving(hue) => hue.rgba(),
            Self::Meant => colours.accent_over,
            Self::Unsure => colours.warn,
        }
    }
}

/// How thick a line is for this share of the full loudness, 0 to 1.
pub fn thick(share: f32) -> f32 {
    2.5 + share.clamp(0., 1.) * 5.5
}

/// The places along a line that leaves and arrives level.
pub fn bend((x0, y0): Spot, (x1, y1): Spot) -> Vec<Spot> {
    const PIECES: usize = 32;
    if y0 == y1 {
        return vec![(x0, y0), (x1, y1)];
    }
    let half = (x1 - x0) / 2.;
    let on = |n: usize| {
        let t = n as f32 / PIECES as f32;
        let u = 1. - t;
        let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
        let x = a * x0 + b * (x0 + half) + c * (x1 - half) + d * x1;
        (x, (a + b) * y0 + (c + d) * y1)
    };
    (0..=PIECES).map(on).collect()
}

/// A line from one place to another, for this share of the full loudness.
pub fn wire(from: Spot, to: Spot, share: f32, flow: Flow, colours: &Palette) -> Mark {
    let (width, ink) = (thick(share), flow.ink(colours));
    let pen = match flow {
        Flow::Still | Flow::Moving(_) => Pen::new(width, ink),
        // The ends of the pieces are round and reach into the gaps.
        Flow::Meant | Flow::Unsure => {
            let reach = width.min(5.);
            Pen::dashes(width, (8. - reach, 6. + reach), ink)
        }
    };
    Mark::Line(bend(from, to), pen)
}

/// The end of a line at a seat.
pub fn jack(at: Spot, flow: Flow, colours: &Palette) -> Vec<Mark> {
    let ink = flow.ink(colours);
    let ground = match flow {
        Flow::Moving(_) | Flow::Meant => ink,
        Flow::Still | Flow::Unsure => colours.view,
    };
    vec![
        Mark::Disc(at, 4.5, ground),
        Mark::Circle(at, 4.5, Pen::new(2.5, ink)),
    ]
}

/// How a seat stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stand {
    /// It does not.
    #[default]
    Plain,
    /// It has not to do with what is shown.
    Aside,
    /// It is the one that is set.
    Chosen,
    /// The marker is on it.
    Marked,
}

/// Something on a seat.
#[derive(Debug, Clone, PartialEq)]
pub struct Seat {
    /// Its picture.
    pub icon: Icon,
    /// The colour of that.
    pub hue: Hue,
    /// It is in use now, and has a green dot.
    pub live: bool,
    /// Its name. Cut if it is too long.
    pub name: SharedString,
    /// A few quiet words that tell it from another one of its name. They stand under the
    /// name, or behind it if its value stands there.
    pub note: SharedString,
    /// A sign before its value.
    pub sign: Option<Sign>,
    /// How it stands, in a few words under its name. Empty for none.
    pub value: SharedString,
    /// How the value sounds. Anything but plain is heavier.
    pub tone: Tone,
    /// What its sign and its look say, if its value does not. Only assistive technology is
    /// told of it.
    pub says: SharedString,
    /// See [`Stand`].
    pub stand: Stand,
}

/// Cuts a text that is too wide.
pub fn cut(text: &str, letters: Letters, room: f32, wide: Wide) -> String {
    fitting(text, room, &|text| wide(text, letters))
}

impl Seat {
    /// Its name with what tells it from another one.
    pub fn whole_name(&self) -> SharedString {
        match self.note.as_ref() {
            "" => self.name.clone(),
            note => format!("{}, {note}", self.name).into(),
        }
    }

    /// What it says of itself.
    fn describe(&self) -> Described {
        let kind = Kind::Thing {
            name: self.whole_name(),
            chosen: self.stand == Stand::Chosen,
        };
        Described::new(kind)
            .is(State::Live, self.live)
            .says(self.value.clone())
            .says(self.says.clone())
    }

    /// What stands in its two lines.
    fn lines(&self) -> (SharedString, &SharedString) {
        match self.value.as_ref() {
            "" => (self.name.clone(), &self.note),
            _ => (self.whole_name(), &self.value),
        }
    }

    /// What it is made of: `left` and `width` of the seat, and its middle.
    fn marks(
        &self,
        (left, width): (f32, f32),
        middle: f32,
        colours: &Palette,
        wide: Wide,
    ) -> Vec<Mark> {
        const DISC: f32 = 44.;
        const ART: f32 = 28.;
        const SIGN: f32 = 24.;
        const NOTE: f32 = 13.;
        let top = middle - HIGH / 2.;
        let mut marks = Vec::new();
        let area = [left, top, width, HIGH];
        let round = f32::from(radius::CORNER);
        let ground = match self.stand {
            Stand::Chosen => Some(colours.chosen),
            Stand::Marked => Some(colours.control),
            Stand::Plain | Stand::Aside => None,
        };
        if let Some(ground) = ground {
            marks.push(Mark::Box(area, round, Paint::Flat(ground)));
        }
        if self.stand == Stand::Marked {
            marks.push(Mark::Frame(area, round, Pen::new(2., colours.accent_over)));
        }
        let aside = self.stand == Stand::Aside;
        let disc = (left + 4. + DISC / 2., middle);
        let tint = if aside {
            colours.control
        } else {
            mix(self.hue.rgba(), 0.2, colours.view)
        };
        marks.push(Mark::Disc(disc, DISC / 2., tint));
        let corner = |side: f32| (disc.0 - side / 2., disc.1 - side / 2.);
        match self.icon {
            Icon::Art(art) => marks.push(Mark::Art(art, corner(ART), ART)),
            Icon::Sign(sign) => {
                marks.push(Mark::Sign(sign, corner(SIGN), SIGN, colours.accent_over));
            }
            Icon::Cell(cell) => marks.extend(cell.marks(corner(ART), ART)),
        }
        if self.live {
            let at = (disc.0 + 18., disc.1 + 18.);
            marks.push(Mark::Disc(at, 5., ground.unwrap_or(colours.card)));
            marks.push(Mark::Disc(at, 3., colours.ok));
        }
        let x = left + 4. + DISC + 8.;
        let room = left + width - 4. - x;
        let name = Letters::new(14., if aside { 450. } else { 500. });
        let words = |at: Spot, text: String, letters, ink| Mark::Words {
            at,
            from: From::Start,
            text: text.into(),
            letters,
            ink,
        };
        let (ink, soft) = match self.stand {
            Stand::Chosen => (colours.on_chosen, colours.accent_over),
            Stand::Aside => (colours.ink_soft, colours.ink_soft),
            Stand::Plain | Stand::Marked => (colours.ink, colours.ink_soft),
        };
        let (first, second) = self.lines();
        let foot = if second.is_empty() {
            middle + 5.
        } else {
            middle - 3.
        };
        let short = cut(&first, name, room, wide);
        marks.push(words((x, foot), short, name, ink));
        if !second.is_empty() {
            let (weight, ink) = match self.tone {
                Tone::Plain => (400., soft),
                tone => (600., tone_colour(tone, colours)),
            };
            let letters = Letters::new(12., weight);
            let mut from = x;
            if let Some(sign) = self.sign {
                marks.push(Mark::Sign(sign, (x, middle + 2.5), NOTE, ink));
                from += NOTE + 4.;
            }
            let second = cut(second, letters, room - (from - x), wide);
            marks.push(words((from, middle + 13.), second, letters, ink));
        }
        marks
    }
}

/// The data of a column of seats.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnData {
    /// The field it belongs to.
    pub id: Id,
    /// What these things are, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports the hand.
    pub asleep: Option<Reason>,
    /// The things that are seen, at most [`MOST`].
    pub places: Vec<Seat>,
    /// How many there are before them, such as "2 more ↑". Empty for none.
    pub before: SharedString,
    /// The same of those after them.
    pub after: SharedString,
    /// Where the marker is among them, in words. Empty if it is on none. Only assistive
    /// technology is told of it.
    pub says: SharedString,
}

/// Things on their seats, one under the other. Draws a [`ColumnData`] in the room it is given,
/// and lets the hand take hold of them.
#[derive(IntoElement)]
pub struct Column {
    data: ColumnData,
    width: f32,
    inset: f32,
    reporter: Reporter,
}

impl Column {
    /// A column that is `width` wide where there is room, and [`HEIGHT`] high.
    pub fn new(data: ColumnData, width: f32, reporter: &Reporter) -> Self {
        Self {
            data,
            width,
            inset: 0.,
            reporter: reporter.clone(),
        }
    }

    /// Its seats keep so far away from its edges, where a ring can be.
    #[must_use]
    pub fn inset(mut self, inset: f32) -> Self {
        self.inset = inset;
        self
    }
}

/// What a column is made of. `left` and `width` are those of its seats.
fn column(
    data: &ColumnData,
    (left, width): (f32, f32),
    colours: &Palette,
    wide: Wide,
) -> Vec<Mark> {
    let count = data.places.len();
    let seats = data.places.iter().enumerate();
    let mut marks: Vec<Mark> = seats
        .flat_map(|(at, place)| place.marks((left, width), seat(count, at, MIDDLE), colours, wide))
        .collect();
    for (text, top) in [(&data.before, 0.), (&data.after, HEIGHT - COUNT)] {
        if !text.is_empty() {
            marks.push(Mark::Words {
                at: (left + width / 2., top + COUNT / 2. + 4.5),
                from: From::Middle,
                text: text.clone(),
                letters: Letters::new(13., 400.),
                ink: colours.ink_strong,
            });
        }
    }
    marks
}

impl Component for Column {
    type Data = ColumnData;
    const PURPOSE: &'static str =
        "Things on their seats, one under the other, beside what they have to do with.";
    const SCENES: &'static [&'static str] = &["seats"];

    fn describe(data: &ColumnData) -> Described {
        let kind = Kind::Things {
            name: data.name.clone(),
        };
        // Where the marker is comes first: that changes while it is moved.
        Described::new(kind)
            .asleep(data.asleep.clone())
            .says(data.says.clone())
            .says(data.before.clone())
            .says(data.after.clone())
            .reports(Reports::Press(Part::Field(data.id, On::Whole)))
            .with_picture(data.id)
            .with_things(data.id, data.places.iter().map(Seat::describe))
    }
}

/// The places of its seats on a picture that is drawn `by` times as large as it was meant.
fn places(count: usize, (left, width): (f32, f32), by: f32) -> impl Iterator<Item = Area> {
    (0..count).map(move |at| {
        let top = seat(count, at, MIDDLE) - HIGH / 2.;
        Area {
            left: left * by,
            top: top * by,
            right: (left + width) * by,
            bottom: (top + HIGH) * by,
        }
    })
}

impl RenderOnce for Column {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self.data);
        let Self {
            data,
            width,
            inset,
            reporter,
        } = self;
        let (id, hand) = (data.id, said.track(&reporter));
        let (over, hears) = (said.clone(), reporter.clone());
        let draw = move |by: f32, window: &mut Window, cx: &mut App| -> AnyElement {
            let seats = (inset, width - 2. * inset);
            let places = places(data.places.len(), seats, by);
            let marks = column(&data, seats, palette(cx), &|text, letters| {
                wide(text, letters, window)
            });
            div()
                .relative()
                .size_full()
                .child(Drawing::new(scaled(marks, by)))
                .child(hand)
                .children(over.things(&hears, places.map(Into::into)))
                .into_any_element()
        };
        let picture = div()
            .id(("column", id))
            .size_full()
            .child(Fitted::new((width, HEIGHT), draw));
        said.put_on(picture, Some(&reporter))
    }
}

/// Which count of a column is at this height: `true` for the one after all seats, `false`
/// for the one before.
pub fn count_at(y: f32) -> Option<bool> {
    if (0. ..=COUNT).contains(&y) {
        Some(false)
    } else if (HEIGHT - COUNT..=HEIGHT).contains(&y) {
        Some(true)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::icons::{Art, Cell, Fill};
    use crate::tokens::DARK;

    fn half(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size / 2.
    }

    #[test]
    fn a_battery_is_as_large_as_any_other_picture_of_a_seat() {
        let full = Cell {
            percent: 100,
            fill: Fill::Good,
            charges: false,
        };
        // The case and the cap, on a ground of 32.
        let marks = full.marks((100., 50.), 64.);
        let boxes: Vec<_> = (marks.iter())
            .filter_map(|it| match it {
                Mark::Box(area, ..) => Some(*area),
                _ => None,
            })
            .collect();
        assert_eq!(boxes[0], [123., 53., 18., 8.]);
        assert_eq!(boxes[1], [113., 58., 38., 52.]);
    }

    proptest! {
        /// `flow.seats.apart`
        #[test]
        fn no_two_seats_touch_and_all_are_on_the_picture(count in 1..=MOST) {
            let places: Vec<f32> = (0..count).map(|at| seat(count, at, MIDDLE)).collect();
            for pair in places.windows(2) {
                prop_assert!(pair[1] - pair[0] > HIGH);
            }
            // The lines that count are above and below.
            prop_assert!(places[0] - HIGH / 2. >= COUNT);
            prop_assert!(places[count - 1] + HIGH / 2. <= HEIGHT - COUNT);
        }

        #[test]
        fn a_seat_is_found_by_its_place(count in 1..=MOST, at in 0..MOST, off in -28.0..28f32) {
            prop_assume!(at < count);
            let y = seat(count, at, MIDDLE) + off;
            prop_assert_eq!(seat_at(count, y, MIDDLE), Some(at));
            prop_assert_eq!(count_at(y), None);
        }

        #[test]
        fn a_line_leaves_and_arrives_level(y0 in 0.0..600f32, y1 in 0.0..600f32) {
            let line = bend((198., y0), (240., y1));
            prop_assert_eq!(line[0], (198., y0));
            let last = line[line.len() - 1];
            prop_assert!((last.0 - 240.).abs() < 0.01 && (last.1 - y1).abs() < 0.01);
            for pair in line.windows(2) {
                prop_assert!(pair[1].0 > pair[0].0);
                let (low, high) = (y0.min(y1) - 0.1, y0.max(y1) + 0.1);
                prop_assert!((low..=high).contains(&pair[1].1));
            }
        }

        #[test]
        fn a_cut_name_has_room(name in "[A-Za-z ]{0,40}", room in 10.0..200f32) {
            let letters = Letters::new(14., 500.);
            prop_assert!(half(&cut(&name, letters, room, &half), letters) <= room);
        }
    }

    /// A name comes from a program, and can be of any length.
    #[test]
    fn a_long_name_is_not_measured_again_and_again() {
        let measured = std::cell::Cell::new(0);
        let wide = |text: &str, letters: Letters| {
            measured.set(measured.get() + text.chars().count());
            half(text, letters)
        };
        for text in ["Paper Boat ".repeat(455), "paperboat".repeat(556)] {
            measured.set(0);
            let short = cut(&text, Letters::new(14., 500.), 130., &wide);
            assert!(short.ends_with('…'));
            assert!(measured.get() < 1_000, "{} letters", measured.get());
        }
    }

    #[test]
    fn between_two_seats_is_none() {
        assert_eq!(seat_at(2, MIDDLE, MIDDLE), None);
        assert_eq!(seat_at(0, MIDDLE, MIDDLE), None);
        assert_eq!(count_at(3.), Some(false));
        assert_eq!(count_at(570.), Some(true));
    }

    #[test]
    fn louder_is_thicker() {
        assert!(thick(0.) > 2. && thick(1.) > thick(0.5));
        assert_eq!(thick(2.5), thick(1.));
    }

    #[test]
    fn a_long_name_is_cut_and_the_note_stays() {
        let seat = Seat {
            icon: Icon::Art(Art::Speaker),
            hue: Hue::Teal,
            live: true,
            name: "A name that is far too long for it".into(),
            note: "".into(),
            sign: Some(Sign::Mute),
            value: "Muted".into(),
            tone: Tone::Plain,
            says: "".into(),
            stand: Stand::Plain,
        };
        let marks = seat.marks((8., 184.), MIDDLE, &DARK, &half);
        let words: Vec<&str> = (marks.iter())
            .filter_map(|mark| match mark {
                Mark::Words { text, .. } => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(words.len(), 2);
        assert!(words[0].starts_with("A name") && words[0].ends_with('…'));
        assert_eq!(words[1], "Muted");
    }
}
