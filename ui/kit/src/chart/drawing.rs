//! A picture as a list of simple marks. How it is made up can be tested without a
//! window; only [`Drawing`] needs one.

use gpui::{
    AnyElement, App, Bounds, ContentMask, FillRule, FontWeight, IntoElement, LineCap, LineJoin,
    ParentElement as _, PathBuilder, PathStyle, Pixels, Point, RenderOnce, Rgba, SharedString,
    Styled as _, TextAlign, TextRun, TransformationMatrix, Window, canvas, div, font, point, px,
    size,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::icons::{Art, Sign, art};
use crate::tokens::FAMILY;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Drawing>];

/// A place, in pixels from the top left of the drawing.
pub type Spot = (f32, f32);

/// A step along an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Begins here.
    To(Spot),
    /// Straight on to here.
    Line(Spot),
    /// Along a circle of this radius, the short way, with the clock.
    Arc(f32, Spot),
    /// Back to the beginning.
    Close,
}

/// How an area is filled.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// With one colour.
    Flat(Rgba),
    /// With colours from the top: each reaches down to its place, the last one to the
    /// end.
    Bands(Vec<(f32, Rgba)>),
}

/// How a line is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pen {
    /// How thick.
    pub width: f32,
    /// Its colour.
    pub ink: Rgba,
    /// So much line, then so much nothing. Its ends are round, so a length of 0.1 makes
    /// dots.
    pub dash: Option<(f32, f32)>,
}

impl Pen {
    /// A whole line.
    pub const fn new(width: f32, ink: Rgba) -> Self {
        Self {
            width,
            ink,
            dash: None,
        }
    }

    /// Dots, so far apart.
    pub const fn dots(width: f32, every: f32, ink: Rgba) -> Self {
        Self::dashes(width, (0.1, every), ink)
    }

    /// Pieces, and how far they are apart.
    pub const fn dashes(width: f32, dash: (f32, f32), ink: Rgba) -> Self {
        Self {
            width,
            ink,
            dash: Some(dash),
        }
    }
}

/// How letters look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letters {
    /// Font size.
    pub size: f32,
    /// Weight. There are 400, 450, 500, 600, 620 and 650.
    pub weight: f32,
    /// Figures as large as a clock. They are drawn for that size, close together, and
    /// have a weight of their own.
    pub large: bool,
}

impl Letters {
    /// Letters of a size and a weight.
    pub const fn new(size: f32, weight: f32) -> Self {
        Self {
            size,
            weight,
            large: false,
        }
    }

    /// Large figures.
    pub const fn large(size: f32) -> Self {
        Self {
            size,
            weight: 530.,
            large: true,
        }
    }

    fn font(&self) -> gpui::Font {
        let mut font = font(if self.large {
            SharedString::from(format!("{FAMILY} Large"))
        } else {
            FAMILY.into()
        });
        font.weight = FontWeight(self.weight);
        font
    }

    /// How much closer together its letters stand.
    fn closer(&self) -> f32 {
        if self.large { 2. } else { 0. }
    }
}

/// How wide a text is. For the pure functions that place words: a test can answer
/// without a font.
pub type Wide<'a> = &'a dyn Fn(&str, Letters) -> f32;

/// The part of a text that `x` is the place of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum From {
    /// Its beginning.
    #[default]
    Start,
    /// Its middle.
    Middle,
    /// Its end.
    End,
}

/// One thing in a drawing. What comes later lies over what came before.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A filled area. Where parts of it lie over each other they are one.
    Fill(Vec<Step>, Paint),
    /// A line through these places. Its ends and its corners are round.
    Line(Vec<Spot>, Pen),
    /// The same with steps.
    Way(Vec<Step>, Pen),
    /// Short lines of one kind.
    Strokes(Vec<(Spot, Spot)>, Pen),
    /// A box: left, top, width, height, and how round its corners are.
    Box([f32; 4], f32, Paint),
    /// The edge of a box, inside of it.
    Frame([f32; 4], f32, Pen),
    /// A disc: middle, radius, and what it is filled with.
    Disc(Spot, f32, Rgba),
    /// A circle: middle, radius to the middle of the line.
    Circle(Spot, f32, Pen),
    /// Words. The place is on the line the letters stand on.
    Words {
        /// Where.
        at: Spot,
        /// What the place is of them.
        from: From,
        /// The words.
        text: SharedString,
        /// How they look.
        letters: Letters,
        /// Their colour.
        ink: Rgba,
    },
    /// A picture: its left upper corner and its size.
    Art(Art, Spot, f32),
    /// A sign: its left upper corner and its size.
    Sign(Sign, Spot, f32, Rgba),
    /// Marks that are only seen between these two heights. No pictures.
    Within(f32, f32, Vec<Mark>),
}

/// The outline of an area under a line, down to `foot`.
pub fn under(line: &[Spot], foot: f32) -> Vec<Step> {
    let (Some(first), Some(last)) = (line.first(), line.last()) else {
        return Vec::new();
    };
    let mut steps = vec![Step::To((first.0, foot))];
    steps.extend(line.iter().map(|spot| Step::Line(*spot)));
    steps.extend([Step::Line((last.0, foot)), Step::Close]);
    steps
}

/// How wide a text is with the kit's font.
pub fn wide(text: &str, letters: Letters, window: &Window) -> f32 {
    let line = shape(text.to_owned().into(), letters, gpui::rgba(0), window);
    let gaps = text.chars().count().saturating_sub(1) as f32;
    f32::from(line.width()) - letters.closer() * gaps
}

/// The same without a window, from the widths of the letters alone.
pub fn measured(cx: &App) -> impl Fn(&str, Letters) -> f32 + use<> {
    let system = cx.text_system().clone();
    move |text, letters| {
        let font = system.resolve_font(&letters.font());
        let size = px(letters.size);
        let each = text.chars();
        let each = each.map(|letter| system.layout_width(font, size, letter));
        let gaps = text.chars().count().saturating_sub(1) as f32;
        each.map(f32::from).sum::<f32>() - letters.closer() * gaps
    }
}

fn shape(text: SharedString, letters: Letters, ink: Rgba, window: &Window) -> gpui::ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: letters.font(),
        color: ink.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, px(letters.size), &[run], None)
}

fn path(steps: &[Step], origin: Point<Pixels>, style: PathStyle) -> PathBuilder {
    let at = |(x, y): Spot| origin + point(px(x), px(y));
    let mut path = PathBuilder::default().with_style(style);
    for step in steps {
        match *step {
            Step::To(to) => path.move_to(at(to)),
            Step::Line(to) => path.line_to(at(to)),
            Step::Arc(radius, to) => {
                let radii = point(px(radius), px(radius));
                path.arc_to(radii, px(0.), false, true, at(to));
            }
            Step::Close => path.close(),
        }
    }
    path
}

fn stroke(steps: &[Step], pen: Pen, origin: Point<Pixels>, window: &mut Window) {
    let style = PathStyle::Stroke(gpui::StrokeOptions {
        line_width: pen.width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    });
    let mut path = path(steps, origin, style);
    if let Some((line, gap)) = pen.dash {
        path = path.dash_array(&[px(line), px(gap)]);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, pen.ink);
    }
}

/// Paints the bands of colours, one after the other, each cut to its heights.
fn banded(
    paint: &Paint,
    window: &mut Window,
    origin: Point<Pixels>,
    one: impl Fn(Rgba, &mut Window),
) {
    let bands = match paint {
        Paint::Flat(ink) => return one(*ink, window),
        Paint::Bands(bands) => bands,
    };
    let mut top = f32::MIN / 4.;
    for (at, (bottom, ink)) in bands.iter().enumerate() {
        let bottom = if at + 1 == bands.len() {
            f32::MAX / 4.
        } else {
            *bottom
        };
        if bottom > top {
            window.with_content_mask(Some(between(origin, top, bottom)), |window| {
                one(*ink, window);
            });
            top = bottom;
        }
    }
}

/// The whole width between two heights.
fn between(origin: Point<Pixels>, top: f32, bottom: f32) -> ContentMask<Pixels> {
    const FAR: f32 = 1e5;
    let (top, bottom) = (top.clamp(-FAR, FAR), bottom.clamp(-FAR, FAR));
    ContentMask {
        bounds: Bounds::new(
            origin + point(px(-FAR), px(top)),
            size(px(2. * FAR), px((bottom - top).max(0.))),
        ),
    }
}

/// Paints marks with their left upper corner at `origin`. Pictures are left out: they
/// are elements, see [`Drawing`].
pub fn paint(marks: &[Mark], origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let at = |(x, y): Spot| origin + point(px(x), px(y));
    let bounds = |[x, y, w, h]: [f32; 4]| Bounds::new(at((x, y)), size(px(w), px(h)));
    for mark in marks {
        match mark {
            Mark::Fill(steps, colours) => {
                let style = PathStyle::Fill(gpui::FillOptions {
                    fill_rule: FillRule::NonZero,
                });
                if let Ok(path) = path(steps, origin, style).build() {
                    banded(colours, window, origin, |ink, window| {
                        window.paint_path(path.clone(), ink);
                    });
                }
            }
            Mark::Line(spots, pen) => {
                let steps: Vec<_> = (spots.iter().enumerate())
                    .map(|(n, spot)| {
                        if n == 0 {
                            Step::To(*spot)
                        } else {
                            Step::Line(*spot)
                        }
                    })
                    .collect();
                stroke(&steps, *pen, origin, window);
            }
            Mark::Way(steps, pen) => stroke(steps, *pen, origin, window),
            Mark::Strokes(lines, pen) => {
                let steps: Vec<_> = (lines.iter())
                    .flat_map(|(from, to)| [Step::To(*from), Step::Line(*to)])
                    .collect();
                stroke(&steps, *pen, origin, window);
            }
            Mark::Box(area, round, colours) => {
                let quad = bounds(*area);
                banded(colours, window, origin, |ink, window| {
                    window.paint_quad(gpui::fill(quad, ink).corner_radii(px(*round)));
                });
            }
            Mark::Frame([x, y, w, h], round, pen) => {
                let half = pen.width / 2.;
                let edge = [x + half, y + half, w - pen.width, h - pen.width];
                let steps = rounded(edge, (round - half).max(0.));
                stroke(&steps, *pen, origin, window);
            }
            Mark::Disc(middle, radius, ink) => {
                // Not a quad: GPUI moves those to whole pixels.
                let style = PathStyle::Fill(gpui::FillOptions::default());
                if let Ok(path) = path(&circle(*middle, *radius), origin, style).build() {
                    window.paint_path(path, *ink);
                }
            }
            Mark::Circle(middle, radius, pen) => {
                stroke(&circle(*middle, *radius), *pen, origin, window);
            }
            Mark::Words {
                at: place,
                from,
                text,
                letters,
                ink,
            } => words(text, *letters, *from, *ink, at(*place), window, cx),
            Mark::Sign(sign, place, side, ink) => {
                let _ = window.paint_svg(
                    Bounds::new(at(*place), size(px(*side), px(*side))),
                    sign.path().into(),
                    None,
                    TransformationMatrix::unit(),
                    (*ink).into(),
                    cx,
                );
            }
            Mark::Within(top, bottom, marks) => {
                window.with_content_mask(Some(between(origin, *top, *bottom)), |window| {
                    paint(marks, origin, window, cx);
                });
            }
            Mark::Art(..) => {}
        }
    }
}

fn words(
    text: &SharedString,
    letters: Letters,
    from: From,
    ink: Rgba,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let whole = wide(text, letters, window);
    let mut x = at.x
        - px(match from {
            From::Start => 0.,
            From::Middle => whole / 2.,
            From::End => whole,
        });
    // GPUI cannot bring letters closer together, so each is put down by itself.
    let pieces: Vec<SharedString> = if letters.closer() > 0. {
        text.chars().map(|it| it.to_string().into()).collect()
    } else {
        vec![text.clone()]
    };
    for piece in pieces {
        let line = shape(piece, letters, ink, window);
        // It is painted into a line as high as the letters, and stands on its foot.
        let (ascent, descent) = (line.ascent, line.descent);
        let origin = point(x, at.y - ascent);
        let _ = line.paint(origin, ascent + descent, TextAlign::Left, None, window, cx);
        x += line.width() - px(letters.closer());
    }
}

/// A box with round corners.
fn rounded([x, y, w, h]: [f32; 4], round: f32) -> Vec<Step> {
    let r = round.min(w / 2.).min(h / 2.);
    let (right, bottom) = (x + w, y + h);
    vec![
        Step::To((x + r, y)),
        Step::Line((right - r, y)),
        Step::Arc(r, (right, y + r)),
        Step::Line((right, bottom - r)),
        Step::Arc(r, (right - r, bottom)),
        Step::Line((x + r, bottom)),
        Step::Arc(r, (x, bottom - r)),
        Step::Line((x, y + r)),
        Step::Arc(r, (x + r, y)),
        Step::Close,
    ]
}

/// The part of a box with round corners that lies between two places along it. GPUI
/// cuts a picture only at whole boxes.
pub fn slice([x, y, w, h]: [f32; 4], round: f32, (from, to): (f32, f32)) -> Vec<Step> {
    let (right, bottom) = (x + w, y + h);
    let (from, to) = (from.max(x), to.min(right));
    if to <= from {
        return Vec::new();
    }
    // How far the edge has turned in at a place.
    let turned = |at: f32| {
        let beyond = (x + round - at).max(at - (right - round)).clamp(0., round);
        round - (round * round - beyond * beyond).max(0.).sqrt()
    };
    let mut places = vec![from];
    let mut at = from.floor() + 1.;
    while at < to {
        if at <= x + round || at >= right - round {
            places.push(at);
        }
        at += 1.;
    }
    places.push(to);
    let over = places.iter().map(|at| Step::Line((*at, y + turned(*at))));
    let under = places.iter().rev();
    let under = under.map(|at| Step::Line((*at, bottom - turned(*at))));
    let mut steps: Vec<_> = over.chain(under).collect();
    steps[0] = Step::To((from, y + turned(from)));
    steps.push(Step::Close);
    steps
}

/// A circle, in four pieces from the right on.
pub fn circle((x, y): Spot, r: f32) -> Vec<Step> {
    vec![
        Step::To((x + r, y)),
        Step::Arc(r, (x, y + r)),
        Step::Arc(r, (x - r, y)),
        Step::Arc(r, (x, y - r)),
        Step::Arc(r, (x + r, y)),
        Step::Close,
    ]
}

/// Draws marks on a ground of a fixed size.
#[derive(IntoElement)]
pub struct Drawing {
    marks: Vec<Mark>,
}

impl Drawing {
    /// A drawing of these marks.
    pub fn new(marks: Vec<Mark>) -> Self {
        Self { marks }
    }
}

impl Component for Drawing {
    type Data = Self;
    const PURPOSE: &'static str = "Draws marks on a ground of a fixed size.";
    const SCENES: &'static [&'static str] = &["marks"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Ornament)
    }
}

impl RenderOnce for Drawing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let mut layers: Vec<AnyElement> = Vec::new();
        let mut painted: Vec<Mark> = Vec::new();
        let flat = |marks: Vec<Mark>| {
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| paint(&marks, bounds.origin, window, cx),
            )
            .absolute()
            .size_full()
            .into_any_element()
        };
        for mark in self.marks {
            if let Mark::Art(name, (x, y), side) = mark {
                if !painted.is_empty() {
                    layers.push(flat(std::mem::take(&mut painted)));
                }
                let place = div().absolute().left(px(x)).top(px(y));
                layers.push(place.child(art(name, px(side))).into_any_element());
            } else {
                painted.push(mark);
            }
        }
        if !painted.is_empty() {
            layers.push(flat(painted));
        }
        said.put_plain(div().relative().size_full().children(layers))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn a_slice_stays_in_its_box_and_between_its_places(
            w in 60.0..500f32, h in 50.0..200f32, round in 0.0..25f32,
            from in -20.0..520f32, on in 0.0..520f32,
        ) {
            let steps = slice([10., 20., w, h], round, (from, from + on));
            for step in steps {
                let (Step::To((x, y)) | Step::Line((x, y))) = step else { continue };
                prop_assert!(x >= from.max(10.) - 0.01 && x <= (from + on).min(10. + w) + 0.01);
                prop_assert!(y >= 20. - 0.01 && y <= 20. + h + 0.01);
                // Out of the corners.
                let (dx, dy) = (
                    (10. + round - x).max(x - (10. + w - round)).max(0.),
                    (20. + round - y).max(y - (20. + h - round)).max(0.),
                );
                prop_assert!(dx.hypot(dy) <= round + 0.01);
            }
        }
    }
}
