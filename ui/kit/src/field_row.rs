//! A line of a page: a sign, a name, and what can be set.

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, RenderOnce, Rgba, SharedString, Styled as _, Window,
    canvas, div, point, px,
};

use crate::icons::{Sign, sign};
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{motion, radius, size, space, text};

/// How a field stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldState {
    /// As it was saved.
    #[default]
    Rest,
    /// The marker of the keyboard is on it.
    Marked,
    /// It is being edited.
    Editing,
    /// Its value is not one that can be saved.
    Invalid,
    /// It is being saved.
    Saving,
    /// Saving it failed.
    Failed,
    /// It does not apply now.
    Absent,
}

/// How the value takes its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldShape {
    /// A box that fills the line, for text.
    #[default]
    Box,
    /// Plain text or a picture that fills the line.
    Bare,
    /// As wide as it needs, at the right end, for a switch or a number.
    End,
}

/// The data of a field, without its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldData {
    /// Reported as [`Part::Field`].
    pub id: Id,
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// How it stands.
    pub state: FieldState,
    /// See [`FieldShape`].
    pub shape: FieldShape,
}

/// Draws a [`FieldData`] around a value.
#[derive(IntoElement)]
pub struct FieldRow {
    data: FieldData,
    value: AnyElement,
    reporter: Reporter,
}

impl FieldRow {
    /// `value` is a [`crate::text_field::TextField`], a [`crate::switch::Switch`]
    /// or anything else that fits into the line.
    pub fn new(data: FieldData, value: impl IntoElement, reporter: &Reporter) -> Self {
        Self {
            data,
            value: value.into_any_element(),
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for FieldRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let FieldData {
            id,
            sign: name_sign,
            name,
            state,
            shape,
        } = self.data;
        let seat = match state {
            FieldState::Invalid => sign(Sign::Warn, size::SIGN, colours.error).into_any_element(),
            FieldState::Failed => sign(Sign::Failed, size::SIGN, colours.error).into_any_element(),
            FieldState::Saving => turning_ring(("saving", id), size::SIGN_SMALL, colours.accent),
            _ => sign(name_sign, size::SIGN, colours.ink_soft).into_any_element(),
        };
        let seat = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(size::SEAT_MARK)
            .child(seat)
            .children((state == FieldState::Absent).then(|| slash(colours.ink_soft)));
        let ring = match state {
            FieldState::Editing => Some(colours.accent),
            FieldState::Invalid | FieldState::Failed => Some(colours.error),
            _ => None,
        };
        let value = match shape {
            FieldShape::Box => div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .h(size::FIELD_BOX)
                .pl(px(16.))
                .pr(space::SMALL)
                .rounded(radius::CORNER)
                .bg(colours.control)
                .text(text::TEXT)
                .children(ring.map(|colour| {
                    // Around the box, so that the text does not move.
                    div()
                        .absolute()
                        .inset(-size::RING)
                        .rounded(radius::CORNER)
                        .border_2()
                        .border_color(colour)
                }))
                .child(self.value),
            FieldShape::Bare => div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .text(text::TEXT)
                .child(self.value),
            FieldShape::End => div().flex().flex_none().items_center().child(self.value),
        };
        let label = div().text(text::TEXT).text_color(colours.ink).truncate();
        let label = match shape {
            FieldShape::End => label.flex_1().min_w_0(),
            _ => label.flex_none().w(size::FIELD_NAME),
        };
        let line = div()
            .id(("field", id))
            .debug_selector(|| format!("field-{id}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .min_h(size::FIELD)
            .gap(space::GAP)
            .opacity(if state == FieldState::Absent {
                0.55
            } else {
                1.
            })
            .children((state == FieldState::Marked).then(|| {
                div()
                    .absolute()
                    .left(px(-13.))
                    .top((size::FIELD - size::MARKER_HEIGHT) / 2.)
                    .w(size::MARKER_WIDTH)
                    .h(size::MARKER_HEIGHT)
                    .rounded_full()
                    .bg(colours.accent_over)
            }))
            .child(seat)
            .child(label.child(name))
            .child(value);
        self.reporter.attach(line, Part::Field(id, Spot::Whole))
    }
}

/// The line through the sign of a field that does not apply.
fn slash(colour: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(bounds.bottom_left());
            path.line_to(bounds.top_right());
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .absolute()
    .left(px(4.))
    .top_0()
    .size(size::SIGN)
}

/// The ring that turns while something is on its way.
pub(crate) fn turning_ring(id: impl Into<ElementId>, size: Pixels, ink: Rgba) -> AnyElement {
    div()
        .flex_none()
        .size(size)
        .with_animation(
            id,
            Animation::new(motion::TURN).repeat().with_max_fps(30.),
            move |ring, turn| {
                ring.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            let radius = bounds.size.width / 2. - px(1.);
                            let mut path = PathBuilder::stroke(px(2.));
                            // Three quarters of a circle.
                            for step in 0..=36 {
                                let part = turn + step as f32 / 48.;
                                let (sin, cos) = (part * std::f32::consts::TAU).sin_cos();
                                let at = bounds.center() + point(radius * cos, radius * sin);
                                if step == 0 {
                                    path.move_to(at);
                                } else {
                                    path.line_to(at);
                                }
                            }
                            if let Ok(path) = path.build() {
                                window.paint_path(path, ink);
                            }
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

/// A card that holds the fields that belong together.
#[derive(IntoElement, Default)]
pub struct Card(Vec<AnyElement>);

impl gpui::ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .px(space::PAGE)
            .py(space::SMALL)
            .rounded(radius::CORNER)
            .bg(palette(cx).tile)
            .children(self.0)
    }
}
