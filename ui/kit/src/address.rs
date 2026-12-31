//! A network address with the length of its prefix, and its bits under it.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, space, text};

/// How high the box with the five parts is; the bits come under it.
pub const BAND: Pixels = px(40.);

/// The data of an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// The four numbers and the length. Empty while nothing is typed.
    pub parts: [SharedString; 5],
    /// How many bits belong to the network.
    pub network: u32,
    /// The part that is typed into, while it is being edited.
    pub held: Option<usize>,
    /// A part that is empty or too high.
    pub wrong: Option<usize>,
}

/// Draws an [`AddressData`].
#[derive(IntoElement)]
pub struct Address {
    data: AddressData,
    reporter: Reporter,
}

impl Address {
    /// An address.
    pub fn new(data: AddressData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for Address {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let Self { data, reporter } = self;
        let id = data.id;
        let whole: String = (data.parts.iter().zip(["", ".", ".", ".", "/"]))
            .flat_map(|(part, before)| [before, part.as_ref()])
            .collect();
        let mut line = Vec::new();
        for (at, part) in data.parts.iter().enumerate() {
            if at > 0 {
                let between = if at == 4 { "/" } else { "." };
                let dot = div().flex_none().w(px(4.7)).text_color(colours.ink_faint);
                line.push(dot.child(between).into_any_element());
            }
            let shape = div()
                .id(("part", at))
                .debug_selector(|| format!("part-{id}-{at}"))
                .flex()
                .h(px(32.))
                .items_center()
                .justify_center()
                .rounded_full()
                .text_color(if data.wrong == Some(at) {
                    colours.error
                } else {
                    colours.ink
                })
                .child(part.clone());
            // The prefix is shorter than a byte and takes what is left.
            let shape = if at == 4 {
                shape.flex_1()
            } else {
                shape.flex_none().w(px(72.))
            };
            let shape = if data.held == Some(at) {
                shape.bg(colours.chosen)
            } else {
                shape
            };
            let spot = Spot::Part(at as u32);
            line.push(
                reporter
                    .attach(shape, Part::Field(id, spot))
                    .into_any_element(),
            );
        }
        let ring = data.held.map(|_| {
            let colour = if data.wrong.is_some() {
                colours.error
            } else {
                colours.accent_over
            };
            div()
                .absolute()
                .inset(-size::RING)
                .rounded(radius::CORNER)
                .border_2()
                .border_color(colour)
        });
        let bits =
            (0..4u32).map(|byte| {
                div()
                    .flex()
                    .flex_1()
                    .gap(space::HAIR)
                    .children((0..8u32).map(|bit| {
                        div().flex_1().h(px(4.)).rounded_full().bg(
                            if byte * 8 + bit < data.network {
                                colours.accent
                            } else {
                                colours.control_over
                            },
                        )
                    }))
            });
        div()
            .id(("address", id))
            .debug_selector(|| format!("shows-{id}-{whole}"))
            .role(Role::Group)
            .aria_label(data.name)
            .aria_value(whole)
            .flex()
            .flex_col()
            .flex_1()
            .h(px(52.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .h(BAND)
                    .px(space::HAIR)
                    .rounded(radius::CORNER)
                    .bg(colours.control)
                    .text(text::TEXT)
                    .children(line)
                    .children(ring),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .mt(px(4.))
                    .ml(px(14.))
                    .w(px(288.))
                    .gap(px(5.))
                    .children(bits)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(-3.))
                            .h(px(12.))
                            .child(reporter.track(id, false)),
                    ),
            )
    }
}
