//! The tooltip: what a sign means, its key, or why it sleeps.

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, text};

/// The words of a tooltip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tip {
    /// What the thing does, or why it cannot.
    pub text: SharedString,
    /// The key that does the same.
    pub key: Option<SharedString>,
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
                // A name that was cut stands here whole, in as many lines as it needs.
                .child(div().max_w(px(420.)).child(self.text.clone()))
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
