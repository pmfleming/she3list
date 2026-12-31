//! Small marks: the key that does something, and a count.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, Rgba, SharedString, Styled as _, Window, div,
    px,
};

use crate::icons::{Sign, sign};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{mix, size, text};

/// The key that presses the button it stands in, such as `Alt D`. A `↵` is drawn:
/// the font has none, and another font would look different on every machine.
#[derive(IntoElement)]
pub struct Chip {
    key: SharedString,
    ink: Rgba,
    lit: bool,
}

impl Chip {
    /// `ink` is the colour of the text it stands beside.
    pub fn new(key: impl Into<SharedString>, ink: Rgba) -> Self {
        Self {
            key: key.into(),
            ink,
            lit: false,
        }
    }

    /// Lit while the key would work right now, such as while Alt is held.
    #[must_use]
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let (ground, ink) = if self.lit && self.ink == colours.on_accent {
            // On a button that is all accent.
            (colours.on_accent, colours.accent_over)
        } else if self.lit {
            (colours.accent, colours.on_accent)
        } else {
            (self.ink.opacity(mix::CHIP), self.ink)
        };
        let (before, enter) = match self.key.strip_suffix('↵') {
            Some(before) => (before.trim_end().to_owned().into(), true),
            None => (self.key.clone(), false),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .h(size::CHIP)
            .min_w(size::CHIP)
            .px(px(5.))
            .rounded_full()
            .bg(ground)
            .text(text::CHIP)
            .text_color(ink)
            .whitespace_nowrap()
            .children((!before.is_empty()).then_some(before))
            .children(enter.then(|| sign(Sign::Enter, px(12.), ink)))
    }
}

/// A count or a short mark in a filled circle.
#[derive(IntoElement)]
pub struct Badge(pub SharedString);

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        div()
            .flex()
            .flex_none()
            .justify_center()
            .h(size::BADGE)
            .min_w(size::BADGE)
            .px(px(6.))
            .rounded_full()
            .bg(colours.accent)
            .text(text::BADGE)
            .text_color(colours.on_accent)
            .child(self.0)
    }
}
