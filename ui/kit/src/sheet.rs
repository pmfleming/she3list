//! A sheet: a panel without a list, whose cards stand in columns.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{TextSpec, radius, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] =
    &[Declared::of::<Sheet>, Declared::of::<SheetCard>];

/// A card with a name.
#[derive(IntoElement)]
pub struct SheetCard {
    /// A short number before the name, as it is drawn.
    pub number: Option<SharedString>,
    /// What it is called.
    pub name: SharedString,
    /// What is in it, one under the other.
    pub content: Vec<AnyElement>,
    /// What it means, in small letters at the end.
    pub text: Option<SharedString>,
}

impl Component for SheetCard {
    type Data = Self;
    const PURPOSE: &'static str = "A card with a name.";
    const SCENES: &'static [&'static str] = &["state-sheet"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: Some(data.name.clone()),
            text: data.text.clone().unwrap_or_default(),
        })
    }
}

impl RenderOnce for SheetCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let large = TextSpec {
            size: px(15.),
            ..text::ROW_LIVE
        };
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(10.))
                .p(space::GAP)
                .px(space::PAGE)
                .rounded(radius::CORNER)
                .bg(colours.tile)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .children(self.number.map(|number| {
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(22.))
                                .rounded_full()
                                .bg(colours.chosen)
                                .text(text::BADGE)
                                .text_color(colours.on_chosen)
                                .child(number)
                        }))
                        .child(div().text(large).child(self.name)),
                )
                .children(self.content)
                .children(self.text.map(|words| self::said(words, cx))),
        )
    }
}

/// The small text of a card, for a card that has it above something.
pub fn said(words: SharedString, cx: &App) -> Div {
    let small = TextSpec {
        size: px(12.),
        line: px(16.),
        ..text::STATUS
    };
    let ink = palette(cx).ink_soft;
    div().text(small).text_color(ink).child(words)
}

/// A panel without a list: a name over columns of cards.
#[derive(IntoElement)]
pub struct Sheet {
    /// What it is called.
    pub name: SharedString,
    /// The columns, all as wide, each with its cards.
    pub columns: Vec<Vec<AnyElement>>,
}

impl Component for Sheet {
    type Data = Self;
    const PURPOSE: &'static str = "A panel without a list: a name over columns of cards.";
    const SCENES: &'static [&'static str] = &["state-sheet"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: None,
            text: data.name.clone(),
        })
    }
}

impl RenderOnce for Sheet {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let large = TextSpec {
            size: px(20.),
            ..text::QUESTION
        };
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(60.))
                        .px(px(20.))
                        .text(large)
                        .child(self.name),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .px(space::PAGE)
                        .gap(space::GAP)
                        .children(self.columns.into_iter().map(|cards| {
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(space::GAP)
                                .children(cards)
                        })),
                ),
        )
    }
}
