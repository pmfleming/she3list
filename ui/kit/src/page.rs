//! What a page or a list shows besides cards of fields: gauges, what is picked,
//! a shelf of buttons, and the shapes that stand for what is not there.

use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px, relative,
};

use crate::button::{Button, ButtonData, Place};
use crate::declare::{Component, Declared, Described, Kind};
use crate::field_row::Card;
use crate::icons::{Art, art};
use crate::question::{Picture, Piece};
use crate::ring::Ring;
use crate::row::wave;
use crate::seam::Reporter;
use crate::theme::{TextStyled as _, mix, palette};
use crate::tokens::{Hue, TextSpec, radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[
    Declared::of::<Gauges>,
    Declared::of::<Nothing>,
    Declared::of::<PageBones>,
    Declared::of::<PagePicture>,
    Declared::of::<Picked>,
    Declared::of::<Shelf>,
    Declared::of::<StandIn>,
];

/// How full something is, with its picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    /// The share of it that is full, 0 to 1. Nothing while nobody knows.
    pub share: Option<f32>,
    /// What it is.
    pub art: Art,
    /// The same in a few words, under the ring.
    pub value: SharedString,
    /// What it measures, if the picture does not say it.
    pub name: Option<SharedString>,
    /// The colour of the ring.
    pub hue: Hue,
}

/// How full several things are, side by side. A line of [`Gauge`]s.
#[derive(IntoElement)]
pub struct Gauges(pub Vec<Gauge>);

impl Component for Gauges {
    type Data = Self;
    const PURPOSE: &'static str = "How full several things are, side by side.";
    const SCENES: &'static [&'static str] = &["lines"];

    fn describe(data: &Self) -> Described {
        let gauges = data.0.iter().map(|gauge| {
            Described::new(Kind::Words {
                name: gauge.name.clone(),
                text: gauge.value.clone(),
            })
        });
        Described::new(Kind::Holder).with(gauges)
    }
}

impl RenderOnce for Gauges {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        // Those with a name are smaller, so that both words fit.
        let named = self.0.iter().any(|it| it.name.is_some());
        let (side, glyph) = if named { (84., 62.) } else { (96., 48.) };
        let stroke = if named { 6. } else { 8. };
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .justify_around()
                .px(px(if named { 0. } else { 28. }))
                .h(px(if named { 132. } else { 146. }))
                .pt(px(if named { 2. } else { 8. }))
                .children(self.0.into_iter().map(|it| {
                    let ink = match it.share {
                        Some(_) => colours.ink,
                        None => colours.ink_faint,
                    };
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            Ring::new(it.share, px(side), px(stroke), it.hue.rgba())
                                .middle(art(it.art, px(glyph))),
                        )
                        .child(
                            div()
                                .mt(px(if named { 0. } else { 8. }))
                                .text(TextSpec {
                                    size: px(if named { 18. } else { 20. }),
                                    ..text::QUESTION
                                })
                                .text_color(ink)
                                .child(it.value),
                        )
                        .children(it.name.map(|name| {
                            div()
                                .text(text::STATUS)
                                .text_color(colours.ink_soft)
                                .child(name)
                        }))
                })),
        )
    }
}

/// The things that are picked, and buttons to pick all or none. One thing without
/// buttons is a large picture in the middle.
#[derive(IntoElement)]
pub struct Picked {
    /// The first few of them.
    pub pieces: Vec<Piece>,
    /// The buttons at the right end.
    pub buttons: Vec<ButtonData>,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl Component for Picked {
    type Data = Self;
    const PURPOSE: &'static str = "The things that are picked, and buttons to pick all or none.";
    const SCENES: &'static [&'static str] = &["stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for Picked {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let (reporter, lit) = (self.reporter, self.lit);
        let big = self.pieces.len() == 1 && self.buttons.is_empty();
        let pictures = self.pieces.into_iter().map(|piece| Picture {
            pieces: vec![piece],
            big,
        });
        let line = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(146.))
            .px(space::HAIR)
            .gap(px(18.))
            .children(pictures);
        if self.buttons.is_empty() {
            return said.put_plain(line.justify_center());
        }
        said.put_plain(
            line.child(div().flex_1()).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::TIGHT)
                    .mr(px(-2.))
                    .children(
                        (self.buttons.into_iter())
                            .map(|data| Button::new(data, Place::Pick, &reporter).lit(lit)),
                    ),
            ),
        )
    }
}

/// Buttons at the right end under the cards of a page.
#[derive(IntoElement)]
pub struct Shelf {
    /// The buttons.
    pub buttons: Vec<ButtonData>,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl Component for Shelf {
    type Data = Self;
    const PURPOSE: &'static str = "Buttons at the right end under the cards of a page.";
    const SCENES: &'static [&'static str] = &["stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for Shelf {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let (reporter, lit) = (self.reporter, self.lit);
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .justify_end()
                .gap(space::TIGHT)
                .children(
                    (self.buttons.into_iter())
                        .map(|data| Button::new(data, Place::Shelf, &reporter).lit(lit)),
                ),
        )
    }
}

/// A page with nothing on it: a picture in the middle, perhaps words under it.
#[derive(IntoElement)]
pub struct Nothing {
    /// The picture.
    pub pieces: Vec<Piece>,
    /// What stands under it.
    pub text: Option<SharedString>,
}

impl Component for Nothing {
    type Data = Self;
    const PURPOSE: &'static str =
        "A page with nothing on it: a picture in the middle, perhaps words under it.";
    const SCENES: &'static [&'static str] = &["stand-ins"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: None,
            text: data.text.clone().unwrap_or_default(),
        })
    }
}

impl RenderOnce for Nothing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(20.))
                .child(Picture {
                    pieces: self.pieces,
                    big: true,
                })
                .children(self.text.map(|words| div().text(text::ROW).child(words))),
        )
    }
}

/// A picture that is all there is on a page: it has all the room under the head.
#[derive(IntoElement)]
pub struct PagePicture(pub AnyElement);

impl Component for PagePicture {
    type Data = Self;
    const PURPOSE: &'static str =
        "A picture that is all there is on a page: it has all the room under the head.";
    const SCENES: &'static [&'static str] = &["state-time-main"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for PagePicture {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        said.put_plain(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .pt(px(4.))
                .px(px(16.))
                .pb(space::GAP)
                .child(self.0),
        )
    }
}

/// What stands in for a list while there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stand {
    /// Nobody knows yet: grey shapes where rows will be.
    Bones(usize),
    /// There is nothing: empty places that fade out.
    Holes(usize),
}

/// What stands in for a list while there is none. Draws a [`Stand`].
#[derive(IntoElement)]
pub struct StandIn(pub Stand);

impl Component for StandIn {
    type Data = Self;
    const PURPOSE: &'static str = "What stands in for a list while there is none.";
    const SCENES: &'static [&'static str] = &["stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Ornament)
    }
}

impl RenderOnce for StandIn {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        const WIDTHS: [f32; 7] = [0.52, 0.64, 0.44, 0.58, 0.70, 0.48, 0.60];
        let colours = palette(cx);
        let count = match self.0 {
            Stand::Bones(count) | Stand::Holes(count) => count,
        };
        let rows = (0..count).map(|at| {
            let row = div()
                .flex()
                .flex_none()
                .items_center()
                .h(size::ROW)
                .px(space::ROW_GAP)
                .gap(space::ROW_GAP)
                .rounded(radius::CORNER)
                .bg(colours.row);
            let mark = div().flex_none().size(size::ROW_ART).rounded_full();
            match self.0 {
                Stand::Bones(_) => row.child(mark.bg(colours.control)).child(
                    div().flex_1().pr(px(48.)).child(
                        div()
                            .h(px(12.))
                            .w(relative(WIDTHS[at % WIDTHS.len()]))
                            .rounded_full()
                            .bg(colours.control),
                    ),
                ),
                Stand::Holes(_) => row.opacity((1. - 0.18 * at as f32).max(0.1)).child(
                    mark.border_1()
                        .border_dashed()
                        .border_color(colours.outline),
                ),
            }
        });
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .px(space::ROW_GAP)
                .gap(size::ROW_GAP)
                .children(rows),
        )
    }
}

/// The grey shape of a whole page.
#[derive(IntoElement)]
pub struct PageBones;

impl Component for PageBones {
    type Data = Self;
    const PURPOSE: &'static str = "The grey shape of a whole page.";
    const SCENES: &'static [&'static str] = &["stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Ornament)
    }
}

impl RenderOnce for PageBones {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let bone = |width: f32, height: f32| {
            div()
                .flex_none()
                .w(px(width))
                .h(px(height))
                .rounded(radius::CORNER)
                .bg(colours.control)
        };
        let line = |at: usize| {
            let value = if at == 0 {
                bone(74., 32.)
            } else {
                bone(370., 40.)
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(size::FIELD)
                .child(bone(20., 20.).mx(space::TIGHT))
                .child(bone([60., 84., 52., 70.][at], 10.).ml(space::GAP))
                .child(div().flex_1())
                .child(value.opacity(0.6))
        };
        let card = || Card::default().children((0..4).map(line));
        let seats = (0..5).map(|_| bone(56., 44.));
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .px(space::PAGE)
                        .pt(space::ROW_GAP)
                        .gap(space::ROW_GAP)
                        .child(bone(72., 72.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(bone(150., 16.).mt(space::ROW_GAP))
                                .child(bone(70., 10.).mt(px(12.))),
                        )
                        .child(bone(160., 48.)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .h(size::SEATS)
                        .mt(px(-14.))
                        .px(space::PAGE)
                        .gap(space::TIGHT)
                        .children(seats),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pt(space::HAIR)
                        .px(space::PAGE)
                        .gap(space::GAP)
                        .child(
                            div()
                                .flex_none()
                                .h(px(140.))
                                .rounded(radius::CORNER)
                                .bg(mix(colours.control, 0.5, colours.view)),
                        )
                        .child(card())
                        .child(card()),
                ),
        )
    }
}

/// The running line under the search while the list is being looked through.
pub(crate) fn busy(colour: gpui::Rgba) -> impl IntoElement {
    div()
        .absolute()
        .left(px(22.))
        .right(px(22.))
        .bottom(px(2.))
        .child(wave(0, colour))
}
