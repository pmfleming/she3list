//! A piece from its start to its end, and where it is in it.

use gpui::{
    App, Bounds, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    Rgba, SharedString, Styled as _, Window, canvas, div, point, px, size as area,
};

use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::text;

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Seek>];

/// How high it is.
pub const HEIGHT: Pixels = px(72.);
/// The line begins and ends this far from the edges.
pub const INSET: Pixels = px(16.);
/// The middle of the line, from the top.
pub const MIDDLE: Pixels = px(22.);
/// How thick the line is.
const LINE: Pixels = px(12.);

/// The mark on the line. What it holds is its share of the line, 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SeekMark {
    /// There is none.
    #[default]
    None,
    /// Where it is.
    Here,
    /// The place that is being chosen.
    Aim(f32),
    /// The place that was asked for.
    Asked(f32),
}

/// The data of a line of time.
#[derive(Debug, Clone, PartialEq)]
pub struct SeekData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// The place in words.
    pub value: SharedString,
    /// How long it is, in words. Without a length the line is dotted.
    pub length: Option<SharedString>,
    /// Where it is now: the share of the line that it has come, 0 to 1.
    pub share: Option<f32>,
    /// See [`SeekMark`].
    pub mark: SeekMark,
    /// It moves now.
    pub moving: bool,
    /// The shares of the line at which even times are.
    pub ticks: Vec<f32>,
}

/// A piece from its start to its end, and where it is in it. Draws a [`SeekData`].
#[derive(IntoElement)]
pub struct Seek {
    data: SeekData,
    reporter: Reporter,
}

impl Seek {
    /// A line of time.
    pub fn new(data: SeekData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

/// A round-ended piece of the line, `thick` high.
fn stroke(from: Pixels, to: Pixels, middle: Pixels, thick: Pixels, ink: Rgba, window: &mut Window) {
    let half = thick / 2.;
    let bounds = Bounds::from_corners(
        point(from - half, middle - half),
        point(to + half, middle + half),
    );
    window.paint_quad(gpui::fill(bounds, ink).corner_radii(half));
}

/// Dots `every` so many pixels.
fn dots(
    (from, to): (Pixels, Pixels),
    middle: Pixels,
    (long, thick, every): (Pixels, Pixels, Pixels),
    ink: Rgba,
    window: &mut Window,
) {
    let mut at = from;
    while at <= to {
        stroke(at, (at + long).min(to), middle, thick, ink, window);
        at += every;
    }
}

/// A round-ended bar that stands on the line, `more` larger than the mark itself.
fn bar(at: Pixels, middle: Pixels, more: Pixels, ink: Rgba, window: &mut Window) {
    let half = area(px(2.5) + more, px(17.) + more);
    let bounds = Bounds::from_corners(
        point(at - half.width, middle - half.height),
        point(at + half.width, middle + half.height),
    );
    window.paint_quad(gpui::fill(bounds, ink).corner_radii(half.width));
}

impl Component for Seek {
    type Data = SeekData;
    const PURPOSE: &'static str = "A piece from its start to its end, and where it is in it.";
    const SCENES: &'static [&'static str] = &["seeks"];

    fn describe(data: &SeekData) -> Described {
        let kind = Kind::Slider {
            name: data.name.clone(),
            value: data.value.clone(),
        };
        let aims = matches!(data.mark, SeekMark::Aim(_));
        let asked = matches!(data.mark, SeekMark::Asked(_));
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, aims)
            .is(State::Busy, asked)
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with_picture(data.id)
    }
}

impl RenderOnce for Seek {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = *palette(cx);
        let said = Self::said(&self.data);
        let SeekData {
            id,
            name: _,
            asleep: _,
            value: _,
            length,
            share,
            mark,
            moving,
            ticks,
        } = self.data;
        let known = length.is_some();
        let picture = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let from = bounds.left() + INSET;
                let to = bounds.right() - INSET;
                let middle = bounds.top() + MIDDLE;
                if !known {
                    let ink = if moving {
                        colours.selection
                    } else {
                        colours.outline
                    };
                    let dot = (px(0.1), px(5.), px(13.1));
                    dots((from, to), middle, dot, ink, window);
                    return;
                }
                let place = |share: f32| from + (to - from) * share.clamp(0., 1.);
                stroke(from, to, middle, LINE, colours.control_over, window);
                for tick in ticks {
                    let x = place(tick);
                    let line = Bounds::from_corners(
                        point(x - px(0.75), middle + px(15.)),
                        point(x + px(0.75), middle + px(21.)),
                    );
                    window.paint_quad(gpui::fill(line, colours.outline));
                }
                let goal = match mark {
                    SeekMark::Aim(at) => Some((place(at), true)),
                    SeekMark::Asked(at) => Some((place(at), false)),
                    _ => None,
                };
                let now = share.map(place);
                if let Some(now) = now.filter(|now| *now > from + px(0.5)) {
                    // Its round end reaches just as far as the place.
                    let end = now - LINE / 2.;
                    let ink = if moving {
                        colours.accent
                    } else {
                        colours.ink_faint
                    };
                    stroke(from, end.max(from), middle, LINE, ink, window);
                }
                if let Some((goal, aims)) = goal {
                    let ink = if aims {
                        colours.accent_over
                    } else {
                        colours.selection
                    };
                    if let Some(now) = now {
                        let way = (now.min(goal) + px(5.), now.max(goal) - px(5.));
                        if way.1 - way.0 > px(-1.) {
                            dots(way, middle, (px(1.), px(4.), px(9.)), ink, window);
                        }
                        if (goal - now).abs() > px(3.) {
                            stroke(now, now, middle, px(15.), colours.card, window);
                            stroke(now, now, middle, px(9.), colours.ink, window);
                        }
                    }
                    if aims {
                        bar(goal, middle, px(2.), colours.card, window);
                        bar(goal, middle, px(0.), ink, window);
                    } else {
                        // Hollow: it is not there yet.
                        bar(goal, middle, px(1.), ink, window);
                        bar(goal, middle, px(-1.), colours.card, window);
                    }
                } else if let (Some(now), SeekMark::Here) = (now, mark) {
                    let ink = if moving {
                        colours.accent_over
                    } else {
                        colours.ink_soft
                    };
                    bar(now, middle, px(2.), colours.card, window);
                    bar(now, middle, px(0.), ink, window);
                }
            },
        );
        let shape = div()
            .id(("seek", id))
            .debug_selector(|| format!("seek-{id}"))
            .relative()
            .w_full()
            .h(HEIGHT)
            .child(picture.absolute().size_full())
            .children(length.map(|length| {
                div()
                    .absolute()
                    .right(INSET - px(4.))
                    .top(px(48.))
                    .text(text::TIP)
                    .text_color(colours.ink)
                    .child(length)
            }))
            .child(said.track(&self.reporter));
        said.put_on(shape, Some(&self.reporter))
    }
}
