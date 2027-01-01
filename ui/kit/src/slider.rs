//! Values on a line: one, or two that keep a distance.

use gpui::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels,
    RenderOnce, Rgba, SharedString, Styled as _, Window, canvas, div, point, px, relative,
};

use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{Palette, radius, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Pair>, Declared::of::<Slider>];

/// How thick the line is.
const LINE: Pixels = px(16.);
/// How far the ends of a linked pair are from the ends of its place.
const PAIR_INSET: Pixels = px(16.);
/// How high a linked pair is, and how high the part is that its name stands beside.
pub const PAIR_HEIGHT: Pixels = px(82.);
/// See [`PAIR_HEIGHT`].
pub const PAIR_BAND: Pixels = px(76.);

/// The data of a slider. Every share is one of the line, 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct SliderData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// Where the value stands: its share of the line.
    pub share: f32,
    /// The shares of several things, when they differ. Then `share` is not drawn.
    pub shares: Vec<f32>,
    /// The value in words.
    pub value: SharedString,
    /// It is being moved.
    pub editing: bool,
}

/// A value on a line. Draws a [`SliderData`].
#[derive(IntoElement)]
pub struct Slider {
    data: SliderData,
    reporter: Reporter,
}

impl Slider {
    /// A slider.
    pub fn new(data: SliderData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

/// A handle with the ground of the card around it. `width` is that of the mark.
fn handle(share: f32, width: Pixels, height: Pixels, gap: Pixels, colours: &Palette) -> Div {
    let whole = (width + gap * 2., height + gap * 2.);
    div()
        .absolute()
        .left(relative(share.clamp(0., 1.)))
        .top((LINE - whole.1) / 2.)
        .ml(-whole.0 / 2.)
        .w(whole.0)
        .h(whole.1)
        .p(gap)
        .rounded(px(6.))
        .bg(colours.card)
        .child(div().size_full().rounded(px(2.)).bg(colours.accent_over))
}

impl Component for Slider {
    type Data = SliderData;
    const PURPOSE: &'static str = "A value on a line.";
    const SCENES: &'static [&'static str] = &["numbers"];

    fn describe(data: &SliderData) -> Described {
        // No value is drawn while there are several.
        let value = match data.shares[..] {
            [] => data.value.clone(),
            _ => SharedString::default(),
        };
        let kind = Kind::Slider {
            name: data.name.clone(),
            value,
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing)
            .is(State::Mixed, !data.shares.is_empty())
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with_line(data.id)
    }
}

impl RenderOnce for Slider {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let data = self.data;
        let mixed = !data.shares.is_empty();
        let line = div()
            .relative()
            .flex_1()
            .h(LINE)
            .rounded_full()
            .bg(colours.control);
        let line = if mixed {
            line.children(data.shares.iter().map(|share| {
                div()
                    .absolute()
                    .left(relative(share.clamp(0., 1.)))
                    .top_0()
                    .ml(-LINE / 2.)
                    .size(LINE)
                    .rounded_full()
                    .border_2()
                    .border_color(colours.accent)
                    .bg(colours.card)
            }))
        } else {
            let width = if data.editing { px(2.) } else { px(4.) };
            line.child(
                div()
                    .h_full()
                    .w(relative(data.share.clamp(0., 1.)))
                    .rounded_l_full()
                    .bg(colours.accent),
            )
            .child(handle(data.share, width, px(32.), px(5.), colours))
        };
        // The hand may take hold a little above and below the line.
        let hold = div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(-8.))
            .bottom(px(-8.));
        let shape = div()
            .id(("slider", data.id))
            .debug_selector(|| format!("slider-{}", data.id))
            .flex()
            .flex_1()
            .items_center()
            .px(px(10.))
            .child(line.child(hold.child(said.track(&self.reporter))))
            .child(
                div()
                    .debug_selector(|| format!("shows-{}-{}", data.id, data.value))
                    .flex_none()
                    .w(px(54.))
                    .mr(px(-10.))
                    .ml(px(10.))
                    .text_right()
                    .whitespace_nowrap()
                    .children((!mixed).then_some(data.value)),
            );
        said.put_on(shape, Some(&self.reporter))
    }
}

/// One of the two marks of a linked pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the names say it")]
pub enum End {
    Lower,
    Upper,
}

/// The data of a linked pair. Every share is one of the line, 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct PairData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// Where the lower mark stands: its share of the line.
    pub lower: f32,
    /// Where the upper mark stands: its share of the line.
    pub upper: f32,
    /// Both values in words.
    pub values: [SharedString; 2],
    /// The share at which the least distance from the lower mark ends.
    pub least: f32,
    /// The share at the beginning of the line that cannot be taken.
    pub forbidden: f32,
    /// The mark that has the keys, while it is being edited.
    pub editing: Option<End>,
    /// Shares with their words, shown while it is being edited.
    pub ticks: Vec<(f32, SharedString)>,
}

/// Two values on a line that keep a distance. Draws a [`PairData`].
#[derive(IntoElement)]
pub struct Pair {
    data: PairData,
    reporter: Reporter,
}

impl Pair {
    /// A linked pair.
    pub fn new(data: PairData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Pair {
    type Data = PairData;
    const PURPOSE: &'static str = "Two values on a line that keep a distance.";
    const SCENES: &'static [&'static str] = &["numbers"];

    fn describe(data: &PairData) -> Described {
        let [low, high] = &data.values;
        let kind = Kind::Slider {
            name: data.name.clone(),
            value: format!("{low} to {high}").into(),
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing.is_some())
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with_line(data.id)
    }
}

impl RenderOnce for Pair {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let PairData {
            id,
            name: _,
            asleep: _,
            lower,
            upper,
            values: [low, high],
            least,
            forbidden,
            editing,
            ticks,
        } = self.data;
        let part = |from: f32, to: f32, colour: Rgba| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from.clamp(0., 1.)))
                .w(relative((to.min(1.) - from).max(0.)))
                .bg(colour)
        };
        let mark = |end, share| {
            let width = if editing == Some(end) { px(2.) } else { px(4.) };
            handle(share, width, px(28.), px(4.), colours)
        };
        let figure = |end: End, share: f32, words: SharedString| {
            let ink = match editing {
                Some(other) if other != end => colours.ink_soft,
                _ => colours.ink,
            };
            // Both figures hang outward, so that they never touch.
            let place = div()
                .absolute()
                .top(px(-31.))
                .left(relative(share))
                .w(px(60.))
                .text(text::HEADING)
                .text_size(text::STATUS.size)
                .text_color(ink)
                .whitespace_nowrap()
                .child(words);
            match end {
                End::Lower => place.ml(px(-53.)).text_right(),
                End::Upper => place.ml(px(-6.)),
            }
        };
        let hatch = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    let mut x = bounds.left() - bounds.size.height;
                    while x < bounds.right() {
                        let mut path = PathBuilder::stroke(px(2.));
                        path.move_to(point(x, bounds.bottom()));
                        path.line_to(point(x + bounds.size.height, bounds.top()));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, colours.ink_faint);
                        }
                        x += px(8.5);
                    }
                });
            },
        );
        let line = div()
            .absolute()
            .top(px(30.))
            .left(PAIR_INSET)
            .right(PAIR_INSET)
            .h(LINE)
            .rounded_full()
            .bg(colours.control_over)
            .children((forbidden > 0.).then(|| {
                part(0., forbidden, colours.control)
                    .rounded_l_full()
                    .border_r_1()
                    .border_color(colours.card)
                    .child(hatch.size_full())
            }))
            .child(part(lower, upper, colours.accent))
            .child(part(lower, least.min(upper), colours.selection))
            .child(mark(End::Lower, lower))
            .child(mark(End::Upper, upper))
            .child(figure(End::Lower, lower, low.clone()))
            .child(figure(End::Upper, upper, high.clone()))
            .children(
                (if editing.is_some() { ticks } else { Vec::new() })
                    .into_iter()
                    .map(|(share, words)| {
                        div()
                            .absolute()
                            .top(px(26.))
                            .left(relative(share))
                            .ml(px(-30.))
                            .w(px(60.))
                            .text_center()
                            .text(text::HINT)
                            .text_size(px(11.))
                            .text_color(colours.ink_faint)
                            .child(words)
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(-8.))
                    .bottom(px(-8.))
                    .child(said.track(&self.reporter)),
            );
        let shape = div()
            .id(("pair", id))
            .debug_selector(|| format!("shows-{id}-{low} to {high}"))
            .relative()
            .flex_1()
            .h(PAIR_HEIGHT)
            .rounded(radius::CORNER)
            .child(line);
        said.put_on(shape, Some(&self.reporter))
    }
}
