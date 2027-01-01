//! A question over a panel: a picture, one sentence, perhaps a few fields, and
//! two buttons.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba,
    SharedString, Styled as _, Window, canvas, div, px,
};

use crate::button::{Button, ButtonData, Place};
use crate::declare::{Component, Declared, Described, Kind};
use crate::icons::{Icon, Sign, sign};
use crate::ring::Ring;
use crate::seam::Reporter;
use crate::theme::{TextStyled as _, mix, palette};
use crate::tokens::{self, Hue, TextSpec, radius, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] =
    &[Declared::of::<Picture>, Declared::of::<Question>];

/// A part of the picture over a question, or in the middle of an empty page.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    /// A picture by itself.
    Plain(Icon),
    /// A picture on a tile in its hue.
    Tile(Icon, Hue),
    /// The same with a sign that nearly fills it, for the middle of an empty page.
    Large(Sign, Hue),
    /// The same in grey, for what does not answer.
    Dead(Icon),
    /// Only the outline of a tile, with a sign.
    Outline(Sign),
    /// The two beside it are linked.
    Link(Hue),
    /// The link between them is cut.
    Cut,
    /// The one before it goes into the one after it.
    Into,
    /// How many seconds are left, and which share of all, 0 to 1.
    Left(u32, f32),
    /// More of the same: `+2`.
    More(SharedString),
    /// A picture with words under it.
    Named(Icon, SharedString),
}

/// The picture over a question, or in the middle of an empty page. Draws the parts side
/// by side. `big` is for the middle of a page.
#[derive(IntoElement)]
pub struct Picture {
    /// The parts.
    pub pieces: Vec<Piece>,
    /// Larger, for a page that has nothing else.
    pub big: bool,
}

impl Component for Picture {
    type Data = Self;
    const PURPOSE: &'static str = "The picture over a question, or in the middle of an empty page.";
    const SCENES: &'static [&'static str] = &["questions", "stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Ornament)
    }
}

impl RenderOnce for Picture {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let alone = self.pieces.len() == 1 && self.big;
        let (side, inner) = if alone { (112., 64.) } else { (72., 44.) };
        let plain = if self.big { px(72.) } else { px(56.) };
        let tile = |ground| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(side))
                .rounded(radius::CORNER)
                .bg(ground)
        };
        // A countdown stands in the middle and has more room.
        let counts = self.pieces.iter().any(|it| matches!(it, Piece::Left(..)));
        // Pictures with words under them are larger, and so is what stands between them.
        let named = self.pieces.iter().any(|it| matches!(it, Piece::Named(..)));
        let pieces = self.pieces.into_iter().map(|piece| match piece {
            Piece::Plain(icon) => icon.draw(plain, colours.ink),
            Piece::Tile(icon, hue) => {
                let ground = mix(hue.rgba(), tokens::mix::HUE_HEAD, colours.view);
                let inner = match icon {
                    Icon::Sign(_) => px(28.),
                    _ => px(inner),
                };
                tile(ground)
                    .child(icon.draw(inner, colours.ink))
                    .into_any_element()
            }
            Piece::Large(name, hue) => tile(mix(hue.rgba(), tokens::mix::HUE_HEAD, colours.view))
                .child(sign(name, px(52.), colours.ink))
                .into_any_element(),
            Piece::Dead(icon) => tile(colours.control)
                .opacity(0.6)
                .child(icon.draw_grey(px(inner), colours.ink_faint))
                .into_any_element(),
            Piece::Outline(name) => tile(gpui::rgba(0))
                .border_2()
                .border_color(colours.outline)
                .child(sign(name, px(28.), colours.ink_faint))
                .into_any_element(),
            Piece::Link(hue) => dots(hue.rgba()).into_any_element(),
            Piece::Into if named => div()
                .mb(NAMED_LINE)
                .child(sign(Sign::Arrow, px(44.), colours.ink_soft))
                .into_any_element(),
            Piece::Into => sign(Sign::Arrow, px(24.), colours.ink_soft).into_any_element(),
            Piece::Cut => {
                let line = || {
                    div()
                        .w(px(26.))
                        .h(px(2.5))
                        .rounded_full()
                        .bg(colours.outline)
                };
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(1.))
                    .child(line())
                    .child(sign(Sign::Cross, size_of_cross(), colours.error))
                    .child(line())
                    .into_any_element()
            }
            Piece::Left(seconds, share) => Ring::new(Some(share), px(70.), px(6.), colours.warn)
                .middle(
                    div()
                        .text(TextSpec {
                            size: px(22.),
                            ..text::QUESTION
                        })
                        .child(seconds.to_string()),
                )
                .into_any_element(),
            Piece::More(words) => div()
                .text(text::ROW_LIVE)
                .text_color(colours.ink_soft)
                .child(words)
                .into_any_element(),
            Piece::Named(icon, words) => div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(NAMED_HIGH)
                        // A battery is narrow and stands in a square.
                        .child(icon.draw(
                            match icon {
                                Icon::Cell(_) => NAMED_HIGH,
                                _ => px(62.),
                            },
                            colours.ink,
                        )),
                )
                .child(
                    div()
                        .text(TextSpec {
                            size: px(13.),
                            line: NAMED_LINE,
                            ..text::ROW_LIVE
                        })
                        .text_color(colours.ink)
                        .child(words),
                )
                .into_any_element(),
        });
        said.put_plain(
            div()
                .flex()
                .items_center()
                .gap(px(match (counts, named) {
                    (true, _) => 18.,
                    (_, true) => 2.,
                    _ => 10.,
                }))
                .min_h(px(if counts { 76. } else { 72. }))
                .when(named, |all| all.pt(px(14.)).pb(px(12.)))
                .children(pieces.collect::<Vec<_>>()),
        )
    }
}

/// How high a picture with words under it is, and how high these are.
const NAMED_HIGH: gpui::Pixels = px(92.);
const NAMED_LINE: gpui::Pixels = px(18.);

fn size_of_cross() -> gpui::Pixels {
    px(28.)
}

/// A row of dots: a link that is being made.
fn dots(colour: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut x = bounds.left() + px(1.);
            while x < bounds.right() {
                let at = gpui::point(x, bounds.center().y - px(1.5));
                let dot = gpui::Bounds::new(at, gpui::size(px(3.), px(3.)));
                window.paint_quad(gpui::fill(dot, colour).corner_radii(px(1.5)));
                x += px(8.);
            }
        },
    )
    .flex_none()
    .w(px(84.))
    .h(px(30.))
}

/// The card of a question. Lay it over the panel with [`crate::frame::Frame::over`].
#[derive(IntoElement)]
pub struct Question {
    /// What it is about.
    pub picture: Vec<Piece>,
    /// What is asked.
    pub text: SharedString,
    /// The lines to fill in, as [`crate::field_row::FieldRow`].
    pub fields: Vec<AnyElement>,
    /// The way out.
    pub cancel: Option<ButtonData>,
    /// What is done.
    pub act: Option<ButtonData>,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl Component for Question {
    type Data = Self;
    const PURPOSE: &'static str = "The card of a question.";
    const SCENES: &'static [&'static str] = &["questions"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Question {
            text: data.text.clone(),
        })
    }
}

impl RenderOnce for Question {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let Self {
            picture,
            text: words,
            fields,
            cancel,
            act,
            lit,
            reporter,
        } = self;
        // A long sentence stays in the same place, only smaller.
        let (spec, width) = match words.chars().count() {
            0..=34 => (text::QUESTION, 100),
            35..=90 => (
                TextSpec {
                    size: px(14.),
                    line: px(17.),
                    ..text::QUESTION
                },
                100,
            ),
            _ => (
                TextSpec {
                    size: px(12.),
                    line: px(13.),
                    ..text::QUESTION
                },
                84,
            ),
        };
        let button = |data, place| Button::new(data, place, &reporter).lit(lit);
        let card = div()
            .id("question")
            .debug_selector(|| "question".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(420.))
            .rounded(radius::CORNER)
            .border_1()
            .border_color(colours.frame)
            .bg(colours.card)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .min_h(px(150.))
                    .pt(space::PAGE)
                    .px(space::PAGE)
                    .rounded_t(radius::CORNER - px(1.))
                    .bg(colours.view)
                    .child(Picture {
                        pieces: picture,
                        big: false,
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .h(px(52.))
                            .mt(px(10.))
                            .mb(px(14.))
                            .text(spec)
                            .stretch(width)
                            .text_center()
                            .child(div().min_w_0().line_clamp(4).child(words)),
                    ),
            )
            .children((!fields.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(space::TIGHT)
                    .px(space::PAGE)
                    .pt(px(14.))
                    .pb(space::HAIR)
                    .children(fields)
            }))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px(space::PAGE)
                    .pt(px(14.))
                    .pb(space::PAGE)
                    .child(match cancel {
                        Some(data) => button(data, Place::Cancel).into_any_element(),
                        None => div().into_any_element(),
                    })
                    .children(act.map(|data| button(data, Place::Act))),
            );
        said.put_on(card, None)
    }
}
