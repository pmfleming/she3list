//! A number between a minus and a plus.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::{Sign, sign};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{radius, size, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Stepper>];

/// The data of a stepper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepperData {
    /// The field it belongs to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// The number, or a word for it. Empty while nothing is typed.
    pub value: SharedString,
    /// What stands after the number.
    pub unit: SharedString,
    /// It cannot be saved as it is.
    pub invalid: bool,
    /// It is being typed.
    pub editing: bool,
    /// The next digit takes the place of the number, which is drawn as selected.
    pub fresh: bool,
}

/// A number between a minus and a plus. Draws a [`StepperData`].
#[derive(IntoElement)]
pub struct Stepper {
    data: StepperData,
    reporter: Reporter,
}

impl Stepper {
    /// A stepper.
    pub fn new(data: StepperData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl Component for Stepper {
    type Data = StepperData;
    const PURPOSE: &'static str = "A number between a minus and a plus.";
    const SCENES: &'static [&'static str] = &["numbers"];

    fn describe(data: &StepperData) -> Described {
        let step = |spot, name| {
            let kind = Kind::Button {
                name: format!("{}: {name}", data.name).into(),
                on: None,
            };
            Described::new(kind)
                .asleep(data.asleep.clone())
                .reports(Reports::Press(Part::Field(data.id, spot)))
        };
        let kind = Kind::Number {
            name: data.name.clone(),
            value: format!("{}{}", data.value, data.unit).into(),
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing)
            .is(State::Invalid, data.invalid)
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with([step(Spot::Less, "less"), step(Spot::More, "more")])
    }
}

impl RenderOnce for Stepper {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let Self { data, reporter } = self;
        let id = data.id;
        let step = |spot, icon, name: &'static str| {
            let shape = div()
                .id(name)
                .debug_selector(|| format!("{name}-{id}"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(40.))
                .h_full()
                .hover(|style| style.bg(colours.control_over))
                .child(sign(icon, size::SIGN, colours.ink_soft));
            let said = said.at(Part::Field(id, spot));
            said.put_on(shape, Some(&reporter))
        };
        let ring = match () {
            () if data.invalid && data.editing => Some(colours.error),
            () if data.editing => Some(colours.accent_over),
            () => None,
        };
        let selected = data.editing && data.fresh;
        let number = div()
            .font_weight(gpui::FontWeight(500.))
            .text_color(match () {
                () if data.invalid => colours.error,
                () if selected => colours.on_selection,
                () => colours.ink,
            })
            .child(data.value.clone());
        let number = if selected {
            number.bg(colours.selection)
        } else {
            number
        };
        let shape = div()
            .id(("stepper", id))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(size::FIELD_BOX)
            .rounded(radius::CORNER)
            .bg(colours.control)
            .child(step(Spot::Less, Sign::Minus, "Less").rounded_l(radius::CORNER))
            .child(
                div()
                    .debug_selector(|| format!("shows-{id}-{}{}", data.value, data.unit))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(84.))
                    .h(size::FIELD_BOX - px(5.))
                    .border_l_1()
                    .border_r_1()
                    .border_color(colours.view)
                    .text_color(colours.ink_soft)
                    .text(text::TEXT)
                    .whitespace_nowrap()
                    .child(number)
                    .child(data.unit),
            )
            .child(step(Spot::More, Sign::Plus, "More").rounded_r(radius::CORNER))
            .children(ring.map(|colour| {
                div()
                    .absolute()
                    .inset(-size::RING)
                    .rounded(radius::CORNER)
                    .border_2()
                    .border_color(colour)
            }));
        said.put_on(shape, Some(&reporter))
    }
}
