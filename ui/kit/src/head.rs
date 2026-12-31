//! The two lines at the top: the search over the list, and the name over a page.

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Rgba, SharedString, Styled as _, Window, div, px,
};

use crate::button::{Button, ButtonData, Place};
use crate::icons::{Icon, Sign, sign};
use crate::row::tone_colour;
use crate::seam::{Part, Reporter};
use crate::status::Tone;
use crate::switch::{Switch, SwitchData};
use crate::text_field::TextField;
use crate::theme::{TextStyled as _, mix, palette};
use crate::tokens::{self, Hue, radius, size, space, text};

/// The line over the list: search, the switch of the panel, the settings.
#[derive(IntoElement)]
pub struct ListHead {
    /// The text of the search. Give it [`text::SEARCH`] as its style.
    pub search: Entity<TextField>,
    /// Whether typing goes there now.
    pub searching: bool,
    /// Buttons inside the search box, such as looking again.
    pub inside: Vec<ButtonData>,
    /// The switch for all of the panel.
    pub switch: Option<SwitchData>,
    /// Buttons at the right end, such as the settings.
    pub buttons: Vec<ButtonData>,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl RenderOnce for ListHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let Self {
            search,
            searching,
            inside,
            switch,
            buttons,
            lit,
            reporter,
        } = self;
        let button = |place| {
            let reporter = reporter.clone();
            move |data| Button::new(data, place, &reporter).lit(lit)
        };
        let shape = div()
            .id("search")
            .debug_selector(|| "search".into())
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(size::SEARCH)
            .pl(space::ROW_GAP)
            .pr(space::SMALL)
            .gap(px(9.))
            .rounded_full()
            .bg(colours.control)
            .border_2()
            .border_color(if searching {
                colours.accent
            } else {
                colours.control
            })
            .child(sign(Sign::Search, size::SIGN_BUTTON, colours.ink_strong))
            .child(div().flex_1().min_w_0().child(search))
            .children(inside.into_iter().map(button(Place::Search)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(size::LIST_HEAD)
            .px(space::ROW_GAP)
            .gap(px(10.))
            .child(reporter.attach(shape, Part::Search))
            .children(switch.map(|data| Switch::new(data, &reporter)))
            .children(buttons.into_iter().map(button(Place::Head)))
    }
}

/// The name over a page, what it is doing, and what can be done with it.
#[derive(IntoElement)]
pub struct PageHead {
    /// What stands for the thing.
    pub icon: Icon,
    /// The colour of its tile.
    pub hue: Hue,
    /// Its name.
    pub name: SharedString,
    /// Its state in a few words, with a dot in the colour of the tone.
    pub state: Option<(SharedString, Tone)>,
    /// The button that Enter presses.
    pub main: Option<ButtonData>,
    /// The others.
    pub seats: Vec<ButtonData>,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl RenderOnce for PageHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let reporter = self.reporter;
        let lit = self.lit;
        let ground = Rgba {
            a: 1.,
            ..colours.view
        };
        let long = self.name.chars().count() > 24;
        let spec = if long { text::NAME_LONG } else { text::NAME };
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .mt(space::ITEM)
            .child(
                div()
                    .text(spec)
                    .text_color(colours.ink)
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(self.name),
            )
            .children(self.state.map(|(state, tone)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text(text::STATUS)
                    .line_height(px(22.))
                    .text_color(colours.ink_soft)
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .bg(match tone {
                                Tone::Plain => colours.ink_faint,
                                tone => tone_colour(tone, colours),
                            }),
                    )
                    .child(div().min_w_0().truncate().child(state))
            }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                div()
                    .flex()
                    .px(space::PAGE)
                    .pt(space::ROW_GAP)
                    .gap(space::ROW_GAP)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(size::HEAD_TILE)
                            .rounded(radius::CORNER)
                            .bg(mix(self.hue.rgba(), tokens::mix::HUE_HEAD, ground))
                            .child(self.icon.draw(size::HEAD_ART, colours.ink)),
                    )
                    .child(words)
                    .children((self.main).map(|main| Button::new(main, Place::Main, &reporter))),
            )
            .children((!self.seats.is_empty()).then(|| {
                let seats = self.seats.into_iter();
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .h(size::SEATS)
                    .px(space::PAGE)
                    .gap(space::TIGHT)
                    .children(seats.map(|seat| Button::new(seat, Place::Seat, &reporter).lit(lit)))
            }))
    }
}

/// What a page shows under its head: cards, one under the other. Put it into a
/// [`crate::scroll::ScrollArea`].
#[derive(IntoElement, Default)]
pub struct PageBody(Vec<AnyElement>);

impl gpui::ParentElement for PageBody {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl RenderOnce for PageBody {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .pt(space::HAIR)
            .px(space::PAGE)
            .pb(space::GAP)
            .gap(space::GAP)
            .children(self.0)
    }
}
