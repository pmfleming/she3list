//! A card that comes up by itself: who, when, what, and at most two buttons.
//!
//! Where cards stand, how long they stay and which one has the keyboard belongs to
//! the panel for notifications.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use crate::button::{Button, ButtonData, Place};
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::Icon;
use crate::ring::Ring;
use crate::row::tone_colour;
use crate::seam::{Id, Part, Reporter};
use crate::status::Tone;
use crate::theme::{TextStyled as _, mix, palette};
use crate::tokens::{self, Hue, TextSpec, radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Toast>];

/// The data of a toast.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastData {
    /// Reported as [`Part::Row`].
    pub id: Id,
    /// What stands for the sender.
    pub icon: Icon,
    /// The colour of its tile.
    pub hue: Hue,
    /// Who it is from.
    pub name: SharedString,
    /// How old it is.
    pub age: SharedString,
    /// What it says; two lines at most.
    pub text: SharedString,
    /// How it sounds; [`Tone::Warn`] also colours the edge.
    pub tone: Tone,
    /// Its buttons.
    pub buttons: Vec<ButtonData>,
    /// The share of its time that is left, 0 to 1. Nothing for one that stays.
    pub share: Option<f32>,
    /// The keyboard is on it.
    pub marked: bool,
}

/// A card that comes up by itself: who, when, what, and at most two buttons. Draws a
/// [`ToastData`].
#[derive(IntoElement)]
pub struct Toast {
    data: ToastData,
    reporter: Reporter,
}

impl Toast {
    /// A toast.
    pub fn new(data: ToastData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Toast {
    type Data = ToastData;
    const PURPOSE: &'static str =
        "A card that comes up by itself: who, when, what, and at most two buttons.";
    const SCENES: &'static [&'static str] = &["toasts"];

    fn describe(data: &ToastData) -> Described {
        let kind = Kind::Message {
            name: data.name.clone(),
            text: data.text.clone(),
            tone: data.tone,
        };
        Described::new(kind)
            .is(State::Marked, data.marked)
            .reports(Reports::Press(Part::Row(data.id)))
    }
}

impl RenderOnce for Toast {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let ground = if data.marked {
            colours.chosen
        } else {
            colours.card
        };
        let edge = match () {
            () if data.tone == Tone::Warn => colours.warn,
            () if data.marked => colours.accent,
            () => colours.control_over,
        };
        let name = TextSpec {
            size: px(15.),
            ..text::ROW_LIVE
        };
        let tile = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(56.))
            .rounded(radius::CORNER)
            .bg(mix(data.hue.rgba(), tokens::mix::HUE_ROW, colours.view))
            .child(data.icon.draw(size::ROW_ART, colours.ink));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::ITEM)
                    .child(div().text(name).min_w_0().truncate().child(data.name))
                    .child(
                        div()
                            .flex_none()
                            .text(text::HINT)
                            .text_color(colours.ink_soft)
                            .child(data.age),
                    ),
            )
            .child(
                div()
                    .text(text::TEXT)
                    .text_color(tone_colour(data.tone, colours))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(data.text),
            );
        let share = data.share;
        let last = data.buttons.len().saturating_sub(1);
        let buttons = data.buttons.into_iter().enumerate().map(|(at, button)| {
            let button = Button::new(button, Place::Seat, &reporter).width(size::SEAT_HEIGHT);
            // The time runs around the button that sends it away.
            let ring = share.filter(|_| at == last).map(|share| {
                div().absolute().inset_0().child(Ring::new(
                    Some(share),
                    size::SEAT_HEIGHT,
                    px(2.5),
                    colours.accent,
                ))
            });
            div().relative().child(button).children(ring)
        });
        let buttons: Vec<_> = buttons.collect();
        let shape = div()
            .id(("toast", data.id))
            .debug_selector(|| format!("toast-{}", data.id))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(px(390.))
            .h(px(86.))
            .pl(px(16.))
            .pr(space::GAP)
            .gap(px(14.))
            .rounded(radius::CORNER)
            .border_1()
            .border_color(edge)
            .bg(ground)
            .children(data.marked.then(|| {
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(31.))
                    .w(size::MARKER_WIDTH)
                    .h(px(24.))
                    .rounded_full()
                    .bg(colours.accent_over)
            }))
            .child(tile)
            .child(words)
            .child(div().flex().flex_none().gap(space::TIGHT).children(buttons));
        said.put_on(shape, Some(&reporter))
    }
}
