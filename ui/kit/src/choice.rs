//! One of several: words side by side, words in lines, pictures, or a long list.

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, Rgba, Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};

use crate::icons::{Icon, Sign, sign};
use crate::scroll::ScrollArea;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tip::Tip;
use crate::tokens::{TextSpec, radius, size, space, text};

/// How high one line of a long list is, and how much room is around the lines.
pub const REEL_LINE: Pixels = px(32.);
/// See [`REEL_LINE`].
pub const REEL_EDGE: Pixels = px(4.);

/// One of the options.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionData {
    /// Reported as [`Spot::Option`].
    pub id: Id,
    /// Its picture or sign.
    pub icon: Option<Icon>,
    /// Its name.
    pub name: SharedString,
    /// It cannot be chosen now. It still reports presses.
    pub asleep: bool,
}

/// How the options stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arrangement {
    /// Words side by side, all as wide.
    #[default]
    Line,
    /// Words in lines of this many.
    Lines(usize),
    /// Pictures side by side, and the name of the chosen one behind them.
    Pictures,
    /// Pictures so high side by side, as wide as there is room. What the chosen one is
    /// called stands elsewhere, or is said by the status line.
    Signs(u16),
}

/// The data of a choice.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// The options in their order.
    pub options: Vec<OptionData>,
    /// The chosen one.
    pub chosen: Option<Id>,
    /// The one that was asked for but could not be saved.
    pub wanted: Option<Id>,
    /// It is being edited.
    pub editing: bool,
    /// How they stand.
    pub arrangement: Arrangement,
}

/// How an option stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    No,
    Chosen,
    Wanted,
    Asleep,
}

impl ChoiceData {
    fn pick(&self, option: &OptionData) -> Pick {
        match Some(option.id) {
            id if id == self.wanted => Pick::Wanted,
            id if id == self.chosen => Pick::Chosen,
            _ if option.asleep => Pick::Asleep,
            _ => Pick::No,
        }
    }
}

/// The part of an option that all arrangements share.
fn option(field: Id, option: &OptionData, pick: Pick) -> Stateful<Div> {
    let name = option.name.clone();
    div()
        .id(("option", option.id))
        .debug_selector(|| {
            let chosen = if pick == Pick::Chosen {
                "chosen"
            } else {
                "option"
            };
            format!("{chosen}-{field}-{}", option.id)
        })
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_selected(pick == Pick::Chosen)
        .flex()
        .items_center()
        .rounded_full()
}

/// The ring of something that is being edited.
pub(crate) fn ring(editing: bool, corner: Pixels, colour: Rgba) -> Option<AnyElement> {
    let ring = div()
        .absolute()
        .inset(-size::RING)
        .rounded(corner)
        .border_2()
        .border_color(colour);
    editing.then(|| ring.into_any_element())
}

/// Draws a [`ChoiceData`].
#[derive(IntoElement)]
pub struct Choice {
    data: ChoiceData,
    reporter: Reporter,
}

impl Choice {
    /// A choice.
    pub fn new(data: ChoiceData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for Choice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let Self { data, reporter } = self;
        let field = data.id;
        let signs = match data.arrangement {
            Arrangement::Signs(high) => Some(px(f32::from(high))),
            _ => None,
        };
        let pictures = data.arrangement == Arrangement::Pictures || signs.is_some();
        let entry = |it: &OptionData| {
            let pick = data.pick(it);
            let ink = match pick {
                Pick::Chosen => colours.on_accent,
                Pick::Wanted => colours.error_soft,
                Pick::Asleep => colours.outline,
                Pick::No => colours.ink_soft,
            };
            let shape = option(field, it, pick)
                .relative()
                .flex_1()
                .min_w_0()
                .h(signs.unwrap_or(px(34.)))
                .justify_center()
                .gap(space::SMALL);
            let shape = match pick {
                Pick::Chosen => shape.bg(colours.accent),
                Pick::Wanted => shape.child(
                    // Inside, so that all options stay as wide.
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border_2()
                        .border_color(colours.error),
                ),
                _ => shape.hover(|style| style.bg(colours.control_over)),
            };
            let glyph = if pictures { px(22.) } else { size::SIGN_SMALL };
            let shape = shape.children(it.icon.map(|icon| {
                let shown = if pictures && pick != Pick::Chosen {
                    0.8
                } else {
                    1.
                };
                div()
                    .flex_none()
                    .opacity(shown)
                    .child(icon.draw(glyph, ink))
            }));
            let shape = if pictures {
                let tip = Tip {
                    text: it.name.clone(),
                    key: None,
                };
                shape.tooltip(tip.build())
            } else {
                // The weight changes nothing about the place: all are as wide.
                let spec = TextSpec {
                    weight: 500.,
                    ..text::STATUS
                };
                shape
                    .text(spec)
                    .text_color(ink)
                    .whitespace_nowrap()
                    .child(it.name.clone())
            };
            reporter.attach(shape, Part::Field(field, Spot::Option(it.id)))
        };
        let count = data.options.len().max(1);
        let columns = match data.arrangement {
            Arrangement::Lines(columns) => columns.max(1),
            _ => count,
        };
        let lines = data.options.chunks(columns).map(|line| {
            let empty = columns - line.len();
            div()
                .flex()
                .gap(space::HAIR)
                .children(line.iter().map(entry))
                .children((0..empty).map(|_| div().flex_1()))
        });
        let group = div()
            .id(("choice", field))
            .role(Role::RadioGroup)
            .aria_label(data.name.clone())
            .relative()
            .flex()
            .flex_col()
            .p(px(3.))
            .gap(space::HAIR)
            .rounded(radius::CORNER)
            .bg(colours.control)
            .children(lines)
            .children(ring(data.editing, radius::CORNER, colours.accent_over));
        if !pictures || signs.is_some() {
            return group.flex_1().into_any_element();
        }
        let chosen = data.options.iter().find(|it| Some(it.id) == data.chosen);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .child(group.flex_none().w(px(274.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .children(chosen.map(|it| it.name.clone())),
            )
            .into_any_element()
    }
}

/// A long list in a window of a few lines.
#[derive(IntoElement)]
pub struct Reel {
    data: ChoiceData,
    lines: usize,
    handle: ScrollHandle,
    reporter: Reporter,
}

impl Reel {
    /// Shows `lines` of the options at a time. Where it is scrolled to is up to
    /// whoever keeps `handle`.
    pub fn new(data: ChoiceData, lines: usize, handle: &ScrollHandle, reporter: &Reporter) -> Self {
        Self {
            data,
            lines,
            handle: handle.clone(),
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for Reel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let Self {
            data,
            lines,
            handle,
            reporter,
        } = self;
        let field = data.id;
        let entries = data.options.iter().map(|it| {
            let pick = data.pick(it);
            let ink = match pick {
                Pick::Chosen => colours.on_chosen,
                Pick::Wanted => colours.error_soft,
                Pick::Asleep => colours.outline,
                Pick::No => colours.ink,
            };
            let shape = option(field, it, pick)
                .flex_none()
                .h(REEL_LINE)
                .px(space::ITEM)
                .text(text::TEXT)
                .text_color(ink)
                .child(div().flex_1().min_w_0().truncate().child(it.name.clone()));
            let shape = match pick {
                Pick::Chosen => {
                    shape
                        .bg(colours.chosen)
                        .child(sign(Sign::Check, size::SIGN_SMALL, ink))
                }
                Pick::Wanted => shape.border_2().border_color(colours.error),
                _ => shape.hover(|style| style.bg(colours.control_over)),
            };
            reporter.attach(shape, Part::Field(field, Spot::Option(it.id)))
        });
        let content = div()
            .flex()
            .flex_col()
            .py(REEL_EDGE)
            .px(px(3.))
            .children(entries);
        div()
            .id(("reel", field))
            .role(Role::ListBox)
            .aria_label(data.name.clone())
            .relative()
            .flex()
            .flex_1()
            .my(px(3.))
            .h(REEL_LINE * lines as f32 + REEL_EDGE * 2.)
            .rounded(radius::CORNER)
            .bg(colours.control)
            .child(ScrollArea::new("lines", &handle, content))
            .children(ring(data.editing, radius::CORNER, colours.accent_over))
    }
}
