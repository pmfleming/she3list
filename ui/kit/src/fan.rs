//! A level as a fan of waves: one wave for every 5%, and a thick one at the level
//! itself. It is set by the keys of its owner, and by the pointer: the hand takes hold
//! of the wave under it.
//!
//! What it looks like and where the hand is on it are plain functions, so both can be
//! tested without a window. The rules of the hand, such as how near it has to be, belong
//! to the owner: this only says which wave is the nearest and how far away it is.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div,
};

use crate::chart::{Drawing, Fitted, From, Letters, Mark, Pen, Spot, Step, Wide, scaled, wide};
use crate::declare::{Described, Kind};
use crate::icons::Sign;
use crate::reason::Reason;
use crate::seam::{Grip, Id, Reporter};
use crate::theme::palette;
use crate::tokens::{Hue, Palette};

/// How high the picture is.
pub const HEIGHT: f32 = 468.;
/// The line in its middle, from the top.
pub const MIDDLE: f32 = 289.;
/// The wave of 0% is this far from the left edge,
const FROM: f32 = 10.;
/// and so much of the width has no waves.
const BESIDE: f32 = 24.;
/// The hand is on the wave of 100% up to so far outside of it: to the edge of the picture.
const OUTSIDE: f32 = BESIDE - FROM;
/// Half the height of the wave of 0%, and how much each percent adds.
const RISE: (f32, f32) = (14., 1.45);
/// A wave is a piece of a circle this much larger than half its height.
const BEND: f32 = 1.45;
/// A percent for every wave.
const EVERY: u32 = 5;
/// The highest level that has a wave.
const MOST: u32 = 100;

/// The wave of a level: where it crosses the middle line, half its height, and the
/// radius of its circle.
fn wave(width: f32, level: u32) -> (f32, f32, f32) {
    let level = level.min(MOST) as f32;
    let half = RISE.0 + RISE.1 * level;
    let x = FROM + (width - BESIDE) * level / 100.;
    (x, half, half * BEND)
}

/// Where the wave of a level is, `above` pixels over the middle line or under it.
/// `None` if it does not reach so far.
pub fn place(width: f32, level: u32, above: f32) -> Option<f32> {
    let (x, half, radius) = wave(width, level);
    (above.abs() <= half).then(|| x - radius + (radius * radius - above * above).sqrt())
}

/// Its outline.
fn way(width: f32, level: u32) -> Vec<Step> {
    let (_, half, radius) = wave(width, level);
    let x = place(width, level, half).unwrap_or(0.);
    vec![
        Step::To((x, MIDDLE - half)),
        Step::Arc(radius, (x, MIDDLE + half)),
    ]
}

/// How far a place is from a wave itself: from its circle, or from one of its ends for a
/// place over or under it. The second number says how far it is outside of the circle, for
/// a place that is beside the wave and to the right of it.
fn away(width: f32, level: u32, (x, above): Spot) -> (f32, Option<f32>) {
    let (at, half, radius) = wave(width, level);
    // The middle of the circle, as seen from the middle of the wave.
    let (x, end) = (
        x - at + radius,
        (radius * radius - half * half).max(0.).sqrt(),
    );
    // Between the two lines from there through the ends?
    if x > 0. && above.abs() * end <= x * half {
        let out = x.hypot(above) - radius;
        return (out.abs(), (out >= 0.).then_some(out));
    }
    ((x - end).hypot(above.abs() - half), None)
}

/// The level whose wave is the nearest to a place on the picture, and how many pixels
/// away it is. Left of the first wave it is 0%, and a little to the right of the last one
/// 100%, as if the hand were on the wave. The corners beside its ends are empty.
pub fn nearest(width: f32, (x, y): Spot) -> (u32, f32) {
    let above = y - MIDDLE;
    if let Some(first) = place(width, 0, above)
        && x <= first
        && x > -BESIDE
    {
        return (0, 0.);
    }
    if let (_, Some(out)) = away(width, MOST, (x, above)) {
        return (MOST, (out - OUTSIDE).max(0.));
    }
    let mut found = (0, f32::MAX);
    for level in 0..=MOST {
        let (off, _) = away(width, level, (x, above));
        if off < found.1 {
            found = (level, off);
        }
    }
    found
}

/// The same for the hand on a picture that may have been drawn smaller. `width` is that
/// of the picture as it was meant.
pub fn under(width: f32, grip: Grip) -> (u32, f32) {
    let by = (grip.width as f32 / width).max(0.1);
    nearest(width, (grip.x as f32 / by, grip.y as f32 / by))
}

/// How the waves up to the level look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Waves {
    /// In the colour of the thing.
    #[default]
    Plain,
    /// Grey: nothing comes through.
    Quiet,
    /// Dotted, in the colour of sand: it sounds worse than it could.
    Poor,
}

/// How the level itself stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hold {
    /// It is this.
    #[default]
    Known,
    /// It was asked for.
    Asked,
    /// Nobody knows whether it holds.
    Unsure,
}

/// The data of a fan.
#[derive(Debug, Clone, PartialEq)]
pub struct FanData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports the hand.
    pub asleep: Option<Reason>,
    /// The level in words, for the same.
    pub value: SharedString,
    /// The colour of what it belongs to.
    pub hue: Hue,
    /// In percent. More than 100 is shown as a number; the waves end at 100. `None` if
    /// nobody knows it: then there are no waves, only a line.
    pub level: Option<u32>,
    /// See [`Waves`]. With an unknown level: whether the line is thin.
    pub waves: Waves,
    /// See [`Hold`].
    pub hold: Hold,
    /// The one it was before it was taken into the hand.
    pub was: Option<u32>,
    /// One that is typed. It takes the place of the number.
    pub typed: Option<u32>,
    /// Why nothing is heard although there is a level, before the number.
    pub sign: Option<Sign>,
}

/// What a fan is made of, for a picture so wide.
pub fn marks(data: &FanData, width: f32, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let hue = data.hue.rgba();
    let quiet = data.waves == Waves::Quiet;
    let Some(level) = data.level else {
        let pen = if quiet {
            Pen::new(3., colours.outline)
        } else {
            Pen::new(6., hue)
        };
        let line = vec![(FROM, MIDDLE), (width, MIDDLE)];
        return vec![Mark::Line(line, pen)];
    };
    let mut marks: Vec<Mark> = (1..=MOST / EVERY)
        .map(|at| {
            let at = at * EVERY;
            let pen = match data.waves {
                _ if at > level => Pen::new(4., colours.control_over),
                Waves::Plain => Pen::new(4., hue),
                Waves::Quiet => Pen::new(4., colours.ink_faint),
                Waves::Poor => Pen::dashes(4., (1., 8.), Hue::Sand.rgba()),
            };
            Mark::Way(way(width, at), pen)
        })
        .collect();
    if let Some(was) = data.was.filter(|was| *was != level) {
        let pen = Pen::dashes(2., (3., 6.), colours.ink);
        marks.push(Mark::Way(way(width, was), pen));
    }
    let knob = match data.hold {
        Hold::Unsure => colours.warn,
        Hold::Asked => colours.selection,
        Hold::Known if quiet => colours.ink_soft,
        Hold::Known => colours.accent_over,
    };
    marks.push(Mark::Way(way(width, level), Pen::new(8., knob)));
    if let Some(typed) = data.typed {
        let pen = Pen::dashes(3., (3., 7.), colours.accent_over);
        marks.push(Mark::Way(way(width, typed), pen));
    }
    marks.extend(number(data, level, width, colours, wide));
    marks
}

/// The number over the waves, with the reason why nothing is heard before it.
fn number(data: &FanData, level: u32, width: f32, colours: &Palette, wide: Wide) -> Vec<Mark> {
    const LARGE: Letters = Letters::new(60., 650.);
    const SMALL: Letters = Letters::new(28., 500.);
    const SIGN: f32 = 30.;
    /// The line the letters stand on, and the middle of a sign beside them.
    const FOOT: f32 = 75.;
    const HEART: f32 = 54.;
    let digits = data.typed.unwrap_or(level).to_string();
    let unit = match data.hold {
        Hold::Unsure if data.typed.is_none() => " % ?",
        _ => " %",
    };
    let ink = match data.hold {
        _ if data.typed.is_some() => colours.accent_over,
        Hold::Unsure => colours.warn,
        Hold::Asked => colours.selection,
        Hold::Known if data.sign.is_some() => colours.ink_faint,
        Hold::Known => colours.ink,
    };
    let beside = if data.hold == Hold::Unsure {
        colours.warn
    } else {
        colours.ink_soft
    };
    let before = if data.sign.is_some() { SIGN + 8. } else { 0. };
    let first = wide(&digits, LARGE);
    let left = (width - before - first - wide(unit, SMALL)) / 2.;
    let mut marks = Vec::new();
    if let Some(sign) = data.sign {
        marks.push(Mark::Sign(sign, (left, HEART - SIGN / 2.), SIGN, beside));
    }
    let words = |x: f32, text: String, letters: Letters, ink| Mark::Words {
        at: (x, FOOT),
        from: From::Start,
        text: text.into(),
        letters,
        ink,
    };
    marks.push(words(left + before, digits, LARGE, ink));
    marks.push(words(
        left + before + first,
        unit.into(),
        SMALL,
        colours.ink_soft,
    ));
    marks
}

/// Draws a [`FanData`] in the room it is given, and lets the hand take hold of it.
#[derive(IntoElement)]
pub struct Fan {
    data: FanData,
    width: f32,
    reporter: Reporter,
}

impl Fan {
    /// A fan that is `width` wide where there is room, and [`HEIGHT`] high.
    pub fn new(data: FanData, width: f32, reporter: &Reporter) -> Self {
        Self {
            data,
            width,
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for Fan {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            data,
            width,
            reporter,
        } = self;
        let id = data.id;
        let kind = Kind::Slider {
            name: data.name.clone(),
            value: data.value.clone(),
        };
        let said = Described::new(kind)
            .asleep(data.asleep.clone())
            .with_picture(id);
        let hand = said.track(&reporter);
        let draw = move |by: f32, window: &mut Window, cx: &mut App| -> AnyElement {
            let colours = palette(cx);
            let marks = marks(&data, width, colours, &|text, letters| {
                wide(text, letters, window)
            });
            div()
                .relative()
                .size_full()
                .child(Drawing::new(scaled(marks, by)))
                .child(hand)
                .into_any_element()
        };
        let picture = div()
            .id(("fan", id))
            .debug_selector(|| format!("fan-{id}"))
            .cursor_ew_resize()
            .size_full()
            .child(Fitted::new((width, HEIGHT), draw));
        said.put_on(picture, None)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::tokens::DARK;

    fn fan(level: Option<u32>) -> FanData {
        FanData {
            id: 1,
            name: "Level".into(),
            asleep: None,
            value: "60%".into(),
            hue: Hue::Steel,
            level,
            waves: Waves::Plain,
            hold: Hold::Known,
            was: None,
            typed: None,
            sign: None,
        }
    }

    /// Letters as wide as half their size.
    fn drawn(data: &FanData) -> Vec<Mark> {
        marks(data, 190., &DARK, &|text, letters| {
            text.chars().count() as f32 * letters.size / 2.
        })
    }

    fn words(marks: &[Mark]) -> String {
        let words = marks.iter().filter_map(|mark| match mark {
            Mark::Words { text, .. } => Some(text.to_string()),
            _ => None,
        });
        words.collect()
    }

    /// The colours of the waves, from the left, without the thick one.
    fn lit(marks: &[Mark]) -> usize {
        let hue = Hue::Steel.rgba();
        let lit = |mark: &&Mark| matches!(mark, Mark::Way(_, pen) if pen.ink == hue);
        marks.iter().filter(lit).count()
    }

    proptest! {
        /// `fan.level.back`
        #[test]
        fn the_place_of_a_level_leads_back_to_it(
            width in 150.0..220f32, level in 0..=100u32, share in -1.0..1f32,
        ) {
            let (_, half, _) = wave(width, level);
            let above = half * share;
            let x = place(width, level, above).unwrap();
            // No wave meets another one, not even at the ends.
            let (found, off) = nearest(width, (x, MIDDLE + above));
            prop_assert_eq!(found, level);
            prop_assert!(off < 0.01, "{off}");
        }

        /// `fan.hand.near`: how far away the hand is said to be is how far it is from the nearest point of
        /// all waves, but for the strips beside the first one and the last.
        #[test]
        fn a_place_is_as_far_from_the_waves_as_it_looks(
            width in 150.0..220f32, x in 0.0..260f32, y in 60.0..HEIGHT,
        ) {
            let points = (0..=MOST).flat_map(|level| {
                let (_, half, _) = wave(width, level);
                (-40..=40).filter_map(move |part| {
                    let above = half * part as f32 / 40.;
                    Some((place(width, level, above)?, MIDDLE + above))
                })
            });
            let all = points.map(|(a, b)| (a - x).hypot(b - y));
            let looks = all.fold(f32::MAX, f32::min);
            let (level, off) = nearest(width, (x, y));
            // Between two of the points it is a little nearer.
            prop_assert!(off <= looks + 0.1, "{off} is more than {looks}");
            let beside = match level {
                0 => FROM,
                MOST => OUTSIDE,
                _ => 0.,
            };
            prop_assert!(off + beside >= looks - 2.5, "{off} is less than {looks}");
        }

        /// Along the middle line more to the right is never quieter.
        #[test]
        fn more_to_the_right_is_louder(width in 150.0..220f32, a in -20.0..230f32, b in -20.0..230f32) {
            let (left, right) = (a.min(b), a.max(b));
            prop_assert!(nearest(width, (left, MIDDLE)).0 <= nearest(width, (right, MIDDLE)).0);
        }

        /// Nowhere is a place without an answer, and it is a level.
        #[test]
        fn every_place_has_an_answer(x in -5000.0..5000f32, y in -5000.0..5000f32) {
            let (level, off) = nearest(190., (x, y));
            prop_assert!(level <= 100 && off.is_finite() && off >= 0.);
        }

        /// A smaller picture means the same.
        #[test]
        fn a_smaller_picture_means_the_same(level in 0..=100u32, by in 0.6..1f32) {
            let x = place(190., level, 0.).unwrap();
            let grip = Grip {
                x: (x * by).round() as i32,
                width: (190. * by).round() as u32,
                y: (MIDDLE * by).round() as i32,
                beyond: 0,
                picture: true,
            };
            let (found, off) = under(190., grip);
            prop_assert!(found.abs_diff(level) <= 1, "{found} for {level}");
            prop_assert!(off < 2.);
        }
    }

    #[test]
    fn all_waves_are_on_the_picture() {
        for width in [170., 176., 190.] {
            for level in 0..=100 {
                let (x, half, _) = wave(width, level);
                assert!(MIDDLE - half > 80., "under the number");
                assert!(MIDDLE + half < HEIGHT && x < width);
                assert!(place(width, level, half).unwrap() > -FROM);
            }
        }
    }

    #[test]
    fn far_from_the_waves_is_far() {
        let away = nearest(190., (100., 20.)).1;
        assert!(away > 80., "{away}");
        assert!(nearest(190., (260., MIDDLE)).1 > 28.);
        assert_eq!(nearest(190., (-5., MIDDLE)), (0, 0.));
        assert_eq!(nearest(190., (189., MIDDLE)), (100, 0.));
    }

    /// The last wave bends away from the corners on its right.
    #[test]
    fn the_corners_beside_the_waves_are_empty() {
        for y in [130., 448.] {
            let (_, off) = nearest(190., (185., y));
            assert!(off > 40., "{off}");
            assert!(nearest(190., (260., y)).1 > 100.);
        }
    }

    #[test]
    fn a_wave_for_every_five_percent() {
        assert_eq!(lit(&drawn(&fan(Some(60)))), 12);
        assert_eq!(lit(&drawn(&fan(Some(64)))), 12);
        assert_eq!(lit(&drawn(&fan(Some(0)))), 0);
        // Louder than it was recorded: the number is the true one.
        let louder = drawn(&fan(Some(130)));
        assert_eq!((lit(&louder), words(&louder)), (20, "130 %".into()));
    }

    #[test]
    fn an_unknown_level_is_no_zero() {
        let unknown = drawn(&fan(None));
        assert_eq!(unknown.len(), 1);
        assert_eq!(words(&unknown), "");
        assert_eq!(words(&drawn(&fan(Some(0)))), "0 %");
        let unsure = drawn(&FanData {
            hold: Hold::Unsure,
            ..fan(Some(85))
        });
        assert_eq!(words(&unsure), "85 % ?");
    }

    #[test]
    fn what_is_typed_takes_the_place_of_the_number() {
        let typed = drawn(&FanData {
            typed: Some(4),
            was: Some(60),
            ..fan(Some(60))
        });
        assert_eq!(words(&typed), "4 %");
        // The level has not changed, so nothing marks where it was.
        let dotted = |mark: &&Mark| matches!(mark, Mark::Way(_, pen) if pen.dash.is_some());
        assert_eq!(typed.iter().filter(dotted).count(), 1);
    }
}
