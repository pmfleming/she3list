//! The two lines at the top: the search over the list, and the name over a page.

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::button::{Button, ButtonData, Place};
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::{Icon, Sign, sign};
use crate::reason::Reason;
use crate::row::tone_colour;
use crate::seam::{Part, Reporter};
use crate::status::Tone;
use crate::switch::{Switch, SwitchData};
use crate::text_field::TextField;
use crate::theme::{TextStyled as _, measure, mix, palette};
use crate::tip::{Tip, says_why};
use crate::tokens::{self, Hue, TextSpec, radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[
    Declared::of::<ListHead>,
    Declared::of::<PageBody>,
    Declared::of::<PageHead>,
];

/// The line over the list: search, the switch of the panel, the settings.
#[derive(IntoElement)]
pub struct ListHead {
    /// The text of the search. Give it [`text::SEARCH`] as its style.
    pub search: Entity<TextField>,
    /// The search takes the keys.
    pub editing: bool,
    /// Why nothing can be searched for now. The box still reports presses.
    pub asleep: Option<Reason>,
    /// Buttons inside the search box, such as looking again.
    pub inside: Vec<ButtonData>,
    /// The switch for all of the panel.
    pub switch: Option<SwitchData>,
    /// Buttons at the right end, such as the settings.
    pub buttons: Vec<ButtonData>,
    /// The list is being looked through again: a line runs under the search.
    pub busy: bool,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl Component for ListHead {
    type Data = Self;
    const PURPOSE: &'static str =
        "The line over the list: search, the switch of the panel, the settings.";
    const SCENES: &'static [&'static str] = &["frame", "frame-lit", "frame-folded"];

    fn describe(data: &Self) -> Described {
        let search = Described::new(Kind::Search)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing)
            .reports(Reports::Press(Part::Search));
        Described::new(Kind::Holder)
            .is(State::Busy, data.busy)
            .with([search])
    }
}

impl RenderOnce for ListHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let Self {
            search,
            editing,
            asleep,
            inside,
            switch,
            buttons,
            busy,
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
            .pl(px(13.))
            .pr(px(5.))
            .gap(px(9.))
            .rounded_full()
            .bg(colours.control)
            .border_2()
            .border_color(if editing {
                colours.accent_over
            } else {
                colours.control
            })
            .child(sign(Sign::Search, size::SIGN, colours.ink_strong))
            .child(div().flex_1().min_w_0().child(search))
            .children(inside.into_iter().map(button(Place::Search)));
        let shape = says_why(shape, asleep.as_ref());
        let search = said.at(Part::Search).put_on(shape, Some(&reporter));
        said.put_plain(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(size::LIST_HEAD)
                .px(space::ROW_GAP)
                .gap(px(11.))
                .child(search)
                .children(switch.map(|data| Switch::new(data, &reporter)))
                .children(buttons.into_iter().map(button(Place::Head)))
                .children(busy.then(|| crate::page::busy(colours.accent))),
        )
    }
}

/// What stands for the thing a page is about.
#[derive(Debug, Clone, PartialEq)]
pub enum Tile {
    /// Its picture, on a ground of its hue.
    Icon(Icon, Hue),
    /// How many there are.
    Number(SharedString),
}

/// The name over a page, what it is doing, and what can be done with it.
#[derive(IntoElement)]
pub struct PageHead {
    /// What stands for the thing.
    pub tile: Tile,
    /// Its name.
    pub name: SharedString,
    /// Its state in a few words.
    pub state: Option<SharedString>,
    /// A light before its state, in the colour of this tone. Without a state there is none:
    /// nobody could say what it means.
    pub lamp: Option<Tone>,
    /// The main button.
    pub main: Option<ButtonData>,
    /// Whether Enter presses it now.
    pub enter: bool,
    /// The others.
    pub seats: Vec<ButtonData>,
    /// Whether a name that needs more than two lines of the usual size is cut and
    /// stands whole in a tip. Else its letters get smaller.
    pub brief: bool,
    /// Lights the keys.
    pub lit: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

/// The size, the width of the letters and the number of lines in which a name
/// stands whole in `room`: in one line if it can, then in two. The last way is
/// taken for a name that is longer still, and cut. The bool says that it is cut.
/// `brief` allows only the first two ways.
fn name_fits(
    name: &str,
    room: Pixels,
    brief: bool,
    window: &Window,
) -> (TextSpec, u32, usize, bool) {
    let spec = |size: f32, line: f32| TextSpec {
        size: px(size),
        line: px(line),
        weight: text::NAME.weight,
    };
    let ways = [
        (text::NAME, 106, 1),
        (text::NAME_LONG, 100, 2),
        (spec(15., 18.), 92, 2),
        (spec(14., 17.), 84, 2),
        (spec(13., 16.), 76, 2),
        (spec(12., 15.), 70, 2),
    ];
    let fits = |(spec, stretch, lines): &(TextSpec, u32, usize)| {
        // A line breaks between words, so two lines hold a little less than twice.
        let share = if *lines == 1 { 1. } else { 1.8 };
        measure(name, *spec, *stretch, window) <= room * share
    };
    let allowed = if brief { 2 } else { ways.len() };
    let found = ways.into_iter().take(allowed).find(fits);
    let (last, cut) = match brief {
        true => (ways[1], true),
        false => ((spec(12., 13.), 70, 3), false),
    };
    let (spec, stretch, lines) = found.unwrap_or(last);
    (spec, stretch, lines, cut && found.is_none())
}

impl Component for PageHead {
    type Data = Self;
    const PURPOSE: &'static str =
        "The name over a page, what it is doing, and what can be done with it.";
    const SCENES: &'static [&'static str] = &["frame", "frame-lit"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: Some(data.name.clone()),
            text: data.state.clone().unwrap_or_default(),
        })
    }
}

impl RenderOnce for PageHead {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let reporter = self.reporter;
        let lit = self.lit;
        let ground = Rgba {
            a: 1.,
            ..colours.view
        };
        // The panel is as narrow as a list: one large button over the others.
        let narrow = !crate::frame::has_room(window.viewport_size().width);
        let main_width = if narrow {
            px(124.)
        } else {
            size::PRIMARY_WIDTH
        };
        let sides = space::PAGE * 2. + size::HEAD_TILE + space::ROW_GAP * 2.;
        let main = self.main.as_ref().map_or(px(0.), |_| main_width);
        let whole = if narrow {
            window.viewport_size().width
        } else {
            window.viewport_size().width - size::LIST_WIDTH
        };
        let room = whole - sides - main;
        let (spec, stretch, lines, cut) = name_fits(&self.name, room, self.brief, window);
        let tip = Tip {
            text: self.name.clone(),
            key: None,
        };
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .mt(if lines == 1 { px(7.) } else { px(1.) })
            .child(
                div()
                    .id("page-name")
                    .when(cut, |name| name.tooltip(tip.build()))
                    .text(spec)
                    .stretch(stretch)
                    .debug_selector(|| "page-name".into())
                    .text_color(colours.ink)
                    .line_clamp(lines)
                    .text_ellipsis()
                    .child(self.name),
            )
            .children(self.state.map(|state| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text(text::STATUS)
                    .mt(px(1.))
                    .line_height(px(22.))
                    .text_color(colours.ink_soft)
                    .children(self.lamp.map(|tone| {
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .bg(match tone {
                                Tone::Plain => colours.ink_faint,
                                Tone::Error => colours.error,
                                tone => tone_colour(tone, colours),
                            })
                    }))
                    .child(div().min_w_0().truncate().child(state))
            }));
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .pb(if self.seats.is_empty() {
                    space::GAP
                } else {
                    px(0.)
                })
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
                                .map(|tile| match self.tile {
                                    Tile::Icon(icon, hue) => tile
                                        .bg(mix(hue.rgba(), tokens::mix::HUE_HEAD, ground))
                                        .child(match icon {
                                            Icon::Sign(_) => icon.draw(px(28.), colours.ink),
                                            _ => icon.draw(size::HEAD_ART, colours.ink),
                                        }),
                                    Tile::Number(number) => tile
                                        .bg(colours.chosen)
                                        .text(TextSpec {
                                            size: px(30.),
                                            line: px(36.),
                                            ..text::NAME
                                        })
                                        .text_color(colours.on_chosen)
                                        .child(number),
                                }),
                        )
                        .child(words)
                        .children((self.main).map(|main| {
                            Button::new(main, Place::Main, &reporter)
                                .lit(lit)
                                .enter(self.enter)
                                .width(main_width)
                        })),
                )
                .children((!self.seats.is_empty()).then(|| {
                    let seats = self.seats.into_iter();
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .h(size::SEATS)
                        // They stand beside the lower end of the tile.
                        .mt(px(-18.))
                        .px(space::PAGE)
                        .gap(space::TIGHT)
                        .children(
                            seats.map(|seat| Button::new(seat, Place::Seat, &reporter).lit(lit)),
                        )
                })),
        )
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

impl Component for PageBody {
    type Data = Self;
    const PURPOSE: &'static str = "What a page shows under its head: cards, one under the other.";
    const SCENES: &'static [&'static str] = &["frame", "stand-ins"];

    fn describe(_: &Self) -> Described {
        Described::new(Kind::Holder)
    }
}

impl RenderOnce for PageBody {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        said.put_plain(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pt(space::HAIR)
                .px(space::PAGE)
                .pb(space::GAP)
                .gap(space::GAP)
                .children(self.0),
        )
    }
}
