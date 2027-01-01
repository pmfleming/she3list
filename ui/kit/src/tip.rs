//! The tooltip: what a sign means, its key, or why it sleeps.

use gpui::{
    AnyView, App, AppContext as _, Context, Div, IntoElement, ParentElement as _, Render,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::reason::Reason;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Tip>];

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
    const PURPOSE: &'static str = "A tooltip: what a sign means, its key, or why it sleeps.";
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
        let said = Self::said(self);
        let colours = palette(cx);
        said.put_plain(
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
            ),
        )
    }
}

/// What sleeps says why when the pointer rests on it.
pub(crate) fn says_why(shape: Stateful<Div>, why: Option<&Reason>) -> Stateful<Div> {
    let Some(why) = why else {
        return shape;
    };
    let tip = Tip {
        text: why.text().clone(),
        key: None,
    };
    shape.tooltip(tip.build())
}

impl Tip {
    /// For `StatefulInteractiveElement::tooltip`.
    pub fn build(self) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_, cx| cx.new(|_| self.clone()).into()
    }
}
