//! Buttons, in the four places the design has for them.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::chip::Chip;
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::{Sign, sign};
use crate::reason::Reason;
use crate::row::tone_colour;
use crate::seam::{Id, Part, Reporter};
use crate::status::Tone;
use crate::theme::{TextStyled as _, palette};
use crate::tip::Tip;
use crate::tokens::{radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Button>];

/// Where the button stands, which decides its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// The one main button of a page. Pressed by Enter.
    Main,
    /// The line of secondary buttons under it.
    #[default]
    Seat,
    /// On the chosen row of the list.
    Row,
    /// Beside the search, such as the settings.
    Head,
    /// Inside the search box.
    Search,
    /// On the shelf under the cards of a page.
    Shelf,
    /// Beside the pictures of what is picked.
    Pick,
    /// Inside a field or a line, without a ground of its own.
    Flat,
    /// The way out of a question.
    Cancel,
    /// What a question is about.
    Act,
}

/// The data of a button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonData {
    /// Reported as [`Part::Command`].
    pub id: Id,
    /// Its sign.
    pub sign: Sign,
    /// What it does, for the tooltip and for assistive technology.
    pub name: SharedString,
    /// The key that presses it.
    pub key: Option<SharedString>,
    /// Why it cannot be used now. It still reports presses.
    pub asleep: Option<Reason>,
    /// Whether it is held down, for a button that stays down.
    pub on: Option<bool>,
    /// It removes something.
    pub danger: bool,
    /// It is working on the last press.
    pub busy: bool,
    /// Colours its sign: something is on its way, or old.
    pub tone: Tone,
}

impl ButtonData {
    /// A button that is ready.
    pub fn new(id: Id, sign: Sign, name: impl Into<SharedString>) -> Self {
        Self {
            id,
            sign,
            name: name.into(),
            key: None,
            asleep: None,
            on: None,
            danger: false,
            busy: false,
            tone: Tone::Plain,
        }
    }

    /// Shows the key that presses it.
    #[must_use]
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// The key with all that is held, for a place where it stands by itself.
fn whole_key(key: SharedString) -> SharedString {
    match key.as_ref() {
        "↵" => "Enter".into(),
        letter if letter.chars().count() == 1 => format!("Alt {letter}").into(),
        _ => key,
    }
}

/// Does something when it is pressed. Draws a [`ButtonData`].
#[derive(IntoElement)]
pub struct Button {
    data: ButtonData,
    place: Place,
    lit: bool,
    enter: bool,
    accent: bool,
    width: Option<Pixels>,
    reporter: Reporter,
}

impl Button {
    /// A button in its place.
    pub fn new(data: ButtonData, place: Place, reporter: &Reporter) -> Self {
        Self {
            data,
            place,
            lit: false,
            enter: false,
            accent: false,
            width: None,
            reporter: reporter.clone(),
        }
    }

    /// Lights the key, see [`Chip::lit`].
    #[must_use]
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    /// Enter presses it now; its lower corner says so.
    #[must_use]
    pub fn enter(mut self, enter: bool) -> Self {
        self.enter = enter;
        self
    }

    /// It stands out among its neighbours.
    #[must_use]
    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    /// Another width than that of its place.
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
}

impl Component for Button {
    type Data = ButtonData;
    const PURPOSE: &'static str = "Does something when it is pressed.";
    const SCENES: &'static [&'static str] = &["buttons"];

    fn describe(data: &ButtonData) -> Described {
        let kind = Kind::Button {
            name: data.name.clone(),
            on: data.on,
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Busy, data.busy)
            .is(State::Danger, data.danger)
            .reports(Reports::Press(Part::Command(data.id)))
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let Self {
            data,
            place,
            lit,
            enter,
            accent,
            width,
            reporter,
        } = self;
        let asleep = data.asleep.is_some();
        let on = data.on == Some(true);
        let clear = gpui::rgba(0);

        let (ground, over, ink) = match place {
            _ if asleep && matches!(place, Place::Main | Place::Act) => {
                (colours.control, colours.control, colours.ink_faint)
            }
            _ if asleep => (clear, clear, colours.outline),
            _ if on => (colours.chosen, colours.chosen, colours.on_chosen),
            _ if accent => (colours.accent, colours.accent_over, colours.on_accent),
            Place::Main | Place::Act if data.danger => {
                (colours.error, colours.error_soft, colours.on_error)
            }
            Place::Main | Place::Act => (colours.accent, colours.accent_over, colours.on_accent),
            Place::Row => (colours.veil_row, colours.veil_row_over, colours.on_chosen),
            Place::Search => (clear, colours.control_over, colours.ink_strong),
            Place::Flat => (clear, colours.veil, colours.ink_soft),
            _ if data.danger => (colours.control, colours.control_over, colours.error_soft),
            _ => (colours.control, colours.control_over, colours.ink),
        };
        let glyph = match place {
            Place::Cancel | Place::Act => px(28.),
            Place::Main => size::SIGN_PRIMARY,
            Place::Search => px(22.),
            Place::Flat => size::SIGN,
            _ => size::SIGN_BUTTON,
        };

        let name = if place == Place::Main {
            "main"
        } else {
            "button"
        };
        let tip = Tip {
            text: match &data.asleep {
                Some(why) => why.text().clone(),
                None => data.name.clone(),
            },
            key: data.key.clone().filter(|_| !asleep).map(whole_key),
        };
        let shape = div()
            .id((name, data.id))
            .debug_selector(|| format!("button-{}", data.id))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(space::TIGHT)
            .rounded(radius::CORNER)
            .bg(ground)
            .hover(|style| style.bg(over))
            .active(|style| style.rounded(radius::PRESSED));
        let shape = match place {
            Place::Main => shape
                .w(size::PRIMARY_WIDTH)
                .h(size::PRIMARY_HEIGHT)
                .rounded_full()
                .gap(px(9.)),
            Place::Seat => shape
                .min_w(size::SEAT_WIDTH)
                .h(size::SEAT_HEIGHT)
                .px(px(4.)),
            Place::Shelf => shape.min_w(px(64.)).h(size::SEAT_HEIGHT).px(px(9.)),
            Place::Pick => shape.w(px(92.)).h(size::SEAT_HEIGHT).gap(space::ITEM),
            Place::Flat => shape.h(size::SWITCH_HEIGHT).px(space::ITEM).gap(px(7.)),
            Place::Cancel => shape
                .w(size::PRIMARY_WIDTH)
                .h(size::PRIMARY_HEIGHT)
                .gap(px(9.)),
            Place::Act => shape.w(px(140.)).h(size::PRIMARY_HEIGHT).gap(px(9.)),
            Place::Row => shape
                .min_w(size::ROW_ACTION_WIDTH)
                .h(size::ROW_ACTION_HEIGHT)
                .px(px(5.)),
            Place::Head => shape
                .h(size::SEARCH)
                .pl(px(11.))
                .pr(px(9.))
                .gap(space::SMALL),
            Place::Search => shape.h(px(36.)).px(px(7.)).gap(px(5.)),
        };
        let shape = match width {
            Some(width) => shape.w(width),
            None => shape,
        };
        let framed = matches!(
            place,
            Place::Seat | Place::Shelf | Place::Pick | Place::Row | Place::Head
        );
        let shape = if asleep && framed {
            shape.border_1().border_color(colours.control)
        } else {
            shape
        };
        let shape = shape
            .child(if data.busy {
                crate::ring::turning(("busy", data.id), glyph - px(4.), ink)
            } else {
                let ink = match data.tone {
                    Tone::Plain => ink,
                    tone => tone_colour(tone, colours),
                };
                sign(data.sign, glyph, ink).into_any_element()
            })
            .children(data.key.map(|key| {
                let chip = Chip::new(key, ink).lit(lit && !asleep);
                div().opacity(if asleep { 0.55 } else { 1. }).child(chip)
            }))
            .children((enter && !asleep).then(|| {
                div()
                    .absolute()
                    .right(px(-7.))
                    .bottom(px(-8.))
                    .h(size::BADGE)
                    .min_w(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(colours.view)
                    .bg(colours.accent_over)
                    .text(text::CHIP)
                    .text_color(colours.on_accent)
                    .child(sign(Sign::Enter, px(12.), colours.on_accent))
            }))
            .tooltip(tip.build());
        said.put_on(shape, Some(&reporter))
    }
}
