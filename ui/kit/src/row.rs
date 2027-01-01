//! A row of the list, and the heading over a group of rows.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, RenderOnce, Rgba,
    SharedString, Styled as _, Window, canvas, div, point, prelude::FluentBuilder as _, px,
    relative,
};

use crate::button::{Button, ButtonData, Place};
use crate::chart::{Mark, Pen, paint};
use crate::chip::{Badge, Chip};
use crate::declare::{Component, Described, Kind, Reports, State};
use crate::icons::{Art, Icon, Sign, art, sign};
use crate::seam::{Id, Part, Reporter};
use crate::status::Tone;
use crate::theme::{TextStyled as _, mix, palette};
use crate::tip::says_why;
use crate::tokens::{self, Hue, Palette, TextSpec, radius, size, space, text};

/// What stands at the right end of a row.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Fact {
    /// Nothing.
    #[default]
    None,
    /// A few words, in the colour of their tone.
    Text(SharedString, Tone),
    /// How full something is: the share of it, 0 to 1, and the same in words.
    Level(f32, SharedString),
    /// Something new, counted.
    Count(SharedString),
    /// A sign, in the colour of its tone.
    Sign(Sign, Tone),
    /// A sign and a few words, in the colour of their tone. Heavier unless plain.
    Told(Sign, SharedString, Tone),
    /// What time it is there, and what the weather is like.
    There(There),
    /// A few words, and after them a value that stands out or a key.
    Ends(Ends),
}

/// A right end of up to three parts, of which each can be empty.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ends {
    /// A few words.
    pub words: SharedString,
    /// They take its colour.
    pub tone: Tone,
    /// They only say what could be: fainter than a plain fact.
    pub faint: bool,
    /// What one looks for on this row, large.
    pub value: SharedString,
    /// The key that does with a thing what its row is about.
    pub key: SharedString,
}

/// A place in a list of places. The columns stand under each other in all rows.
#[derive(Debug, Clone, PartialEq)]
pub struct There {
    /// The sky and how warm it is. `None` for a place that has none.
    pub air: Option<(Art, SharedString)>,
    /// The colour of the number, if it says something.
    pub ink: Option<Rgba>,
    /// The time.
    pub time: SharedString,
    /// How many days it is ahead or behind, such as "+1".
    pub day: SharedString,
}

/// What a row does right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Work {
    /// It is busy and nobody knows for how long.
    Running,
    /// So much is done: the share of it, 0 to 1.
    Done(f32),
    /// The same share, but it does not go on now.
    Stands(f32),
}

/// The data of a row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowData {
    /// Reported as [`Part::Row`] and [`Part::Tick`].
    pub id: Id,
    /// What stands for the thing.
    pub icon: Icon,
    /// The colour of its tile.
    pub hue: Hue,
    /// Its name.
    pub name: SharedString,
    /// It is in use now, and its name is heavier.
    pub live: bool,
    /// It is out of reach, and fades.
    pub quiet: bool,
    /// It may not be used, and its picture fades more.
    pub blocked: bool,
    /// It is gone. It is only here because it is the chosen one: a broken ring is
    /// around its picture.
    pub gone: bool,
    /// Signs before the right end that say what else it is.
    pub marks: Vec<Sign>,
    /// A light at the corner of the tile.
    pub lamp: Option<Tone>,
    /// Whether it is picked, while several rows are being picked.
    pub tick: Option<bool>,
    /// The right end.
    pub fact: Fact,
    /// A line at the bottom.
    pub work: Option<Work>,
    /// What can be done on the row itself; seen on the chosen row only.
    pub buttons: Vec<ButtonData>,
    /// A few quiet words after its name that tell it from another one.
    pub note: SharedString,
    /// A dashed ring in its tile: something about it is not settled. The sign of a
    /// warning takes the colour too.
    pub ring: Option<Tone>,
    /// It is not in the list yet. Its tile is hollow, and is this button, which adds it. Of
    /// the button only its name and why it sleeps are seen.
    pub adds: Option<ButtonData>,
}

impl RowData {
    /// A plain row.
    pub fn new(id: Id, icon: impl Into<Icon>, hue: Hue, name: impl Into<SharedString>) -> Self {
        Self {
            id,
            icon: icon.into(),
            hue,
            name: name.into(),
            live: false,
            quiet: false,
            blocked: false,
            gone: false,
            marks: Vec::new(),
            lamp: None,
            tick: None,
            fact: Fact::None,
            work: None,
            buttons: Vec::new(),
            note: SharedString::default(),
            ring: None,
            adds: None,
        }
    }
}

pub(crate) fn tone_colour(tone: Tone, colours: &Palette) -> Rgba {
    match tone {
        Tone::Plain | Tone::Why => colours.ink_soft,
        Tone::Ok => colours.ok,
        Tone::Warn => colours.warn,
        Tone::Error => colours.error_soft,
        Tone::Busy => colours.accent_over,
    }
}

/// Whether a row is the chosen one, and where its page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chosen {
    /// Another row is chosen.
    #[default]
    No,
    /// Chosen; its page is folded away, so the arrow leads there.
    Closed,
    /// Chosen; its page is open beside the list.
    Open,
    /// Chosen, but the page beside the list is about something else, such as the
    /// settings.
    Aside,
}

/// A thing in the list. Draws a [`RowData`]. The fill of the chosen row is drawn by the list, which
/// lets it glide from row to row.
#[derive(IntoElement)]
pub struct Row {
    data: RowData,
    chosen: Chosen,
    marked: bool,
    ghost: bool,
    lit: bool,
    reporter: Reporter,
}

impl Row {
    /// A row.
    pub fn new(data: RowData, chosen: Chosen, reporter: &Reporter) -> Self {
        Self {
            data,
            chosen,
            marked: false,
            ghost: false,
            lit: false,
            reporter: reporter.clone(),
        }
    }

    /// The marker of the keyboard is on it.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// Only a shade of a row: everything is switched off, and nothing answers.
    #[must_use]
    pub fn ghost(mut self, ghost: bool) -> Self {
        self.ghost = ghost;
        self
    }

    /// Lights the keys of its buttons.
    #[must_use]
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }
}

impl Component for Row {
    type Data = Self;
    const PURPOSE: &'static str = "A thing in the list.";
    const SCENES: &'static [&'static str] = &["rows", "players", "picker"];

    fn describe(row: &Self) -> Described {
        let data = &row.data;
        let name = || match data.note.as_ref() {
            "" => data.name.clone(),
            note => format!("{}, {note}", data.name).into(),
        };
        // Nothing answers on a shade of a row.
        let reports = |part| match row.ghost {
            true => Reports::Nothing,
            false => Reports::Press(part),
        };
        let tick = data.tick.map(|picked| {
            let name = name();
            Described::new(Kind::Tick { name, picked }).reports(reports(Part::Tick(data.id)))
        });
        let adds = data.adds.as_ref().map(|adds| {
            let said = Button::describe(adds);
            match row.ghost {
                true => said.reports(Reports::Nothing),
                false => said,
            }
        });
        let kind = Kind::Row {
            name: name(),
            chosen: row.chosen != Chosen::No,
        };
        let busy = matches!(data.work, Some(Work::Running | Work::Done(_)));
        Described::new(kind)
            .is(State::Marked, row.marked)
            .is(State::Busy, busy)
            .is(State::Live, data.live)
            .is(State::Quiet, data.quiet)
            .is(State::Blocked, data.blocked)
            .is(State::Gone, data.gone)
            .reports(reports(Part::Row(data.id)))
            .with(tick)
            .with(adds)
    }
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let Self {
            data,
            chosen,
            marked,
            ghost,
            lit,
            reporter,
        } = self;
        let filled = matches!(chosen, Chosen::Open | Chosen::Closed);
        let id = data.id;
        let ground = Rgba {
            a: 1.,
            ..colours.card
        };
        let (share, under) = if filled {
            (tokens::mix::HUE_ROW_CHOSEN, colours.chosen)
        } else {
            (tokens::mix::HUE_ROW, ground)
        };
        // Signs beside a time are finer than the pictures of things.
        let side = match (&data.fact, data.icon) {
            (Fact::There(_), Icon::Sign(_)) => px(24.),
            _ => size::ROW_TILE_ART,
        };
        let tile = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .mx(px(-4.))
            .size(size::ROW_TILE)
            .rounded_full()
            .map(|tile| match &data.adds {
                None => tile.bg(mix(data.hue.rgba(), share, under)),
                Some(_) => tile.border(px(1.5)).border_color(if filled {
                    colours.accent_over
                } else {
                    colours.outline
                }),
            })
            .children(data.ring.map(|tone| {
                let ink = ring_colour(tone, colours);
                let ring = canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        let half = f32::from(bounds.size.width) / 2.;
                        let pen = Pen::dashes(2., (4., 4.), ink);
                        let ring = Mark::Circle((half, half), half - 1., pen);
                        paint(&[ring], bounds.origin, window, cx);
                    },
                );
                ring.absolute().size_full()
            }))
            .child(
                div()
                    .opacity(match (data.blocked, data.gone, data.quiet) {
                        (true, _, _) => 0.35,
                        (_, true, _) => 0.55,
                        (_, _, true) => 0.62,
                        _ => 1.,
                    })
                    .child(match (&data.adds, data.ring) {
                        (Some(_), _) => data.icon.draw(side, colours.ink_strong),
                        (_, Some(Tone::Warn)) => data.icon.draw(side, colours.warn),
                        _ => data.icon.draw(side, colours.ink),
                    }),
            )
            .children(data.gone.then(|| {
                div()
                    .absolute()
                    .inset(px(-3.))
                    .rounded_full()
                    .border_2()
                    .border_dashed()
                    .border_color(colours.warn)
            }))
            .children(data.lamp.map(|tone| {
                div()
                    .absolute()
                    .right(px(-4.))
                    .bottom(px(-4.))
                    .size(size::LAMP)
                    .rounded_full()
                    .border_3()
                    .border_color(if filled { colours.chosen } else { ground })
                    .bg(tone_colour(tone, colours))
            }))
            .children(data.tick.map(|picked| {
                let said = said.part(|it| matches!(it.kind, Kind::Tick { .. }));
                let shape = div()
                    .id(("tick", id))
                    .debug_selector(|| format!("tick-{id}"))
                    .absolute()
                    .left(px(-7.))
                    .top(px(-7.))
                    .size(size::TICK)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    // A picked one is cut out of what it lies on.
                    .border_color(match picked {
                        true if filled => colours.chosen,
                        true => ground,
                        false => colours.ink_faint,
                    })
                    .bg(if picked { colours.accent } else { ground })
                    .children(picked.then(|| sign(Sign::Check, px(14.), colours.on_accent)));
                said.put_on(shape, Some(&reporter))
            }));
        let tile = match data.adds {
            Some(_) => {
                let said = said.part(|it| matches!(it.kind, Kind::Button { .. }));
                let tile = tile
                    .id(("adds", id))
                    .debug_selector(|| format!("adds-{id}"))
                    .opacity(if said.asleep.is_some() { 0.45 } else { 1. });
                let tile = says_why(tile, said.asleep.as_ref());
                said.put_on(tile, Some(&reporter)).into_any_element()
            }
            None => tile.into_any_element(),
        };

        let ink = |tone| match tone {
            Tone::Plain if filled => colours.on_chosen,
            tone => tone_colour(tone, colours),
        };
        let words = |words: SharedString, tone| {
            div()
                .flex_none()
                .text(text::FACT)
                .text_color(ink(tone))
                .child(words)
        };
        let gap = match data.fact {
            Fact::There(_) => space::GAP,
            _ => space::ROW_GAP,
        };
        let fact = match data.fact {
            Fact::Ends(ends) => {
                let Ends {
                    words: said,
                    tone,
                    faint,
                    value,
                    key,
                } = ends;
                let said = (!said.is_empty()).then(|| {
                    let said = words(said, tone);
                    match (faint, filled) {
                        (true, false) => said.text_color(colours.ink_faint),
                        _ => said,
                    }
                });
                let large = TextSpec {
                    size: px(17.),
                    ..text::ROW_LIVE
                };
                let value = (!value.is_empty()).then(|| {
                    let value = div().flex_none().text(large).child(value);
                    value.text_color(colours.ink)
                });
                let key = (!key.is_empty()).then(|| Chip::new(key, colours.ink).lit(lit));
                let ends = div().flex().flex_none().items_center().gap(space::GAP);
                let ends = ends.children(said).children(value).children(key);
                Some(ends.into_any_element())
            }
            Fact::There(there) => Some(there.draw(colours).into_any_element()),
            _ if filled && !data.buttons.is_empty() => None,
            Fact::None => None,
            // That it is gone is why it looks as it does.
            Fact::Text(text, tone) if data.gone => Some(
                words(text, tone)
                    .text(text::TEXT)
                    .font_weight(gpui::FontWeight(620.))
                    .into_any_element(),
            ),
            Fact::Text(text, tone) => Some(words(text, tone).into_any_element()),
            Fact::Level(share, text) => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::ITEM)
                    .child(gauge(share, ink(Tone::Plain)))
                    .child(words(text, Tone::Plain))
                    .into_any_element(),
            ),
            Fact::Told(name, text, tone) => {
                let ink = match tone {
                    Tone::Plain => colours.ink_soft,
                    tone => tone_colour(tone, colours),
                };
                let words = words(text, tone).text(text::TEXT).text_color(ink);
                Some(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(space::SMALL)
                        .child(sign(name, size::SIGN_SMALL, ink))
                        .child(match tone {
                            Tone::Plain => words,
                            _ => words.font_weight(gpui::FontWeight(620.)),
                        })
                        .into_any_element(),
                )
            }
            Fact::Count(count) => Some(Badge(count).into_any_element()),
            Fact::Sign(name, tone) => {
                Some(sign(name, size::SIGN_SMALL, ink(tone)).into_any_element())
            }
        };
        // They answer, so a shade has none.
        let buttons = if filled && !ghost {
            data.buttons
        } else {
            Vec::new()
        };
        let buttons: Vec<_> = (buttons.into_iter())
            .map(|data| Button::new(data, Place::Row, &reporter).lit(lit))
            .collect();

        let shape = div()
            .id(("row", id))
            .debug_selector(|| format!("row-{id}"))
            .group("row")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(size::ROW)
            .pl(space::ROW_GAP)
            .pr(px(36.))
            .gap(gap)
            .rounded(radius::CORNER)
            .children((!filled).then(|| {
                let picked = mix(colours.chosen, tokens::mix::PICKED, colours.row);
                let fill = div().absolute().inset_0().rounded(radius::CORNER);
                if chosen == Chosen::Aside {
                    fill.debug_selector(|| format!("chosen-row-{id}"))
                        .border_2()
                        .border_color(colours.chosen)
                } else if data.tick == Some(true) {
                    fill.bg(picked)
                } else if ghost {
                    fill.bg(colours.row)
                } else {
                    fill.bg(colours.row)
                        .group_hover("row", |style| style.bg(colours.control))
                }
            }))
            .children(marked.then(|| {
                div()
                    .debug_selector(|| format!("marker-row-{id}"))
                    .absolute()
                    .left(px(5.))
                    .top((size::ROW - px(22.)) / 2.)
                    .w(size::MARKER_WIDTH)
                    .h(px(22.))
                    .rounded_full()
                    .bg(colours.accent_over)
            }))
            .child(tile)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .opacity(if data.quiet { 0.62 } else { 1. })
                    .text(if data.live { text::ROW_LIVE } else { text::ROW })
                    .text_color(if data.gone {
                        colours.ink_soft
                    } else if filled {
                        colours.on_chosen
                    } else {
                        colours.ink
                    })
                    .map(|line| {
                        if data.note.is_empty() {
                            return line.child(data.name);
                        }
                        let ink = if filled {
                            colours.on_chosen
                        } else {
                            colours.ink_soft
                        };
                        // The name goes first; what is left is for the note.
                        let name = div().flex_none().max_w_full().truncate();
                        let note = div().min_w_0().truncate().text(text::FACT);
                        line.flex()
                            .items_baseline()
                            .gap(space::ITEM)
                            .child(name.child(data.name))
                            .child(note.text_color(ink).child(data.note))
                    }),
            )
            .children((!data.marks.is_empty()).then(|| {
                let marks = data.marks.into_iter();
                let ink = if filled {
                    colours.on_chosen
                } else {
                    colours.ink
                };
                div()
                    .flex()
                    .flex_none()
                    .gap(space::SMALL)
                    .children(marks.map(|name| sign(name, px(22.), ink)))
            }))
            .children(fact)
            .children(
                (!buttons.is_empty())
                    .then(|| div().flex().flex_none().gap(space::TIGHT).children(buttons)),
            )
            .children(match chosen {
                Chosen::No | Chosen::Aside => None,
                Chosen::Open => Some(arrow(true, colours.accent_over).right(px(14.))),
                Chosen::Closed => Some(arrow(false, colours.accent_over).right(px(17.))),
            })
            .children(data.work.map(|work| {
                let line = div().absolute().left(px(24.)).right(px(24.)).bottom(px(5.));
                match work {
                    Work::Done(share) | Work::Stands(share) => line.bottom(px(7.)).child(
                        div()
                            .h(size::PROGRESS)
                            .rounded_full()
                            .bg(colours.track)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(share.clamp(0., 1.)))
                                    .bg(match work {
                                        Work::Stands(_) => colours.ink_faint,
                                        _ => colours.accent,
                                    }),
                            ),
                    ),
                    Work::Running => line.child(wave(id, colours.accent)),
                }
            }));
        let shape = if ghost { shape.opacity(0.4) } else { shape };
        said.put_on(shape, Some(&reporter))
    }
}

impl There {
    fn draw(self, colours: &Palette) -> impl IntoElement + use<> {
        let column = |width: f32| div().flex_none().w(px(width)).flex().justify_end();
        let warm = self.ink.unwrap_or(colours.ink);
        let air = self.air.map(|(sky, degrees)| {
            [
                column(26.).child(art(sky, px(26.))),
                column(40.).text_color(warm).child(degrees),
            ]
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .text(TextSpec {
                size: px(15.),
                ..text::ROW
            })
            .font_weight(gpui::FontWeight(400.))
            .text_color(colours.ink)
            .children(air.into_iter().flatten())
            .child(column(54.).text(text::ROW_LIVE).child(self.time))
            .child(
                div()
                    .flex_none()
                    .self_start()
                    .w(px(15.))
                    .pl(px(2.))
                    .text(TextSpec {
                        size: px(11.),
                        line: px(14.),
                        weight: 600.,
                    })
                    .text_color(colours.accent_over)
                    .child(self.day),
            )
    }
}

/// The colour of a dashed ring.
fn ring_colour(tone: Tone, colours: &Palette) -> Rgba {
    match tone {
        Tone::Plain | Tone::Why => colours.ink_faint,
        tone => tone_colour(tone, colours),
    }
}

/// The way to the page, or back from it. Finer than the signs of that name.
fn arrow(left: bool, colour: Rgba) -> gpui::Div {
    const REACH: f32 = 6.4;
    let line = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let tip = if left { -REACH } else { REACH };
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(bounds.center() + point(px(0.), px(-REACH)));
            path.line_to(bounds.center() + point(px(tip), px(0.)));
            path.line_to(bounds.center() + point(px(0.), px(REACH)));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    );
    div().absolute().size(px(14.)).child(line.size_full())
}

/// A small battery-shaped glyph.
fn gauge(share: f32, ink: Rgba) -> impl IntoElement + use<> {
    div()
        .w(px(22.))
        .h(px(10.))
        .p(px(1.))
        .rounded_full()
        .opacity(0.9)
        .border(px(1.5))
        .border_color(ink)
        .child(
            div()
                .h_full()
                .w(relative(share.clamp(0.12, 1.)))
                .rounded_full()
                .bg(ink),
        )
}

/// The line that runs while nobody knows how long it takes.
pub fn wave(id: Id, colour: Rgba) -> impl IntoElement {
    use gpui::{Animation, AnimationExt as _};
    const LENGTH: f32 = 24.;
    div().h(size::WAVE).with_animation(
        ("wave", id),
        Animation::new(tokens::motion::WAVE)
            .repeat()
            .with_max_fps(30.),
        move |line, turn| {
            line.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let (width, height) = (bounds.size.width, bounds.size.height);
                        let mid = bounds.left_center();
                        let mut path = PathBuilder::stroke(px(1.8));
                        let mut x = px(0.);
                        while x <= width {
                            let turns = f32::from(x) / LENGTH - turn;
                            let y = (turns * std::f32::consts::TAU).sin() * (height / 2. - px(1.));
                            let at = mid + point(x, y);
                            if x == px(0.) {
                                path.move_to(at);
                            } else {
                                path.line_to(at);
                            }
                            x += px(2.);
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, colour);
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}

/// The heading over a group of rows.
#[derive(IntoElement)]
pub struct Heading {
    /// What the group is called.
    pub name: SharedString,
    /// How many are in it.
    pub count: Option<SharedString>,
    /// More of them are being looked for.
    pub busy: bool,
}

impl Component for Heading {
    type Data = Self;
    const PURPOSE: &'static str = "The heading over a group of rows.";
    const SCENES: &'static [&'static str] = &["rows", "picker"];

    fn describe(data: &Self) -> Described {
        let name = match &data.count {
            Some(count) => format!("{}, {count}", data.name).into(),
            None => data.name.clone(),
        };
        let kind = Kind::Heading { name };
        Described::new(kind).is(State::Busy, data.busy)
    }
}

impl RenderOnce for Heading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let line = div()
            .id(self.name.clone())
            .flex()
            .flex_none()
            .items_center()
            .h(size::HEADING)
            .pl(space::ROW_GAP)
            .pr(space::GAP)
            .gap(space::ITEM)
            .text(text::HEADING)
            .text_color(if self.busy {
                colours.accent_over
            } else {
                colours.ink_soft
            })
            .child(self.name)
            .child(div().flex_1().h(px(1.)).bg(colours.hairline))
            .children(self.count);
        said.put_on(line, None)
    }
}

/// The shape of a row that may come. The first ones are the clearest.
pub(crate) fn bones(at: u8, colours: &Palette) -> impl IntoElement + use<> {
    let bone = || {
        div()
            .flex_none()
            .h(px(12.))
            .rounded_full()
            .bg(colours.control)
    };
    let share = [0.46, 0.34, 0.52][usize::from(at) % 3];
    div()
        .flex()
        .items_center()
        .w_full()
        .h(size::ROW)
        .pl(space::ROW_GAP)
        .pr(px(36.))
        .gap(space::GAP)
        .rounded(radius::CORNER)
        .bg(colours.row)
        .opacity((1. - f32::from(at) * 0.28).max(0.16))
        .child(bone().size(size::ROW_ART))
        .child(div().flex_1().child(bone().w(relative(share))))
        .child(bone().w(px(44.)))
}
