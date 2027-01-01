//! A battery that stands upright, with levels on it that can be moved: a slider with
//! several handles, each on its own height.
//!
//! [`VesselData`] has all of its geometry, as plain functions: from a charge to a height and
//! back, where each handle is and where the hand can take it. Nothing in it needs a window.
//! [`Vessel`] draws it, and [`Grips`] lays the places for the hand over the picture.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba, SharedString,
    Styled as _, Window, div, point, px, size,
};

use crate::chart::{Area, Drawing, From, Letters, Mark, Paint, Pen, Spot, Step, Wide, measured};
use crate::declare::{Component, Described, Kind, Reports, State};
use crate::icons::Sign;
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot as On};
use crate::theme::{mix, palette};
use crate::tokens::Palette;
use crate::tokens::battery::{HOLLOW, ON_CHARGE};

/// The top of what is inside.
const TOP: f32 = 40.;
/// One per cent is so high where there is room.
pub const UNIT: f32 = 5.4;
/// Over the inside and under it: the cap, the case and a little air.
const AROUND: f32 = 78.;
/// Its left side, and how wide it is inside.
const LEFT: f32 = 20.;
const WIDTH: f32 = 132.;
/// How round it is inside.
const ROUND: f32 = 20.;
/// Knobs stand in columns, so far from each other.
const COLUMN: f32 = 17.;
/// The threads of the handles end here, at their rows.
const ROWS: f32 = 208.;
/// How far over and under a line the hand can still take it.
const REACH: f32 = 11.;

/// How high one per cent is in a battery that has `high` in all.
pub fn unit_in(high: f32) -> f32 {
    ((high - AROUND) / 100.).clamp(1., UNIT)
}

/// A charge as a height, if one per cent is `unit` high.
pub fn height(charge: u32, unit: f32) -> f32 {
    TOP + (100. - charge as f32) * unit
}

/// The whole charge at a height, from 0 to 100. The hand may have taken the handle a
/// little beside it, `off` below its line.
pub fn charge_at(y: f32, off: f32, unit: f32) -> u32 {
    let charge = 100. - (y - off - TOP) / unit;
    charge.round().clamp(0., 100.) as u32
}

/// Is a place so far to the side that the hand lets the handle go?
pub fn is_beside(x: f32) -> bool {
    !(-60. ..=270.).contains(&x)
}

/// Where the knob of each level is, from the left: two that are nearly at one height
/// stand side by side.
pub fn knobs(levels: &[u32], unit: f32) -> Vec<f32> {
    let mut placed: Vec<(usize, f32)> = Vec::new();
    for charge in levels {
        let y = height(*charge, unit);
        let near = |column: usize, placed: &[(usize, f32)]| {
            let mut others = placed.iter();
            others.any(|(at, other)| *at == column && (other - y).abs() < COLUMN)
        };
        let column = (0..).find(|it| !near(*it, &placed)).unwrap_or(0);
        placed.push((column, y));
    }
    let x = |(column, _): (usize, f32)| LEFT + WIDTH + 4. + column as f32 * COLUMN;
    placed.into_iter().map(x).collect()
}

/// Where the hand can take each level: on its line, and on its knob. No two of these
/// places touch, and there is always the knob, also when two levels are at one height.
pub fn grips(levels: &[u32], unit: f32) -> Vec<Vec<Area>> {
    let across = (LEFT - 6., LEFT + WIDTH - 6.);
    let half = COLUMN / 2.;
    let of = |(at, x): (usize, f32)| {
        let y = height(levels[at], unit);
        let (mut top, mut bottom) = (y - REACH, y + REACH);
        for (other, charge) in levels.iter().enumerate() {
            let middle = (y + height(*charge, unit)) / 2.;
            if other != at && middle <= y {
                top = top.max(middle);
            }
            if other != at && middle >= y {
                bottom = bottom.min(middle);
            }
        }
        let mut areas = vec![Area {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        }];
        if bottom - top >= 2. {
            areas.push(Area {
                left: across.0,
                top,
                right: across.1,
                bottom,
            });
        }
        areas
    };
    knobs(levels, unit)
        .into_iter()
        .enumerate()
        .map(of)
        .collect()
}

/// A level on the battery.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    /// Its charge, in per cent.
    pub charge: u32,
    /// The height of the row that tells of it.
    pub row: f32,
    /// Its colour.
    pub ink: Rgba,
    /// It counts now.
    pub on: bool,
    /// It was asked for, and the battery keeps to another one.
    pub asked: bool,
    /// It is in the hand.
    pub held: bool,
}

/// A part of the battery where something else holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// From this charge up to that one, in per cent.
    pub from: u32,
    /// See `from`.
    pub to: u32,
    /// Its colour.
    pub ink: Rgba,
    /// How much of it lies over the charge that is there.
    pub share: f32,
    /// How much darker the charge is there first.
    pub dark: f32,
}

/// A sign in the middle between two charges, if it has room there.
#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    /// The sign.
    pub sign: Sign,
    /// Between this charge and that one, in per cent.
    pub from: u32,
    /// See `from`.
    pub to: u32,
    /// How far to the side it stands.
    pub aside: f32,
}

/// The data of a battery with its levels.
#[derive(Debug, Clone, PartialEq)]
pub struct VesselData {
    /// What it shows, for assistive technology.
    pub name: SharedString,
    /// How it stands, in words, for the same.
    pub value: SharedString,
    /// How high one per cent is, see [`unit_in`].
    pub unit: f32,
    /// The charge, in per cent.
    pub charge: u32,
    /// Between these two it is kept: the upper one first. They are drawn even if they do
    /// not count.
    pub limits: Vec<Level>,
    /// Something happens when it falls to these, the highest first.
    pub alarms: Vec<Level>,
    /// What holds where, one over the other.
    pub zones: Vec<Zone>,
    /// The signs of what holds.
    pub stamps: Vec<Stamp>,
    /// It is not charged above this.
    pub shut: Option<u32>,
    /// What it keeps to while other limits are asked for.
    pub holds: Vec<u32>,
}

impl Default for VesselData {
    fn default() -> Self {
        Self {
            name: SharedString::default(),
            value: SharedString::default(),
            unit: UNIT,
            charge: 0,
            limits: Vec::new(),
            alarms: Vec::new(),
            zones: Vec::new(),
            stamps: Vec::new(),
            shut: None,
            holds: Vec::new(),
        }
    }
}

const NUMBER: Letters = Letters::new(34., 650.);
const SMALL: Letters = Letters::new(18., 650.);

fn faded(ink: Rgba, a: f32) -> Rgba {
    Rgba { a, ..ink }
}

/// Slanted lines over the upper part of a box with round corners, down to `shut`: nothing
/// goes in there.
pub fn hatched([x, y, w, h]: [f32; 4], round: f32, shut: f32, ink: Rgba) -> Mark {
    const EVERY: f32 = 8. * std::f32::consts::SQRT_2;
    /// Half of a line.
    const HALF: f32 = 0.75;
    let (left, top, right) = (x + HALF, y + HALF, x + w - HALF);
    let bottom = shut.min(y + h) - HALF;
    // The middles of the corners are here, or further in.
    let round = (round - HALF).max(0.);
    let is_in = |(at, down): Spot| {
        let beyond = |low: f32, high: f32, at: f32| (low + round - at).max(at - high + round);
        let dx = beyond(left, right, at).max(0.);
        let dy = beyond(top, y + h - HALF, down).max(0.);
        dx.hypot(dy) <= round + 0.01
    };
    let first = ((left + top) / EVERY).ceil() as i32;
    let last = ((right + bottom) / EVERY).floor() as i32;
    let line = |n: i32| {
        let sum = n as f32 * EVERY + 1.;
        let (from, to) = ((sum - bottom).max(left), (sum - top).min(right));
        let count = ((to - from) * 2.).max(0.) as usize;
        let mut spots = (0..=count)
            .map(|n| from + n as f32 / 2.)
            .map(|x| (x, sum - x))
            .filter(|spot| is_in(*spot));
        let begins = spots.next()?;
        Some((begins, spots.next_back()?))
    };
    Mark::Strokes(
        (first..=last).filter_map(line).collect(),
        Pen::new(2. * HALF, ink),
    )
}

impl VesselData {
    /// All levels, the limits first.
    fn levels(&self) -> impl Iterator<Item = &Level> {
        self.limits.iter().chain(&self.alarms)
    }

    /// The height of the letters of the number: beside the edge of the charge, clear of
    /// every line and of the signs.
    pub fn number(&self) -> f32 {
        const HIGHEST: f32 = 66.;
        let unit = self.unit;
        let height = |charge| height(charge, unit);
        let lowest = height(0) - 20.;
        let top = height(self.charge);
        let wish = top + 38.;
        // It belongs into the middle, which has neither limits nor alarms.
        let from = self
            .limits
            .last()
            .map_or(HIGHEST, |it| height(it.charge) + 44.);
        let first = self.alarms.first();
        let to = first.map_or(lowest, |it| height(it.charge) - 20.);
        let mut y = if from <= to {
            wish.clamp(from, to)
        } else {
            wish.min(to)
        };
        for held in self.holds.iter().map(|it| height(*it)) {
            if (held - y).abs() < 28. {
                y = held + 34.;
            }
        }
        if to < HIGHEST || from > to {
            // The levels take the whole battery: the nearest free place.
            let limits = self.limits.iter().filter(|it| it.on);
            let lines = limits.chain(&self.alarms).map(|it| it.charge);
            let lines = lines.chain(self.holds.iter().copied()).map(height);
            let stamps = self.stamps.iter();
            let stamps = stamps.map(|it| (height(it.from) + height(it.to)) / 2.);
            let all: Vec<_> = lines.chain(stamps).collect();
            let free = |y: &f32| {
                (HIGHEST..=lowest).contains(y) && all.iter().all(|it| (it - y).abs() >= 30.)
            };
            y = wish.clamp(HIGHEST, lowest);
            let ways = (0..500).flat_map(|by| [y + by as f32, y - by as f32]);
            y = ways.into_iter().find(free).unwrap_or(y);
        }
        // The edge of the charge never runs through it.
        if top > y - 24. && top < y + 12. && top >= 82. {
            y = top - 16.;
        }
        y
    }

    /// Everything that is drawn, in pixels.
    pub fn marks(&self, colours: &Palette, wide: Wide) -> Vec<Mark> {
        let unit = self.unit;
        let height = |charge| height(charge, unit);
        let (right, high) = (LEFT + WIDTH, 100. * unit);
        let inside = [LEFT, TOP, WIDTH, high];
        let mut marks = vec![
            Mark::Box(
                [LEFT + 40., 22., WIDTH - 80., 22.],
                7.,
                Paint::Flat(colours.outline),
            ),
            Mark::Box(
                [LEFT - 4., TOP - 4., WIDTH + 8., high + 8.],
                24.,
                Paint::Flat(colours.control_over),
            ),
            Mark::Box(inside, ROUND, Paint::Flat(HOLLOW)),
        ];
        let part = |from: u32, to: u32, ink: Rgba| {
            let whole = Mark::Box(inside, ROUND, Paint::Flat(ink));
            (to > from).then(|| Mark::Within(height(to), height(from), vec![whole]))
        };
        let charge = self.charge;
        let full = crate::tokens::Hue::Sage.rgba();
        marks.extend(part(0, charge, faded(full, 0.82)));
        for zone in &self.zones {
            let Zone {
                from,
                to,
                ink,
                share,
                dark,
            } = *zone;
            let edge = to.min(charge);
            marks.extend(part(from, edge, faded(HOLLOW, dark)));
            marks.extend(part(from, edge, faded(ink, share)));
            marks.extend(part(from.max(charge), to, faded(ink, 0.15)));
        }
        if let Some(shut) = self.shut {
            marks.push(hatched(inside, ROUND, height(shut), colours.outline));
        }
        for stamp in &self.stamps {
            let side = (height(stamp.from) - height(stamp.to) - 8.).min(30.);
            if side >= 13. {
                let middle = (height(stamp.from) + height(stamp.to)) / 2.;
                let x = LEFT + WIDTH / 2. + stamp.aside;
                let corner = (x - side / 2., middle - side / 2.);
                marks.push(Mark::Sign(stamp.sign, corner, side, colours.ink));
            }
        }
        self.now(right, colours, wide, &mut marks);
        self.lines(colours, &mut marks);
        for held in self.holds.iter().map(|it| height(*it)) {
            // It points the other way than the charge, which may stand beside it.
            marks.push(arrow((LEFT - 14., held), (-9., 6.), colours.warn));
            let line = vec![(LEFT, held), (right, held)];
            marks.push(Mark::Line(line, Pen::new(3., colours.warn)));
        }
        marks
    }

    /// The edge of the charge, and the number.
    fn now(&self, right: f32, colours: &Palette, wide: Wide, marks: &mut Vec<Mark>) {
        let ink = colours.accent_over;
        let (top, y) = (height(self.charge, self.unit), self.number());
        marks.push(arrow((LEFT - 4., top), (10., 7.), ink));
        if (y - top).abs() > 62. {
            let corner = (LEFT + 13., y - 4.);
            let line = vec![(LEFT + 30., y - 4.), corner, (LEFT + 13., top)];
            marks.push(Mark::Line(line, Pen::dashes(2., (2., 5.), ink)));
        }
        marks.push(Mark::Line(
            vec![(LEFT, top), (right, top)],
            Pen::new(2.5, ink),
        ));
        let ink = if y - 24. > top {
            ON_CHARGE
        } else {
            colours.ink
        };
        let middle = LEFT + WIDTH / 2.;
        let text = self.charge.to_string().into();
        marks.extend(number((middle, y + 6.), text, (NUMBER, SMALL), ink, wide));
    }

    /// The levels with their knobs and the threads to their rows.
    fn lines(&self, colours: &Palette, marks: &mut Vec<Mark>) {
        let at: Vec<_> = self.levels().map(|it| it.charge).collect();
        for (level, x) in self.levels().zip(knobs(&at, self.unit)) {
            let y = height(level.charge, self.unit);
            let counts = level.on && !level.asked;
            let line = vec![(LEFT - 4., y), (x, y)];
            let (width, ink) = match level.on {
                true => (3., colours.ink),
                false => (2., colours.ink_faint),
            };
            marks.push(Mark::Line(
                line,
                match counts {
                    true => Pen::new(width, ink),
                    false => Pen::dashes(width, (5., 5.), ink),
                },
            ));
            let thread = match (level.held, level.on) {
                (true, _) => colours.accent_over,
                (_, true) => level.ink,
                _ => colours.outline,
            };
            marks.push(Mark::Line(
                thread_of((x, y), level.row),
                Pen::new(2., thread),
            ));
            let fill = match (level.held, counts) {
                (true, _) => colours.accent_over,
                (_, true) => level.ink,
                _ => colours.control,
            };
            marks.push(Mark::Disc((x, y), 9.25, colours.card));
            marks.push(Mark::Disc((x, y), 6.75, fill));
            if !counts {
                let edge = if level.asked {
                    level.ink
                } else {
                    colours.ink_faint
                };
                marks.push(Mark::Circle((x, y), 6., Pen::new(2., edge)));
            }
        }
    }
}

/// A number with its "%", in the middle of a place.
pub fn number(
    (x, y): Spot,
    text: SharedString,
    (large, small): (Letters, Letters),
    ink: Rgba,
    wide: Wide,
) -> [Mark; 2] {
    let (number, unit) = (wide(&text, large) + 2., wide("%", small));
    let left = x - (number + unit) / 2.;
    let word = |x, text, letters| Mark::Words {
        at: (x, y),
        from: From::Start,
        text,
        letters,
        ink,
    };
    [
        word(left, text, large),
        word(left + number, "%".into(), small),
    ]
}

/// A small arrow with its tip there. It points right, or left if `long` is negative.
fn arrow((x, y): Spot, (long, half): (f32, f32), ink: Rgba) -> Mark {
    let steps = vec![
        Step::To((x, y)),
        Step::Line((x - long, y - half)),
        Step::Line((x - long, y + half)),
        Step::Close,
    ];
    Mark::Fill(steps, Paint::Flat(ink))
}

/// The line from a knob to its row.
fn thread_of((x, y): Spot, row: f32) -> Vec<Spot> {
    const PIECES: usize = 24;
    let turn = if x > 170. { 198. } else { 182. };
    let by = [(x, y), (x + 26., y), (turn, row), (ROWS, row)];
    let spot = |n: usize| {
        let t = n as f32 / PIECES as f32;
        let s = 1. - t;
        let share = [s * s * s, 3. * s * s * t, 3. * s * t * t, t * t * t];
        let sum = |of: fn(&Spot) -> f32| -> f32 {
            by.iter().zip(share).map(|(it, share)| of(it) * share).sum()
        };
        (sum(|it| it.0), sum(|it| it.1))
    };
    (0..=PIECES).map(spot).collect()
}

/// A colour that is on a ground of the card's, `share` strong, as if seen through.
pub fn on_card(ink: Rgba, share: f32, colours: &Palette) -> Rgba {
    mix(ink, share, colours.card)
}

/// A battery with its levels, as a picture: it shows where each level is and what holds
/// between them. Draws a [`VesselData`]. It reports nothing. Where the hand takes a level,
/// [`Grips`] lie over it, for each field has levels of its own.
#[derive(IntoElement)]
pub struct Vessel(VesselData);

impl Vessel {
    /// It fills what it stands in, from its corner.
    pub fn new(data: VesselData) -> Self {
        Self(data)
    }
}

impl Component for Vessel {
    type Data = VesselData;
    const PURPOSE: &'static str =
        "A battery that stands upright, with its charge and the levels where something happens.";
    const SCENES: &'static [&'static str] = &["levels"];

    fn describe(data: &VesselData) -> Described {
        Described::new(Kind::Picture {
            name: data.name.clone(),
            value: Some(data.value.clone()),
        })
    }
}

impl RenderOnce for Vessel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self.0);
        let marks = self.0.marks(palette(cx), &measured(cx));
        let place = div().id(self.0.name).absolute().inset_0();
        said.put_on(place.child(Drawing::new(marks)), None)
    }
}

/// The data of a field that is a part of a larger picture, which has other fields on it too.
#[derive(Debug, Clone, PartialEq)]
pub struct GripsData {
    /// Reported as [`Part::Field`], and as what is dragged.
    pub id: Id,
    /// What it sets, for assistive technology.
    pub name: SharedString,
    /// The value in words, for the same. The picture shows it.
    pub value: SharedString,
    /// Why it does not apply now.
    pub asleep: Option<Reason>,
    /// The hand or the keys have it.
    pub editing: bool,
    /// Where its value stands on the picture: assistive technology finds it there.
    pub seat: Area,
    /// Where the hand can take it, on the picture.
    pub places: Vec<Area>,
    /// How large the picture is.
    pub whole: (f32, f32),
}

/// Lets the hand take a field at several places of a larger picture, and nowhere else on it.
/// Draws a [`GripsData`], of which nothing is seen. The hand is counted from the corner of
/// the picture, not from the place it took hold of.
#[derive(IntoElement)]
pub struct Grips {
    data: GripsData,
    reporter: Reporter,
}

impl Grips {
    /// It is laid over the whole picture.
    pub fn new(data: GripsData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Grips {
    type Data = GripsData;
    const PURPOSE: &'static str =
        "The places on a larger picture where the hand takes one of its values.";
    const SCENES: &'static [&'static str] = &["levels"];

    fn describe(data: &GripsData) -> Described {
        let (wide, high) = data.whole;
        let places = data.places.iter().map(|place| {
            Described::new(Kind::Track).reports(Reports::Piece {
                id: data.id,
                at: point(px(place.left), px(place.top)),
                whole: size(px(wide), px(high)),
            })
        });
        Described::new(Kind::Slider {
            name: data.name.clone(),
            value: data.value.clone(),
        })
        .asleep(data.asleep.clone())
        .is(State::Editing, data.editing)
        .reports(Reports::Press(Part::Field(data.id, On::Whole)))
        .with(places)
    }
}

impl RenderOnce for Grips {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let id = data.id;
        let over = |area: &Area| {
            let place = div().absolute().left(px(area.left)).top(px(area.top));
            place
                .w(px(area.right - area.left))
                .h(px(area.bottom - area.top))
        };
        let places = said.parts.iter().zip(&data.places).enumerate();
        let places = places.map(|(at, (said, area))| {
            let place = over(area)
                .id(("grip", id * 16 + at as u32))
                .debug_selector(|| format!("grip-{id}-{at}"));
            said.put_on(place, Some(&reporter))
        });
        let seat = over(&data.seat).id(("grips", id));
        div()
            .absolute()
            .inset_0()
            .child(said.put_on(seat, Some(&reporter)))
            .children(places)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::tokens::{DARK, Hue};

    fn half(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size / 2.
    }

    /// `slider.value.back`
    #[test]
    fn a_charge_has_a_height_that_leads_back_to_it() {
        for (percent, high) in (0..=100).flat_map(|it| [(it, 618.), (it, 459.)]) {
            let unit = unit_in(high);
            let y = height(percent, unit);
            assert_eq!(charge_at(y, 0., unit), percent);
            // The hand is a little beside the line it has taken, and on whole pixels.
            for off in [-11., -3.4, 0.5, 11.] {
                assert_eq!(charge_at((y + off).round(), off, unit), percent);
            }
        }
    }

    proptest! {
        /// `slider.value.limits`
        #[test]
        fn no_place_of_the_hand_gives_a_charge_that_cannot_be(
            y in -1e6..1e6f32, off in -11.0..11f32, on in 0.0..600f32, high in 0.0..900f32,
        ) {
            let unit = unit_in(high);
            let percent = charge_at(y, off, unit);
            prop_assert!(percent <= 100);
            // Further down is never more.
            prop_assert!(charge_at(y + on, off, unit) <= percent);
        }

        /// `slider.grips.apart`
        #[test]
        fn every_handle_can_be_taken_and_no_two_at_one_place(
            levels in proptest::collection::vec(0u32..=100, 1..6), high in 459.0..618f32,
        ) {
            let unit = unit_in(high);
            let grips = grips(&levels, unit);
            for (at, areas) in grips.iter().enumerate() {
                // Its knob is there, whole.
                let knob = (knobs(&levels, unit)[at], height(levels[at], unit));
                prop_assert!(areas[0].holds(knob));
                prop_assert!(areas[0].right - areas[0].left >= 16.);
                for other in grips[at + 1..].iter().flatten() {
                    prop_assert!(!areas.iter().any(|area| area.touches(other, -0.01)));
                }
            }
        }

        #[test]
        fn the_number_stays_inside_and_off_the_edge_of_the_charge(
            charge in 0u32..=100,
            mut limits in proptest::array::uniform2(0u32..=100),
            mut alarms in proptest::array::uniform3(0u32..=100),
            high in 459.0..618f32,
        ) {
            let unit = unit_in(high);
            limits.sort_unstable();
            alarms.sort_unstable();
            let level = |at: &u32| Level {
                charge: *at, row: 100., ink: Hue::Sand.rgba(),
                on: true, asked: false, held: false,
            };
            let vessel = VesselData {
                unit,
                charge,
                limits: limits.iter().rev().map(level).collect(),
                alarms: alarms.iter().rev().map(level).collect(),
                ..VesselData::default()
            };
            let y = vessel.number();
            prop_assert!((40.0..=high - 38.).contains(&y), "{}", y);
            let top = height(charge, unit);
            prop_assert!(top < 82. || top <= y - 24. || top >= y + 12.);
            prop_assert!(!vessel.marks(&DARK, &half).is_empty());
        }
    }

    #[test]
    fn two_levels_at_one_height_have_their_knobs_side_by_side() {
        assert_eq!(
            knobs(&[80, 75, 20, 20, 19], UNIT),
            [156., 156., 156., 173., 190.]
        );
        let grips = grips(&[20, 20], UNIT);
        // Neither has a place on the line, for nobody could say whose it is.
        assert!(grips.iter().all(|it| it.len() == 1));
    }

    #[test]
    fn what_is_shut_has_lines_that_stay_inside() {
        let Mark::Strokes(lines, _) = hatched([20., 40., 132., 540.], 20., 94., DARK.outline)
        else {
            panic!("lines");
        };
        assert!(lines.len() > 10);
        for (x, y) in lines.into_iter().flat_map(|(from, to)| [from, to]) {
            assert!((20.0..=152.).contains(&x) && (40.0..=94.).contains(&y));
            // Not in the upper left corner.
            assert!(x > 40. || y > 60. || (40. - x).hypot(60. - y) < 20.);
        }
    }
}
