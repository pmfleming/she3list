//! Where something goes: things side by side, each on a seat, and lines between them.
//! A line is as thick as what flows along it is loud.
//!
//! Everything here is a mark for a [`crate::chart::Drawing`], made by plain functions.
//! At most [`MOST`] seats are seen at once; the owner says which, and how many there are
//! before and after them.

use gpui::{Rgba, SharedString};

use crate::chart::{From, Letters, Mark, Paint, Pen, Spot, Wide};
use crate::fitting::fitting;
use crate::icons::{Icon, Sign};
use crate::theme::mix;
use crate::tokens::{Hue, Palette, radius};

/// From the middle of one seat to that of the next.
const PITCH: f32 = 72.;
/// How high a seat is.
pub const HIGH: f32 = 56.;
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
    Lit(Hue),
    /// It would flow here.
    Meant,
    /// Nobody knows.
    Unsure,
}

impl Flow {
    fn ink(self, colours: &Palette) -> Rgba {
        match self {
            Self::Still => colours.outline,
            Self::Lit(hue) => hue.rgba(),
            Self::Meant => colours.accent_over,
            Self::Unsure => colours.warn,
        }
    }
}

/// How thick a line is for so many percent.
pub fn thick(level: u32) -> f32 {
    2.5 + level.min(100) as f32 * 0.055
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

/// A line from one place to another.
pub fn wire(from: Spot, to: Spot, level: u32, flow: Flow, colours: &Palette) -> Mark {
    let (width, ink) = (thick(level), flow.ink(colours));
    let pen = match flow {
        Flow::Still | Flow::Lit(_) => Pen::new(width, ink),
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
        Flow::Lit(_) | Flow::Meant => ink,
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
    /// It has a green dot: it is in use.
    pub used: bool,
    /// Its name. Cut if it is too long.
    pub name: SharedString,
    /// A few words under it, with a sign.
    pub note: Option<(Option<Sign>, SharedString)>,
    /// Those words are a warning.
    pub warns: bool,
    /// See [`Stand`].
    pub stand: Stand,
}

/// Cuts a text that is too wide.
pub fn cut(text: &str, letters: Letters, room: f32, wide: Wide) -> String {
    fitting(text, room, &|text| wide(text, letters))
}

impl Seat {
    /// What it is made of: `left` and `width` of the seat, and its middle.
    pub fn marks(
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
        marks.push(match self.icon {
            Icon::Art(art) => Mark::Art(art, corner(ART), ART),
            Icon::Sign(sign) => Mark::Sign(sign, corner(SIGN), SIGN, colours.accent_over),
        });
        if self.used {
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
        let foot = if self.note.is_some() {
            middle - 3.
        } else {
            middle + 5.
        };
        let short = cut(&self.name, name, room, wide);
        marks.push(words((x, foot), short, name, ink));
        if let Some((sign, note)) = &self.note {
            let weight = if self.warns { 600. } else { 400. };
            let letters = Letters::new(12., weight);
            let ink = if self.warns { colours.warn } else { soft };
            let mut from = x;
            if let Some(sign) = sign {
                marks.push(Mark::Sign(*sign, (x, middle + 2.5), NOTE, ink));
                from += NOTE + 4.;
            }
            let note = cut(note, letters, room - (from - x), wide);
            marks.push(words((from, middle + 13.), note, letters, ink));
        }
        marks
    }
}

/// Something that is counted at one end of a column, for those that are not seen.
pub fn count(text: SharedString, (left, width): (f32, f32), top: f32, colours: &Palette) -> Mark {
    Mark::Words {
        at: (left + width / 2., top + COUNT / 2. + 4.5),
        from: From::Middle,
        text,
        letters: Letters::new(13., 400.),
        ink: colours.ink_strong,
    }
}

/// Which count of a column of this height is at this place: `true` for the one after
/// all seats, `false` for the one before.
pub fn count_at(height: f32, y: f32) -> Option<bool> {
    if (0. ..=COUNT).contains(&y) {
        Some(false)
    } else if (height - COUNT..=height).contains(&y) {
        Some(true)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::icons::Art;
    use crate::tokens::DARK;

    const ROOM: f32 = 578.;
    const MIDDLE: f32 = 289.;

    fn half(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size / 2.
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
            prop_assert!(places[count - 1] + HIGH / 2. <= ROOM - COUNT);
        }

        #[test]
        fn a_seat_is_found_by_its_place(count in 1..=MOST, at in 0..MOST, off in -28.0..28f32) {
            prop_assume!(at < count);
            let y = seat(count, at, MIDDLE) + off;
            prop_assert_eq!(seat_at(count, y, MIDDLE), Some(at));
            prop_assert_eq!(count_at(ROOM, y), None);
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
        assert_eq!(count_at(ROOM, 3.), Some(false));
        assert_eq!(count_at(ROOM, 570.), Some(true));
    }

    #[test]
    fn louder_is_thicker() {
        assert!(thick(0) > 2. && thick(100) > thick(50));
        assert_eq!(thick(250), thick(100));
    }

    #[test]
    fn a_long_name_is_cut_and_the_note_stays() {
        let seat = Seat {
            icon: Icon::Art(Art::Speaker),
            hue: Hue::Teal,
            used: true,
            name: "A name that is far too long for it".into(),
            note: Some((Some(Sign::Mute), "Muted".into())),
            warns: false,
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
