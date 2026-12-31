//! The status line: what just happened, what Enter does, which keys help.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};

use crate::theme::{TextStyled as _, mix, palette};
use crate::tokens::{self, radius, size, space, text};

/// How the line sounds. The same tones as `kit-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// Nothing special.
    #[default]
    Plain,
    /// It worked.
    Ok,
    /// It waits, or needs a second look.
    Warn,
    /// It failed.
    Error,
    /// It is still at work.
    Busy,
    /// Why something cannot be done.
    Why,
}

/// The data of a status line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusData {
    /// The sentence.
    pub text: SharedString,
    /// Its tone.
    pub tone: Tone,
    /// What Enter does now.
    pub enter: Option<SharedString>,
    /// Other keys and what they do.
    pub hints: Vec<(SharedString, SharedString)>,
    /// How much of a countdown is left, 0 to 1.
    pub left: Option<f32>,
}

/// Draws a [`StatusData`].
#[derive(IntoElement)]
pub struct Status {
    data: StatusData,
    rounded_right: bool,
}

impl Status {
    /// A status line.
    pub fn new(data: StatusData) -> Self {
        Self {
            data,
            rounded_right: false,
        }
    }

    /// Rounds the lower right corner too, when no page stands beside the list.
    /// GPUI clips to rectangles only, so the window's corner must be drawn here.
    #[must_use]
    pub fn rounded_right(mut self, rounded: bool) -> Self {
        self.rounded_right = rounded;
        self
    }
}

impl RenderOnce for Status {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let data = self.data;
        let opaque = Rgba {
            a: 1.,
            ..colours.view
        };
        let (ground, ink) = match data.tone {
            Tone::Error => (
                mix(colours.error, tokens::mix::BAR_ERROR, opaque),
                colours.error_soft,
            ),
            Tone::Warn => (
                mix(colours.warn, tokens::mix::BAR_WARN, opaque),
                colours.warn,
            ),
            Tone::Busy => (colours.card, colours.accent_over),
            Tone::Ok => (colours.card, colours.ok),
            Tone::Plain | Tone::Why => (colours.card, colours.ink_soft),
        };
        // One less than the window's corner: the line around it is outside.
        let corner = radius::CORNER - px(1.);
        let right = if self.rounded_right { corner } else { px(0.) };
        let key = |key: SharedString, does: SharedString, ink: Rgba, spec| {
            div()
                .flex()
                .flex_none()
                .gap(px(5.))
                .text(spec)
                .child(
                    div()
                        .text_color(colours.ink)
                        .font_weight(gpui::FontWeight(text::HINT_KEY.weight))
                        .child(key),
                )
                .child(div().text_color(ink).child(does))
        };
        div()
            .id("status")
            .debug_selector(|| "status".into())
            .role(Role::Status)
            .aria_label(data.text.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(size::BAND)
            .pl(space::PAGE)
            .pr(px(16.))
            .gap(space::ROW_GAP)
            .rounded_bl(corner)
            .rounded_br(right)
            .border_t_1()
            .border_color(colours.hairline)
            .bg(ground)
            .children(data.left.map(|left| {
                div()
                    .absolute()
                    .top(px(-1.))
                    .bottom_0()
                    .left_0()
                    .w(relative(left.clamp(0., 1.)))
                    .rounded_bl(corner)
                    .border_t_2()
                    .border_color(colours.warn)
                    .bg(colours.warn.opacity(tokens::mix::BAR_DRAIN))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text(text::STATUS)
                    .text_color(ink)
                    .child(data.text),
            )
            .children(
                (data.hints.into_iter())
                    .map(|(name, does)| key(name, does, colours.ink_faint, text::HINT)),
            )
            .children(
                data.enter
                    .map(|does| key("Enter".into(), does, colours.accent_over, text::STATUS)),
            )
    }
}
