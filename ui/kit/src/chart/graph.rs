//! A chart ready to use: one kind of value over time, or over anything else that goes on
//! to the right.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba, SharedString,
    Styled as _, Window, canvas, div, px,
};

use super::ahead::{Ahead, Place, Way};
use super::bars::{Bars, Upright};
use super::drawing::{From, Letters, Mark, Paint, Pen, Spot, Wide, paint, under, wide};
use super::label::{Area, Margins, Taken};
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
/// Room at the right and above, for the mark.
const EDGE: f32 = 12.;
const SMALL: Letters = Letters::new(12.5, 400.);
const NUMBER: Letters = Letters::new(14., 600.);
const STRONG: Letters = Letters::new(12., 650.);
/// From the ground to the line the words under it stand on, in a chart that is told its
/// margins.
const UNDER: f32 = 24.;
/// In such a chart a word of more letters than these keeps so far from the left end.
const LONG: (usize, f32) = (5, 30.);

/// How the values are joined.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Joined {
    /// By a smooth line that makes nothing up.
    #[default]
    Smooth,
    /// Straight from value to value, in this colour, clear of what lies under it. Two
    /// values at one place are a stroke that stands upright.
    Straight(Rgba),
}

/// Where the values end and what comes begins.
#[derive(Debug, Clone, PartialEq)]
pub struct Present {
    /// The word under it.
    pub name: SharedString,
    /// Where the last value stands. It may be older than now, which is the end of
    /// [`ChartData::across`].
    pub last: (f64, f64),
    /// What comes, if anybody knows.
    pub ahead: Option<Ahead>,
}

/// A place somebody looks at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Looked {
    /// Where it is.
    pub at: (f64, f64),
    /// The other end of an upright stroke.
    pub from: Option<f64>,
}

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
    /// Places along the foot, each with its word, which may be empty. In a chart that is told
    /// its margins each has a short line too.
    pub ticks: Vec<(f64, SharedString)>,
    /// The colour from this value on, the highest first. The last one is also that of
    /// everything lower.
    pub colours: Vec<(f64, Rgba)>,
    /// The ground under the line is filled, else only the line is drawn.
    pub filled: bool,
    /// The values at these places of the line, in words. One that would touch another is
    /// left out: the first ones matter most.
    pub values: Vec<(f64, SharedString)>,
    /// A place on the line that is marked.
    pub mark: Option<f64>,
    /// How the values are joined.
    pub joined: Joined,
    /// How much room is around it.
    pub margins: Option<Margins>,
    /// A second measure, from the middle up and down.
    pub bars: Option<Bars>,
    /// Where the values end, for a chart that shows what comes.
    pub present: Option<Present>,
    /// What somebody looks at.
    pub looked: Option<Looked>,
}

impl Default for ChartData {
    fn default() -> Self {
        Self {
            id: 0,
            name: SharedString::default(),
            value: SharedString::default(),
            points: Vec::new(),
            across: (0., 1.),
            up: None,
            least: 0.,
            guides: Vec::new(),
            ticks: Vec::new(),
            colours: Vec::new(),
            filled: false,
            values: Vec::new(),
            mark: None,
            joined: Joined::Smooth,
            margins: None,
            bars: None,
            present: None,
            looked: None,
        }
    }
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
    /// How what comes goes on, at the right of the ground.
    pub way: Option<Way>,
    /// The lines at the heights end here.
    pub end: f32,
}

impl ChartData {
    /// Where things lie if the chart is this large.
    pub fn plan(&self, (width, height): (f32, f32)) -> Plan {
        let usual = Margins {
            left: if self.guides.is_empty() { EDGE } else { LEFT },
            top: EDGE,
            right: EDGE,
            foot: if self.ticks.is_empty() { EDGE } else { FOOT },
            ahead: 0.,
        };
        let room = self.margins.unwrap_or(usual);
        let ground = Area {
            left: room.left,
            top: room.top,
            right: (width - room.right - room.ahead).max(room.left + 1.),
            bottom: (height - room.foot).max(room.top + 1.),
        };
        let known = self.points.iter().filter_map(|(_, value)| *value);
        let values = self.up.or_else(|| extent(known)).unwrap_or((0., 1.));
        let values = at_least(values, self.least);
        // The highest one carries its number.
        let head = if self.values.is_empty() { 0. } else { 24. };
        let along = Scale::new(self.across, (ground.left, ground.right));
        let ahead = self.present.as_ref().and_then(|it| it.ahead.as_ref());
        // Its end has a dot, which stays clear of the margin.
        let way = ahead.filter(|ahead| ahead.end.0 > self.across.1);
        let way = way.map(|ahead| {
            let each = f64::from(ground.right - ground.left) / (self.across.1 - self.across.0);
            let long = ahead.end.0 - self.across.1;
            Way::new(
                (self.across.1, ground.right),
                (room.ahead - 14.).max(1.),
                long,
                each,
            )
        });
        Plan {
            along,
            up: Scale::new(values, (ground.bottom, ground.top + head)),
            ground,
            way,
            end: ground.right + room.ahead,
        }
    }

    /// The value at a place along the chart, as it is drawn. `None` in a gap.
    pub fn at(&self, x: f64) -> Option<f64> {
        if let Joined::Straight(_) = self.joined {
            let known = |(at, value): &(f64, Option<f64>)| Some((*at, (*value)?));
            return self.points.windows(2).find_map(|two| {
                let ((from, was), (to, is)) = (known(&two[0])?, known(&two[1])?);
                let inside = from <= x && x <= to;
                let share = if to > from {
                    (x - from) / (to - from)
                } else {
                    1.
                };
                inside.then_some(was + (is - was) * share)
            });
        }
        let curves = curves(self.points.iter().copied());
        let curve = (curves.iter()).find(|it| it.from() <= x && x <= it.to())?;
        Some(curve.at(x))
    }

    /// Everything that is drawn, in pixels.
    pub fn marks(&self, size: (f32, f32), colours: &Palette, wide: Wide) -> Vec<Mark> {
        let plan = self.plan(size);
        let Plan {
            along, up, ground, ..
        } = plan;
        let mut marks = Vec::new();
        for (value, name) in &self.guides {
            let y = up.at(*value);
            if y < ground.top - 0.5 || y > ground.bottom + 0.5 {
                continue;
            }
            let line = vec![(ground.left, y), (plan.end, y)];
            // One without a name is a line that others are measured from.
            let ink = match name.is_empty() {
                true => colours.outline,
                false => colours.control_over,
            };
            marks.push(Mark::Line(line, Pen::new(1., ink)));
            let off = if self.margins.is_some() { 8. } else { 10. };
            marks.push(Mark::Words {
                at: (ground.left - off, y + 4.),
                from: From::End,
                text: name.clone(),
                letters: SMALL,
                ink: colours.ink_soft,
            });
        }
        if let Some(bars) = &self.bars {
            marks.extend(bars.marks(&plan, &self.uprights(&plan)));
            let names = [
                (&bars.names.0, ground.top, bars.inks.0),
                (&bars.names.1, ground.bottom, bars.inks.1),
            ];
            marks.extend(names.map(|(name, y, ink)| Mark::Words {
                at: (plan.end + 8., y + 4.),
                from: From::Start,
                text: name.clone(),
                letters: SMALL,
                ink: Rgba { a: 1., ..ink },
            }));
        }
        if let Joined::Straight(ink) = self.joined {
            marks.extend(self.straight(&plan, ink, colours));
            marks.extend(self.at_the_foot(&plan, size, colours, wide));
            marks.extend(self.present(&plan, ink, colours, wide));
            marks.extend(self.looked(&plan, colours));
            return marks;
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
        marks.extend(self.at_the_foot(&plan, size, colours, wide));
        if let Some((x, y)) = self.mark.and_then(|x| Some((x, self.at(x)?))) {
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

    /// The short lines and the words at the foot.
    fn at_the_foot(
        &self,
        plan: &Plan,
        size: (f32, f32),
        colours: &Palette,
        wide: Wide,
    ) -> Vec<Mark> {
        let ground = plan.ground;
        let on = |x: &f32| *x >= ground.left - 0.5 && *x <= ground.right + 0.5;
        // A chart that is told its margins has room for the lines.
        let lines = self.ticks.iter().filter(|_| self.margins.is_some());
        let lines = lines.map(|(at, _)| plan.along.at(*at)).filter(on);
        let lines = lines.map(|x| {
            let line = vec![(x, ground.bottom), (x, ground.bottom + 5.)];
            Mark::Line(line, Pen::new(1., colours.outline))
        });
        let mut marks: Vec<_> = lines.collect();
        let y = match self.margins {
            Some(_) => ground.bottom + UNDER,
            None => size.1 - 6.,
        };
        for (at, name) in &self.ticks {
            let half = wide(name, SMALL) / 2.;
            let x = plan.along.at(*at);
            if !on(&x) || name.is_empty() {
                continue;
            }
            let x = match self.margins {
                Some(_) if name.chars().count() > LONG.0 => x.max(ground.left + LONG.1),
                Some(_) => x.max(ground.left),
                None => x,
            };
            marks.push(Mark::Words {
                at: (x.min(size.0 - half).max(half), y),
                from: From::Middle,
                text: name.clone(),
                letters: SMALL,
                ink: colours.ink_soft,
            });
        }
        marks
    }

    /// Where two values stand over each other.
    fn uprights(&self, plan: &Plan) -> Vec<Upright> {
        let two = self.points.windows(2).filter(|two| two[0].0 == two[1].0);
        two.filter_map(|two| {
            Some(Upright {
                x: plan.x(two[0].0),
                ends: (plan.up.at(two[0].1?), plan.up.at(two[1].1?)),
            })
        })
        .collect()
    }

    /// The line from value to value.
    fn straight(&self, plan: &Plan, ink: Rgba, colours: &Palette) -> Vec<Mark> {
        let mut marks = Vec::new();
        for line in self.points.split(|(_, value)| value.is_none()) {
            let spot = |(x, y): &(f64, Option<f64>)| Some((plan.x(*x), plan.up.at((*y)?)));
            let line: Vec<_> = line.iter().filter_map(spot).collect();
            if line.len() > 1 {
                marks.push(Mark::Line(line.clone(), Pen::new(7., colours.card)));
                marks.push(Mark::Line(line, Pen::new(3., ink)));
            }
        }
        marks
    }

    /// Now, and what comes.
    fn present(&self, plan: &Plan, ink: Rgba, colours: &Palette, wide: Wide) -> Vec<Mark> {
        let Some(present) = &self.present else {
            return Vec::new();
        };
        let ground = plan.ground;
        let (now, foot) = (ground.right, ground.bottom);
        let strong = |text: &SharedString, x| Mark::Words {
            at: (x, foot + UNDER),
            from: From::Middle,
            text: text.clone(),
            letters: STRONG,
            ink: colours.ink,
        };
        let line = vec![(now, ground.top - 8.), (now, foot)];
        let mut marks = vec![Mark::Line(
            line,
            Pen::dashes(1., (3., 4.), colours.ink_faint),
        )];
        let last = (plan.x(present.last.0), plan.up.at(present.last.1));
        if let (Some(ahead), Some(way)) = (&present.ahead, plan.way) {
            if way.broken {
                let gap = vec![(now + 5., foot), (now + 16., foot)];
                marks.push(Mark::Line(gap, Pen::new(4., colours.card)));
                let slash = |x: f32| ((x, foot + 6.), (x + 4., foot - 6.));
                let slashes = vec![slash(now + 5.5), slash(now + 11.5)];
                marks.push(Mark::Strokes(slashes, Pen::new(1.5, colours.ink_strong)));
            }
            let end = (plan.x(ahead.end.0), plan.up.at(ahead.end.1));
            let line = plan.way_on(present.last.1, ahead);
            marks.push(Mark::Line(line, Pen::dots(3., 7., ink)));
            marks.extend(ring(end, 5., colours.card, ink));
            // Clear of the word under now, and not out of the picture.
            let half = wide(&ahead.name, STRONG) / 2.;
            let least = now + wide(&present.name, STRONG) / 2. + 6. + half;
            let x = end.0.max(least).min((plan.end - half).max(least));
            marks.push(strong(&ahead.name, x));
            let places = plan.miles(present.last.1, ahead);
            for (place, mile) in places.iter().zip(&ahead.miles) {
                let ink = if mile.vain {
                    colours.ink_faint
                } else {
                    mile.ink
                };
                let Place { dot, sign_at: sign } = *place;
                if place.threaded() {
                    let thread = vec![dot, (sign.0 - 11., sign.1)];
                    marks.push(Mark::Line(thread, Pen::new(1.5, ink)));
                }
                marks.extend(match mile.vain {
                    true => ring(dot, 5.5, colours.card, ink),
                    false => ring(dot, 5.5, ink, colours.card),
                });
                let corner = (sign.0 - 10., sign.1 - 10.);
                marks.push(Mark::Sign(mile.sign, corner, 20., ink));
            }
        }
        marks.extend(ring(last, 6., ink, colours.card));
        marks.push(strong(&present.name, now));
        marks
    }

    /// The place somebody looks at.
    fn looked(&self, plan: &Plan, colours: &Palette) -> Vec<Mark> {
        let Some(Looked { at, from }) = self.looked else {
            return Vec::new();
        };
        let (x, y) = (plan.x(at.0), plan.up.at(at.1));
        let ground = plan.ground;
        let line = vec![(x, ground.top - 8.), (x, ground.bottom)];
        let mut marks = vec![Mark::Line(line, Pen::new(1.5, colours.ink))];
        if let Some(from) = from {
            let other = (x, plan.up.at(from));
            marks.push(Mark::Line(vec![other, (x, y)], Pen::new(4., colours.ink)));
            marks.extend(ring(other, 5., colours.card, colours.ink));
        }
        marks.extend(ring((x, y), 6.5, colours.ink, colours.card));
        marks
    }

    /// The numbers that have room, each with its box: above the line, else under it.
    pub fn numbers(&self, size: (f32, f32), wide: Wide) -> Vec<(Area, SharedString)> {
        const HIGH: f32 = 18.;
        /// From the line to the box.
        const OFF: f32 = 8.;
        let Plan {
            along, up, ground, ..
        } = self.plan(size);
        let mut taken = Taken::new(ground, 2.);
        if let Some((x, y)) = self.mark.and_then(|x| Some((x, self.at(x)?))) {
            let (x, y) = (along.at(x), up.at(y));
            taken.block(Area {
                left: x - 8.,
                top: y - 8.,
                right: x + 8.,
                bottom: y + 8.,
            });
        }
        let mut numbers = Vec::new();
        for (at, text) in &self.values {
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

/// A dot with an edge around it.
fn ring(middle: Spot, radius: f32, fill: Rgba, edge: Rgba) -> [Mark; 2] {
    [
        Mark::Disc(middle, radius, fill),
        Mark::Circle(middle, radius, Pen::new(2.5, edge)),
    ]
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
    const SCENES: &'static [&'static str] = &["charts", "histories"];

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
            values: (points.iter())
                .filter_map(|(x, y)| Some((*x, format!("{:.0}", (*y)?).into())))
                .collect(),
            points,
            across: (0., last),
            up: None,
            least: 5.,
            guides: vec![(0., "0".into())],
            ticks: vec![(0., "first".into()), (last, "last".into())],
            colours: vec![(10., DARK.warn), (0., DARK.accent)],
            filled: true,
            mark: Some(last / 2.),
            ..ChartData::default()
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

    /// A tick has a short line only where there is room for it, and a word only if it is
    /// given one. A long word keeps off the left end.
    #[test]
    fn a_tick_has_a_line_and_perhaps_a_word() {
        let of = |margins| {
            let data = ChartData {
                across: (0., 10.),
                ticks: vec![(0.5, "Yesterday".into()), (5., SharedString::default())],
                margins,
                ..ChartData::default()
            };
            let (size, colours) = ((220., 100.), &DARK);
            let plan = data.plan(size);
            let marks = data.at_the_foot(&plan, size, colours, &half);
            let lines = marks.iter().filter(|it| matches!(it, Mark::Line(..)));
            let words = marks.iter().filter_map(|it| match it {
                Mark::Words { at, .. } => Some(at.0 - plan.ground.left),
                _ => None,
            });
            (lines.count(), words.collect::<Vec<_>>())
        };
        let (lines, words) = of(None);
        assert_eq!((lines, words.len()), (0, 1));
        let margins = Margins {
            left: 40.,
            top: 10.,
            right: 40.,
            foot: 30.,
            ahead: 0.,
        };
        assert_eq!(of(Some(margins)), (2, vec![LONG.1]));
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
