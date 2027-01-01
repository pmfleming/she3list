//! A network address with the length of its prefix, and its bits under it.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};

use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Address>];

/// How high the box with the five parts is; the bits come under it.
pub const BAND: Pixels = px(40.);

/// The data of an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// The four numbers and the length. Empty while nothing is typed.
    pub parts: [SharedString; 5],
    /// How many bits belong to the network.
    pub network: u32,
    /// The part that has the keys, while it is being edited.
    pub editing: Option<usize>,
    /// The part that is empty or too high, if there is one.
    pub invalid: Option<usize>,
}

impl AddressData {
    /// All of it, as it is written.
    fn whole(&self) -> String {
        (self.parts.iter().zip(["", ".", ".", ".", "/"]))
            .flat_map(|(part, before)| [before, part.as_ref()])
            .collect()
    }
}

/// A network address with the length of its prefix, and its bits under it. Draws an
/// [`AddressData`].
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

impl Component for Address {
    type Data = AddressData;
    const PURPOSE: &'static str =
        "A network address with the length of its prefix, and its bits under it.";
    const SCENES: &'static [&'static str] = &["numbers"];

    fn describe(data: &AddressData) -> Described {
        let names = ["number 1", "number 2", "number 3", "number 4", "length"];
        let parts = (0..).zip(names).zip(&data.parts);
        let parts = parts.map(|((at, name), value)| {
            let kind = Kind::Number {
                name: format!("{}: {name}", data.name).into(),
                value: value.clone(),
            };
            Described::new(kind)
                .asleep(data.asleep.clone())
                .is(State::Editing, data.editing == Some(at))
                .is(State::Invalid, data.invalid == Some(at))
                .reports(Reports::Press(Part::Field(data.id, Spot::Part(at as u32))))
        });
        let kind = Kind::Address {
            name: data.name.clone(),
            value: data.whole().into(),
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing.is_some())
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with(parts)
            .with_line(data.id)
    }
}

impl RenderOnce for Address {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let id = data.id;
        let whole = data.whole();
        let mut line = Vec::new();
        for ((at, part), said) in data.parts.iter().enumerate().zip(said.parts()) {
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
                .text_color(if data.invalid == Some(at) {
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
            let shape = if data.editing == Some(at) {
                shape.bg(colours.chosen)
            } else {
                shape
            };
            line.push(said.put_on(shape, Some(&reporter)).into_any_element());
        }
        let ring = data.editing.map(|_| {
            let colour = if data.invalid.is_some() {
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
        let shape = div()
            .id(("address", id))
            .debug_selector(|| format!("shows-{id}-{whole}"))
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
                            .child(said.track(&reporter)),
                    ),
            );
        said.put_on(shape, Some(&reporter))
    }
}
