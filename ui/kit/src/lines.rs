//! Lines of a page that cannot be set: something to read, a message, a note.

use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use crate::icons::{Sign, sign};
use crate::row::tone_colour;
use crate::status::Tone;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, space, text};

/// A name and what it is, to be read.
#[derive(IntoElement)]
pub struct ReadLine {
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// What it is.
    pub value: SharedString,
    /// How wide the name's place is, [`size::FIELD_NAME`] beside fields.
    pub name_width: Pixels,
    /// It stands among things that can be set, so a lock says that it cannot.
    pub locked: bool,
    /// Something at the right end, such as a button that copies it.
    pub end: Option<AnyElement>,
}

impl RenderOnce for ReadLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .min_h(size::FIELD)
            .gap(space::GAP)
            .text(text::TEXT)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(size::SEAT_MARK)
                    .child(sign(self.sign, size::SIGN, colours.ink_soft)),
            )
            .child(
                div()
                    .flex_none()
                    .w(self.name_width)
                    .truncate()
                    .child(self.name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(colours.ink_strong)
                    .child(self.value),
            )
            .children(
                self.locked
                    .then(|| sign(Sign::Lock, size::SIGN_SMALL, colours.ink_faint)),
            )
            .children(self.end)
    }
}

/// A message of the past.
#[derive(IntoElement)]
pub struct LogLine {
    /// What it is about.
    pub sign: Sign,
    /// How it sounds.
    pub tone: Tone,
    /// When it was.
    pub time: SharedString,
    /// What happened.
    pub text: SharedString,
}

impl RenderOnce for LogLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let ink = match self.tone {
            Tone::Error => colours.error,
            tone => tone_colour(tone, colours),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(size::SEAT_HEIGHT)
            .gap(space::GAP)
            .text(text::TEXT)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(size::SEAT_MARK)
                    .child(sign(self.sign, size::SIGN, ink)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(44.))
                    .text_color(colours.ink_soft)
                    .child(self.time),
            )
            .child(div().flex_1().min_w_0().truncate().child(self.text))
    }
}

/// The text of several lines, at rest. The editor for it comes with the first
/// panel that needs one.
#[derive(IntoElement)]
pub struct Note(pub SharedString);

impl RenderOnce for Note {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .my(px(3.))
            .min_h(px(62.))
            .px(px(17.))
            .py(px(11.))
            .rounded(radius::CORNER)
            .bg(palette(cx).control)
            .text(text::STATUS)
            .line_height(px(18.))
            .child(self.0)
    }
}
