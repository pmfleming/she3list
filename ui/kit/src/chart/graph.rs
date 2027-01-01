//! A chart ready to use: one kind of value over time, or over anything else that goes on
//! to the right.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba, SharedString,
    Styled as _, Window, canvas, div, px,
};

use super::drawing::{From, Letters, Mark, Paint, Pen, Spot, Wide, paint, under, wide};
use super::label::{Area, Taken};
use super::line::{Curve, curves};
use super::scale::{Scale, at_least, extent};
use crate::declare::{Component, Declared, Described, Kind, Reports};
use crate::seam::{Id, Part, Reporter, Spot as On};
use crate::theme::palette;
use crate::tokens::Palette;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Chart>];

/// The names of the heights stand in this much room at the left.
const LEFT: f32 = 52.;
/// The names of the times stand in this much room at the foot.
const FOOT: f32 = 24.;
/// Room at the right and above, for the marker.
const EDGE: f32 = 12.;
const SMALL: Letters = Letters::new(12.5, 400.);
const NUMBER: Letters = Letters::new(14., 600.);

/// The data of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartData {
    /// The field it belongs to.
    pub id: Id,
    /// What it shows, for assistive technology.
    pub name: SharedString,
    /// The same in a sentence.
    pub value: SharedString,
    /// The values, going on to the right. One that is not known makes a gap.
    pub points: Vec<(f64, Option<f64>)>,
    /// The first and the last place along the chart.
    pub across: (f64, f64),
    /// The lowest and the highest value it has room for. Without it, those of the
    /// points.
    pub up: Option<(f64, f64)>,
    /// The measure is at least this high, so that a small change looks small.
    pub least: f64,
    /// Thin lines at these heights, with a word at the left.
    pub guides: Vec<(f64, SharedString)>,
    /// Words under these places.
    pub below: Vec<(f64, SharedString)>,
    /// The colour from this value on, the highest first. The last one is also that of
    /// everything lower.
    pub colours: Vec<(f64, Rgba)>,
    /// The ground under the line is filled, else only the line is drawn.
    pub filled: bool,
    /// Numbers at these places of the line. One that would touch another is left out:
    /// the first ones matter most.
    pub told: Vec<(f64, SharedString)>,
    /// A mark on the line.
    pub marker: Option<f64>,
}

/// Colours that change at values, as bands on this measure.
pub fn bands(scale: &Scale, colours: &[(f64, Rgba)]) -> Paint {
    let bands = colours.iter().map(|(from, ink)| (scale.at(*from), *ink));
    Paint::Bands(bands.collect())
}

/// A bar that stands for a low and a high value, `width` wide. It is never shorter than
/// that, so that its colour is seen.
pub fn low_high(x: f32, width: f32, (low, high): (f32, f32), paint: Paint) -> Mark {
    let (top, bottom) = (low.min(high), low.max(high));
    let half = width / 2.;
    let area = [x - half, top - half, width, bottom - top + width];
    Mark::Box(area, half, paint)
}

/// The place of a line every few pixels, from one place to another.
pub fn trace(curve: &Curve, along: &Scale, up: &Scale, (from, to): (f32, f32)) -> Vec<Spot> {
    const EVERY: f32 = 2.;
    let spot = |x: f32| (x, up.at(curve.at(along.value(x))));
    let count = ((to - from) / EVERY).floor().max(0.) as usize;
    let mut line: Vec<_> = (0..=count).map(|n| spot(from + n as f32 * EVERY)).collect();
    if line.last().is_none_or(|(x, _)| to - x > 0.01) {
        line.push(spot(to));
    }
    line
}

/// How a chart lies in a place of this size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Along.
    pub along: Scale,
    /// Up.
    pub up: Scale,
    /// Where the values are drawn.
    pub ground: Area,
}

impl ChartData {
    /// Where things lie if the chart is this large.
    pub fn plan(&self, (width, height): (f32, f32)) -> Plan {
        let left = if self.guides.is_empty() { EDGE } else { LEFT };
        let foot = if self.below.is_empty() { EDGE } else { FOOT };
        let ground = Area {
            left,
            top: EDGE,
            right: (width - EDGE).max(left + 1.),
            bottom: (height - foot).max(EDGE + 1.),
        };
        let known = self.points.iter().filter_map(|(_, value)| *value);
        let values = self.up.or_else(|| extent(known)).unwrap_or((0., 1.));
        let values = at_least(values, self.least);
        // The highest one carries its number.
        let head = if self.told.is_empty() { 0. } else { 24. };
        Plan {
            along: Scale::new(self.across, (ground.left, ground.right)),
            up: Scale::new(values, (ground.bottom, ground.top + head)),
            ground,
        }
    }

    /// The value at a place along the chart, as it is drawn. `None` in a gap.
    pub fn at(&self, x: f64) -> Option<f64> {
        let curves = curves(self.points.iter().copied());
        let curve = (curves.iter()).find(|it| it.from() <= x && x <= it.to())?;
        Some(curve.at(x))
    }

    /// Everything that is drawn, in pixels.
    pub fn marks(&self, size: (f32, f32), colours: &Palette, wide: Wide) -> Vec<Mark> {
        let Plan { along, up, ground } = self.plan(size);
        let mut marks = Vec::new();
        for (value, name) in &self.guides {
            let y = up.at(*value);
            if y < ground.top - 0.5 || y > ground.bottom + 0.5 {
                continue;
            }
            let line = vec![(ground.left, y), (ground.right, y)];
            marks.push(Mark::Line(line, Pen::new(1., colours.control_over)));
            marks.push(Mark::Words {
                at: (ground.left - 10., y + 4.),
                from: From::End,
                text: name.clone(),
                letters: SMALL,
                ink: colours.ink_soft,
            });
        }
        let paint = bands(&up, &self.colours);
        let edge = match self.colours.first() {
            Some(_) if !self.filled => None,
            _ => Some(colours.ink_soft),
        };
        for curve in curves(self.points.iter().copied()) {
            let from = along.at(curve.from()).max(ground.left);
            let to = along.at(curve.to()).min(ground.right);
            if to <= from {
                continue;
            }
            let line = trace(&curve, &along, &up, (from, to));
            if self.filled {
                marks.push(Mark::Fill(under(&line, ground.bottom), paint.clone()));
            }
            match edge {
                Some(ink) => marks.push(Mark::Line(line, Pen::new(2., ink))),
                None => marks.extend(coloured(line, &paint)),
            }
        }
        marks.extend(self.gaps(&along, &ground).into_iter().map(|(from, to)| {
            let line = vec![(from, ground.bottom - 1.), (to, ground.bottom - 1.)];
            Mark::Line(line, Pen::dots(2., 7., colours.ink_faint))
        }));
        for (at, name) in &self.below {
            let half = wide(name, SMALL) / 2.;
            let x = along.at(*at);
            if x < ground.left - 0.5 || x > ground.right + 0.5 {
                continue;
            }
            marks.push(Mark::Words {
                at: (x.min(size.0 - half), size.1 - 6.),
                from: From::Middle,
                text: name.clone(),
                letters: SMALL,
                ink: colours.ink_soft,
            });
        }
        if let Some((x, y)) = self.marker.and_then(|x| Some((x, self.at(x)?))) {
            let spot = (along.at(x), up.at(y));
            marks.push(Mark::Disc(spot, 7., colours.card));
            marks.push(Mark::Circle(spot, 6., Pen::new(3., colours.ink)));
        }
        marks.extend(
            self.numbers(size, wide)
                .into_iter()
                .map(|(area, text)| Mark::Words {
                    at: (area.left, area.bottom - 4.),
                    from: From::Start,
                    text,
                    letters: NUMBER,
                    ink: colours.ink,
                }),
        );
        marks
    }

    /// The numbers that have room, each with its box: above the line, else under it.
    pub fn numbers(&self, size: (f32, f32), wide: Wide) -> Vec<(Area, SharedString)> {
        const HIGH: f32 = 18.;
        /// From the line to the box.
        const OFF: f32 = 8.;
        let Plan { along, up, ground } = self.plan(size);
        let mut taken = Taken::new(ground, 2.);
        if let Some((x, y)) = self.marker.and_then(|x| Some((x, self.at(x)?))) {
            let (x, y) = (along.at(x), up.at(y));
            taken.block(Area {
                left: x - 8.,
                top: y - 8.,
                right: x + 8.,
                bottom: y + 8.,
            });
        }
        let mut numbers = Vec::new();
        for (at, text) in &self.told {
            let Some(value) = self.at(*at) else {
                continue;
            };
            let (x, y) = (along.at(*at), up.at(value));
            let width = wide(text, NUMBER);
            let left = (x - width / 2.).min(ground.right - width).max(ground.left);
            let area = |top: f32| Area {
                left,
                top,
                right: left + width,
                bottom: top + HIGH,
            };
            let places = [area(y - OFF - HIGH), area(y + OFF)];
            if let Some(area) = taken.first(places) {
                numbers.push((area, text.clone()));
            }
        }
        numbers
    }

    /// Where nothing is known, along the foot.
    fn gaps(&self, along: &Scale, ground: &Area) -> Vec<(f32, f32)> {
        let mut gaps = Vec::new();
        let mut x = ground.left;
        for curve in curves(self.points.iter().copied()) {
            gaps.push((x, along.at(curve.from())));
            x = along.at(curve.to());
        }
        gaps.push((x, ground.right));
        let inner = gaps.into_iter().map(|(from, to)| (from + 5., to - 5.));
        inner.filter(|(from, to)| to > from).collect()
    }
}

/// A line that changes its colour with its height.
fn coloured(line: Vec<Spot>, paint: &Paint) -> Vec<Mark> {
    let Paint::Bands(bands) = paint else {
        return Vec::new();
    };
    let mut top = f32::MIN;
    let mut marks = Vec::new();
    for (at, (bottom, ink)) in bands.iter().enumerate() {
        let last = at + 1 == bands.len();
        let bottom = if last { f32::MAX } else { *bottom };
        let piece = Mark::Line(line.clone(), Pen::new(2.5, *ink));
        marks.push(Mark::Within(top, bottom, vec![piece]));
        top = bottom;
    }
    marks
}

/// One kind of value over time, or over anything else that goes on to the right. Draws a
/// [`ChartData`] over the whole width and height of its place.
#[derive(IntoElement)]
pub struct Chart {
    data: ChartData,
    reporter: Reporter,
}

impl Chart {
    /// A chart. The hand and the pointer on it are reported as those on a picture; which
    /// value is under them, [`ChartData::plan`] tells.
    pub fn new(data: ChartData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Chart {
    type Data = ChartData;
    const PURPOSE: &'static str =
        "One kind of value over time, or over anything else that goes on to the right.";
    const SCENES: &'static [&'static str] = &["charts"];

    fn describe(data: &ChartData) -> Described {
        Described::new(Kind::Picture {
            name: data.name.clone(),
            value: Some(data.value.clone()),
        })
        .reports(Reports::Press(Part::Field(data.id, On::Whole)))
        .with_picture(data.id)
    }
}

impl RenderOnce for Chart {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let id = data.id;
        let picture = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let marks = data.marks(size, colours, &|text, letters| wide(text, letters, window));
                paint(&marks, bounds.origin, window, cx);
            },
        );
        let chart = div()
            .id(("chart", id))
            .debug_selector(|| format!("chart-{id}"))
            .relative()
            .size_full()
            .min_h(px(1.))
            .child(picture.absolute().size_full())
            .child(said.track(&reporter));
        said.put_on(chart, Some(&reporter))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::tokens::DARK;

    /// Every letter as wide as half its size.
    fn half(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size / 2.
    }

    fn chart(values: Vec<Option<f64>>) -> ChartData {
        let last = values.len().max(2) as f64 - 1.;
        let points = values.into_iter().enumerate();
        let points: Vec<_> = points.map(|(x, y)| (x as f64, y)).collect();
        ChartData {
            id: 1,
            name: "Something".into(),
            value: "What it says".into(),
            told: (points.iter())
                .filter_map(|(x, y)| Some((*x, format!("{:.0}", (*y)?).into())))
                .collect(),
            points,
            across: (0., last),
            up: None,
            least: 5.,
            guides: vec![(0., "0".into())],
            below: vec![(0., "first".into()), (last, "last".into())],
            colours: vec![(10., DARK.warn), (0., DARK.accent)],
            filled: true,
            marker: Some(last / 2.),
        }
    }

    proptest! {
        /// `chart.names.apart`
        #[test]
        fn no_two_numbers_touch(
            values in proptest::collection::vec(proptest::option::weighted(0.9, -40.0..40f64), 2..60),
            width in 120.0..900f32, height in 80.0..400f32,
        ) {
            let data = chart(values);
            let numbers = data.numbers((width, height), &half);
            for (at, (area, _)) in numbers.iter().enumerate() {
                prop_assert!(area.is_in(&data.plan((width, height)).ground));
                let others = &numbers[at + 1..];
                prop_assert!(!others.iter().any(|(other, _)| other.touches(area, 1.9)));
            }
        }

        /// `chart.line.true`, as it is drawn: every piece of the line lies on its ground
        /// and where the values say.
        #[test]
        fn the_line_stays_on_its_ground(
            values in proptest::collection::vec(proptest::option::weighted(0.8, -40.0..40f64), 2..60),
            width in 120.0..900f32, height in 80.0..400f32,
        ) {
            let data = chart(values);
            let plan = data.plan((width, height));
            let ground = plan.ground;
            for mark in data.marks((width, height), &DARK, &half) {
                let Mark::Line(line, Pen { dash: None, .. }) = mark else { continue };
                if line.len() < 2 || line[0].1 == line[1].1 { continue; }
                for (x, y) in line {
                    prop_assert!(x >= ground.left - 0.1 && x <= ground.right + 0.1);
                    prop_assert!(y >= ground.top - 0.1 && y <= ground.bottom + 0.1);
                    if let Some(value) = data.at(plan.along.value(x)) {
                        prop_assert!((plan.up.at(value) - y).abs() < 0.2);
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_known_is_a_dotted_foot() {
        let data = chart(vec![None, None, None]);
        let marks = data.marks((300., 100.), &DARK, &half);
        let dotted = |mark: &&Mark| matches!(mark, Mark::Line(_, Pen { dash: Some(_), .. }));
        assert_eq!(marks.iter().filter(dotted).count(), 1);
        assert!(
            !marks
                .iter()
                .any(|it| matches!(it, Mark::Fill(..) | Mark::Disc(..)))
        );
        assert!(data.numbers((300., 100.), &half).is_empty());
    }

    #[test]
    fn a_bar_is_never_too_short_to_be_seen() {
        let bar = low_high(50., 10., (30., 30.), Paint::Flat(DARK.accent));
        let Mark::Box([x, y, w, h], ..) = bar else {
            panic!("a box");
        };
        assert_eq!((x, y, w, h), (45., 25., 10., 10.));
    }
}
