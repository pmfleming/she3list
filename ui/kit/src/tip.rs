//! The tooltip: what a sign means, its key, or why it sleeps.

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

use crate::declare::{Component, Described, Kind};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, text};

/// A tooltip: what a sign means, its key, or why it sleeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tip {
    /// What the thing does, or why it cannot.
    pub text: SharedString,
    /// The key that does the same.
    pub key: Option<SharedString>,
}

impl Component for Tip {
    type Data = Self;
    const NAME: &'static str = "tip";
    const SCENES: &'static [&'static str] = &["colours"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: None,
            text: data.text.clone(),
        })
    }
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colours = palette(cx);
        div().p(px(4.)).child(
            div()
                .flex()
                .gap(px(9.))
                .px(px(12.))
                .py(px(6.))
                .rounded(radius::CORNER)
                .bg(colours.tip)
                .text(text::TIP)
                .text_color(colours.on_tip)
                .child(self.text.clone())
                .children(self.key.clone()),
        )
    }
}

impl Tip {
    /// For `StatefulInteractiveElement::tooltip`.
    pub fn build(self) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_, cx| cx.new(|_| self.clone()).into()
    }
}
