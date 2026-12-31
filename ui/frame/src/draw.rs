//! The engine's state as components.

use std::collections::HashSet;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, canvas, div, px,
};
use kit::address::{self, Address, AddressData};
use kit::button::{Button, ButtonData, Place as Seat};
use kit::chip::Chip;
use kit::choice::{Arrangement, Choice, ChoiceData, OptionData, Reel};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Marker, Trouble};
use kit::frame::Frame;
use kit::head::{ListHead, PageBody, PageHead};
use kit::lines::{ClockLine, KeysLine, KnownLine, LogLine, Note, ReadLine};
use kit::list::{Item, List, show_row};
use kit::page::{Gauges, Nothing, PageBones, PagePicture, Picked, Shelf, StandIn};
use kit::picture::Artwork;
use kit::question::{Piece, Question};
use kit::scroll::ScrollArea;
use kit::seam::{Part, Reporter, Spot, alt, hand, keys};
use kit::slider::{End, PAIR_BAND, Pair, PairData, Slider, SliderData};
use kit::status::{StatusData, Tone as KitTone, sentence_fits};
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Position, Switch, SwitchData};
use kit::tabs::{Mark, TabData, Tabs};
use kit::theme::palette;
use kit::tiles::{TileData, Tiles};
use kit::tokens::{FAMILY, TextSpec, size, space};

use kit_core::core::engine::Focus;
use kit_core::core::field::{self, Control, Field, Layout, Mark as Which, Value, Zone};
use kit_core::core::fit;
use kit_core::core::ids::CommandId;
use kit_core::core::say::{Source, Spoken, Tone, spoken};
use kit_core::core::view::{Chord, Command, Place, Role};
use kit_core::core::{ruler, text::Letter};
use kit_core::desk::words;

use crate::looks::{Block, FIELD_NAME, Line, ListLook, Looks, Placed, READ_NAME, Stands};
use crate::view::PanelView;

/// What stands over and under the body of a page, when its head has a line of buttons.
pub const AROUND_BODY: f32 = AROUND.0 + AROUND.1 + AROUND.2 + AROUND.3 + AROUND.4;
/// Its parts, in pixels: the line around the panel; the head, whose buttons begin 18 over
/// the end of its tile; the air over the cards and under them; the tabs; and what the design
/// leaves free over the tabs. The tokens are no numbers yet while constants are made, so a
/// test compares the two.
const AROUND: (f32, f32, f32, f32, f32) = (1. + 1., 14. + 72. - 18. + 54., 2. + 12., 52., 7.);

/// The words of a key on its chip: the letter alone for Alt, for its chip stands on
/// a button that Alt lights.
fn chip(chord: Chord) -> Option<SharedString> {
    let letter = |c: Letter| {
        let letter = char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER);
        letter.to_uppercase().to_string()
    };
    Some(match chord {
        Chord::Alt(c) => letter(c).into(),
        Chord::Enter => "↵".into(),
        Chord::AltEnter => "Alt ↵".into(),
        Chord::None => return None,
        chord => words::key(chord).into(),
    })
}

fn tone(tone: Tone) -> KitTone {
    match tone {
        Tone::Plain => KitTone::Plain,
        Tone::Ok => KitTone::Ok,
        Tone::Warn => KitTone::Warn,
        Tone::Err => KitTone::Error,
        Tone::Busy => KitTone::Busy,
        Tone::Why => KitTone::Why,
    }
}

impl<P: Looks> PanelView<P> {
    fn commands(&self) -> impl Iterator<Item = &Command> {
        self.engine.view().commands.iter()
    }

    fn words(&self, label: kit_core::core::ids::Label) -> SharedString {
        self.panel.text(label).into()
    }

    /// A command as a button.
    fn button(&self, command: &Command) -> ButtonData {
        let look = self.panel.command(command.id);
        let on = command.holding.map(|holding| holding.on).or(look.on);
        let name = match command.holding {
            Some(holding) if holding.on => holding.name_on.unwrap_or(command.name),
            _ => command.name,
        };
        ButtonData {
            id: command.id.0,
            sign: look.sign,
            name: self.words(name),
            key: match look.chip {
                // Its key stands somewhere else.
                Some("") => None,
                Some(chip) => Some(chip.into()),
                None => chip(command.key),
            },
            asleep: (command.asleep || look.dim).then(|| match command.why {
                Some(why) => self.words(why),
                None => SharedString::default(),
            }),
            on,
            danger: look.danger,
            busy: look.busy,
            tone: KitTone::Plain,
        }
    }

    fn button_of(&self, id: CommandId) -> Option<ButtonData> {
        let found = self.commands().find(|command| command.id == id);
        found.map(|command| self.button(command))
    }

    // ---- The list ----

    fn list_head(&self, looking: bool, reporter: &Reporter) -> ListHead {
        let look = self.engine.look();
        let mut head = ListHead {
            search: self.search.clone(),
            searching: self.engine.focus() == Focus::Search,
            inside: Vec::new(),
            switch: None,
            buttons: Vec::new(),
            busy: look.turning || looking,
            lit: self.engine.keys_are_lit(),
            reporter: reporter.clone(),
        };
        for command in self
            .commands()
            .filter(|command| command.place == Place::Top)
        {
            let data = self.button(command);
            match command.role {
                Role::Look => head.inside.push(ButtonData {
                    asleep: look.asleep.then(|| {
                        let why = self.engine.view().bar.look.why;
                        why.map_or_else(SharedString::default, |why| self.words(why))
                    }),
                    busy: look.turning,
                    tone: if look.old {
                        KitTone::Warn
                    } else if look.turning {
                        KitTone::Busy
                    } else {
                        KitTone::Plain
                    },
                    ..data
                }),
                Role::ClearSearch => {
                    if !self.engine.search().0.is_empty() {
                        head.inside.insert(0, data);
                    }
                }
                Role::Settings => head.buttons.push(ButtonData {
                    on: Some(self.engine.in_settings()),
                    ..data
                }),
                _ if self.panel.command(command.id).switch => {
                    head.switch = Some(SwitchData {
                        part: Part::Command(command.id.0),
                        name: data.name,
                        position: data.on.map_or(Position::Unknown, position),
                        asleep: command.asleep,
                        letter: data.key,
                        sign: self.panel.command(command.id).signed.then_some(data.sign),
                        lit: self.engine.keys_are_lit(),
                    });
                }
                _ => head.buttons.push(data),
            }
        }
        head
    }

    /// The rows the engine shows, under their headings, or ranked without them.
    fn items(&self, headings: &[crate::looks::HeadingLook]) -> Vec<Item> {
        let view = self.engine.view();
        let row = |row: &kit_core::core::find::Row| {
            let mut data = self.panel.row(row);
            // The tile of the row is this one.
            let tile = data.adds;
            let own = |command: &&Command| {
                command.place == Place::Row(row.id) && tile != Some(command.id.0)
            };
            data.actions = self
                .commands()
                .filter(own)
                .map(|it| self.button(it))
                .collect();
            Item::Row(data)
        };
        let mut rows: Vec<_> = view.rows.iter().filter(|row| !row.hidden).collect();
        rows.sort_by_key(|row| row.place);
        let mut items = Vec::new();
        for (at, look) in headings.iter().enumerate() {
            let heading = self.engine.heading(at as u32, look.keep);
            if heading.hidden {
                continue;
            }
            let count = match heading.number {
                _ if look.uncounted => None,
                Some(number) => Some(number.to_string().into()),
                None => look.count.clone(),
            };
            // Rows that need no heading have none.
            if !look.name.is_empty() {
                items.push(match look.busy {
                    true => Item::Looking(look.name.clone()),
                    false => Item::Heading(look.name.clone(), count),
                });
            }
            let under = |row: &&&_| {
                let row: &kit_core::core::find::Row = row;
                row.heading == at as u32
            };
            items.extend(rows.iter().filter(under).map(|it| row(it)));
            items.extend((0..look.bones).map(Item::Bones));
        }
        if items.is_empty() {
            items.extend(rows.into_iter().map(row));
        }
        items
    }

    // ---- The page ----

    fn page(&self, reporter: &Reporter, cx: &App) -> AnyElement {
        if let Some(whole) = self.panel.whole(&self.engine, reporter, cx) {
            return whole;
        }
        let look = self.panel.page(&self.engine);
        let lit = self.engine.keys_are_lit();
        let mut claimed: HashSet<u32> = HashSet::new();
        for block in &look.blocks {
            match block {
                Block::Shelf(ids) | Block::Picked(_, ids) => {
                    claimed.extend(ids.iter().map(|id| id.0))
                }
                Block::Card(lines) => claimed.extend(lines.iter().filter_map(|line| match line {
                    Line::Read { copy, .. } => copy.map(|id| id.0),
                    _ => None,
                })),
                _ => {}
            }
            if let Block::Card(lines) = block {
                for line in lines {
                    if let Line::Clock { commands, .. } = line {
                        claimed.extend(commands.iter().map(|id| id.0));
                    }
                }
            }
        }
        let on_page = |command: &&Command| {
            command.place == Place::Page
                && !claimed.contains(&command.id.0)
                && !self.panel.command(command.id).hidden
                && !matches!(command.role, Role::Reveal(_))
        };
        let (main, seats): (Vec<&Command>, Vec<&Command>) =
            self.commands().filter(on_page).partition(|it| it.primary);
        let head = look.head.map(|head| PageHead {
            tile: head.tile,
            name: head.name,
            state: head.state,
            main: main.first().map(|main| self.button(main)),
            enter: self.enter().is_some(),
            seats: seats.into_iter().map(|seat| self.button(seat)).collect(),
            brief: self.panel.brief(),
            lit,
            reporter: reporter.clone(),
        });
        let mut body: Vec<AnyElement> = Vec::new();
        if look.blocks.is_empty() {
            let seen = |place: &usize| self.engine.field_seen(*place);
            let fields = (0..self.engine.view().fields.len()).filter(seen);
            let fields: Vec<_> = fields
                .filter(|place| self.engine.view().fields[*place].zone != Zone::Question)
                .map(|place| self.field(place, reporter, cx))
                .collect();
            if !fields.is_empty() {
                body.push(Card::default().children(fields).into_any_element());
            }
        }
        // It has all the room under the head, and nothing to scroll.
        let fills = matches!(
            look.blocks[..],
            [Block::Nothing(..) | Block::Picture(_) | Block::Still]
        );
        let pick = |ids: Vec<CommandId>| ids.into_iter().filter_map(|id| self.button_of(id));
        for block in look.blocks {
            body.push(match block {
                Block::Card(lines) => {
                    let lines = lines.into_iter();
                    let lines: Vec<_> = lines
                        .filter_map(|line| self.line(line, reporter, cx))
                        .collect();
                    if lines.is_empty() {
                        continue;
                    }
                    Card::default().children(lines).into_any_element()
                }
                Block::Shelf(ids) => {
                    let buttons: Vec<_> = pick(ids).collect();
                    if buttons.is_empty() {
                        continue;
                    }
                    shelf(buttons, lit, reporter)
                }
                Block::Gauges(gauges) => Gauges(gauges).into_any_element(),
                Block::Picked(things, ids) => Picked {
                    things,
                    buttons: pick(ids).collect(),
                    lit,
                    reporter: reporter.clone(),
                }
                .into_any_element(),
                Block::Nothing(pieces, text) => Nothing { pieces, text }.into_any_element(),
                Block::Bones => PageBones.into_any_element(),
                Block::Picture(id) => {
                    let Some(place) = self.engine.view().field_place(id, false) else {
                        continue;
                    };
                    PagePicture(self.field(place, reporter, cx)).into_any_element()
                }
                Block::Still => PagePicture(self.panel.still(&self.engine, cx)).into_any_element(),
                Block::Board(height, fields) => {
                    let ground = self.panel.ground(&self.engine, reporter, cx);
                    let fields = fields.iter();
                    let fields: Vec<_> = fields
                        .filter_map(|field| self.placed(field, reporter, cx))
                        .collect();
                    div()
                        .relative()
                        .flex_none()
                        .w_full()
                        .h(px(height))
                        .child(div().absolute().inset_0().child(ground))
                        .children(fields)
                        .into_any_element()
                }
            });
        }
        // What the open tab offers and no part of the page has claimed.
        let open = self.engine.view().open_tab;
        let on_tab = |command: &&Command| {
            matches!(command.place, Place::Tab(tab) if Some(tab) == open)
                && !claimed.contains(&command.id.0)
                && !matches!(command.role, Role::Reveal(_))
        };
        let rest: Vec<_> = self
            .commands()
            .filter(on_tab)
            .map(|it| self.button(it))
            .collect();
        if !rest.is_empty() {
            body.push(shelf(rest, lit, reporter));
        }
        let page = div().flex().flex_col().size_full().children(head);
        if fills {
            return page.children(body).into_any_element();
        }
        page.child(ScrollArea::new(
            "page",
            &self.page,
            PageBody::default().children(body),
        ))
        .into_any_element()
    }

    fn tabs(&self, reporter: &Reporter) -> Option<Tabs> {
        let view = self.engine.view();
        if view.tabs.is_empty() {
            return None;
        }
        let tabs = view.tabs.iter().map(|tab| TabData {
            id: tab.id.0,
            sign: self.panel.tab(tab.id),
            name: self.words(tab.name),
            key: chip(tab.key),
            mark: if self.engine.tab_is_marked(tab.id) {
                Some(Mark::Error)
            } else {
                tab.marked.then_some(Mark::Unsaved)
            },
            asleep: tab.asleep.map(|why| self.words(why)),
        });
        let open = view.open_tab.map(|tab| tab.0);
        Some(Tabs::new(tabs.collect(), open, reporter).key("Ctrl Tab", false))
    }

    fn line(&self, line: Line, reporter: &Reporter, cx: &App) -> Option<AnyElement> {
        Some(match line {
            Line::Field(id) => {
                let place = self.engine.view().field_place(id, false)?;
                if !self.engine.field_seen(place) {
                    return None;
                }
                self.field(place, reporter, cx)
            }
            Line::Read {
                sign,
                name,
                value,
                among_fields,
                copy,
            } => {
                let lit = self.engine.keys_are_lit();
                let button = copy.and_then(|id| self.button_of(id));
                let button = button.map(|data| Button::new(data, Seat::Flat, reporter).lit(lit));
                ReadLine {
                    sign,
                    name,
                    value,
                    name_width: if among_fields { FIELD_NAME } else { READ_NAME },
                    locked: among_fields,
                    end: button.map(IntoElement::into_any_element),
                }
                .into_any_element()
            }
            Line::Log {
                sign,
                tone,
                time,
                text,
            } => LogLine {
                sign,
                tone,
                time,
                text,
            }
            .into_any_element(),
            Line::Artwork {
                cover,
                hue,
                faded,
                name,
            } => Artwork {
                cover,
                hue,
                faded,
                name,
            }
            .into_any_element(),
            Line::Known(parts) => KnownLine(parts).into_any_element(),
            Line::Clock {
                time,
                figures,
                note,
                commands,
            } => {
                let lit = self.engine.keys_are_lit();
                let buttons = commands.into_iter().filter_map(|id| {
                    let button = Button::new(self.button_of(id)?, Seat::Seat, reporter);
                    let button = button.lit(lit).accent(self.panel.command(id).accent);
                    Some(button.into_any_element())
                });
                ClockLine {
                    time,
                    figures,
                    note,
                    buttons: buttons.collect(),
                }
                .into_any_element()
            }
            Line::Keys { sign, name, parts } => KeysLine { sign, name, parts }.into_any_element(),
        })
    }

    // ---- A field ----

    /// A field at its place on a board.
    fn placed(&self, placed: &Placed, reporter: &Reporter, cx: &App) -> Option<AnyElement> {
        let place = self.engine.view().field_place(placed.field, false)?;
        if !self.engine.field_seen(place) {
            return None;
        }
        let row = self.row_of(place, Some(placed.stands), reporter, cx);
        let [x, y, w, h] = placed.at.map(px);
        let spot = div().absolute().left(x).top(y).w(w).h(h);
        let seen = self.where_it_is(placed.field.0);
        Some(match placed.stands {
            Stands::Free(..) => {
                let all = div().absolute().inset_0().child(row);
                all.child(spot.child(seen)).into_any_element()
            }
            _ => spot.child(row).child(seen).into_any_element(),
        })
    }

    /// Notes where a field is, so that it can be brought into sight.
    fn where_it_is(&self, id: u32) -> impl IntoElement + use<P> {
        let places = self.places.clone();
        let note = canvas(
            move |bounds, _, _| {
                places.borrow_mut().insert(id, bounds);
            },
            |_, (), _, _| {},
        );
        note.absolute().inset_0()
    }

    fn field(&self, place: usize, reporter: &Reporter, cx: &App) -> AnyElement {
        let row = self.row_of(place, None, reporter, cx);
        let field = &self.engine.view().fields[place];
        if field.zone == Zone::Question {
            return row.into_any_element();
        }
        let around = div().relative().w_full();
        let around = match self.panel.field(field.id).page {
            true => around.h_full(),
            false => around.flex_none(),
        };
        let seen = self.where_it_is(field.id.0);
        around.child(row).child(seen).into_any_element()
    }

    /// A field with its sign, its name and its marker, as far as they are drawn where it
    /// stands.
    fn row_of(
        &self,
        place: usize,
        stands: Option<Stands>,
        reporter: &Reporter,
        cx: &App,
    ) -> FieldRow {
        let field = &self.engine.view().fields[place];
        let look = self.panel.field(field.id);
        let on = self.engine.focus() == Focus::Field && self.engine.field_place() == Some(place);
        let editing = on && self.engine.edit().is_some();
        let trouble = if field.off {
            Trouble::Absent
        } else if field.wrong() {
            Trouble::Invalid
        } else if field.failed.is_some() {
            Trouble::Failed
        } else if field.saving {
            Trouble::Saving
        } else if field.waits || field.wait.is_some() {
            Trouble::Waiting
        } else {
            Trouble::None
        };
        let (shape, value) = self.value(field, editing, reporter, cx);
        let shape = match stands {
            Some(Stands::Only) => FieldShape::Only,
            Some(Stands::Free(x, y)) => FieldShape::Free(x, y),
            Some(Stands::Line) | None => shape,
        };
        let data = FieldData {
            id: field.id.0,
            sign: look.sign,
            name: self.words(field.name),
            marker: match (on, editing) {
                (true, true) => Marker::Open,
                (true, false) => Marker::On,
                _ => Marker::None,
            },
            trouble,
            shape,
        };
        let mut row = FieldRow::new(data, value, reporter);
        if let Some(name) = look.name {
            row = row.name_width(px(name));
        }
        let shows = |command: &&Command| command.role == Role::Reveal(field.id);
        if let Some(eye) = self.commands().find(shows) {
            let data = ButtonData {
                on: None,
                ..self.button(eye)
            };
            let lit = self.engine.keys_are_lit();
            row = row.end(Button::new(data, Seat::Flat, reporter).lit(lit));
        }
        row
    }

    /// What a field holds, and how that takes its place.
    fn value(
        &self,
        field: &Field,
        editing: bool,
        reporter: &Reporter,
        cx: &App,
    ) -> (FieldShape, AnyElement) {
        let id = field.id.0;
        let name = self.words(field.name);
        let look = self.panel.field(field.id);
        let said = |n| words::value(&self.panel, &Spoken::Number(n, field.wording));
        match &field.control {
            Control::Switch { on } => {
                let data = SwitchData {
                    part: Part::Field(id, Spot::Whole),
                    name,
                    position: if field.mixed {
                        Position::Mixed
                    } else {
                        position(*on)
                    },
                    asleep: field.off,
                    letter: None,
                    sign: None,
                    lit: false,
                };
                let switch = Switch::new(data, reporter);
                if look.key.is_empty() {
                    return (FieldShape::End, switch.into_any_element());
                }
                let ink = palette(cx).ink;
                let key = Chip::new(look.key, ink).lit(self.engine.keys_are_lit());
                let both = div()
                    .flex()
                    .items_center()
                    .gap(space::ROW_GAP)
                    .child(key)
                    .child(switch);
                (FieldShape::End, both.into_any_element())
            }
            Control::Pick {
                options,
                chosen,
                layout,
            } => {
                if look.tiles {
                    let tiles = options.iter().filter_map(|option| {
                        Some(TileData {
                            id: option.id.0,
                            name: self.words(option.name),
                            strip: self.panel.strip(field.id, option.id)?,
                            asleep: option.asleep || field.off,
                        })
                    });
                    let tiles = Tiles {
                        id,
                        name,
                        tiles: tiles.collect(),
                        chosen: chosen.map(|id| id.0),
                        editing,
                        reporter: reporter.clone(),
                    };
                    return (FieldShape::Under, tiles.into_any_element());
                }
                let options = options.iter().map(|option| OptionData {
                    id: option.id.0,
                    icon: self.panel.option(field.id, option.id),
                    name: self.words(option.name),
                    asleep: option.asleep,
                });
                let wanted = match &field.failed {
                    Some(failed) => failed.wanted.as_ref(),
                    None => None,
                };
                let data = ChoiceData {
                    id,
                    name,
                    options: options.collect(),
                    chosen: chosen.filter(|_| !field.mixed).map(|id| id.0),
                    wanted: match wanted {
                        Some(Value::Pick(wanted)) => wanted.map(|id| id.0),
                        _ => None,
                    },
                    editing,
                    arrangement: match layout {
                        _ if look.pictures => Arrangement::Pictures,
                        _ if look.signs.is_some() => {
                            Arrangement::Signs(look.signs.unwrap_or_default())
                        }
                        Layout::Grid(columns) => Arrangement::Lines(*columns as usize),
                        Layout::Line | Layout::Reel => Arrangement::Line,
                    },
                };
                match layout {
                    Layout::Reel => (
                        FieldShape::Tall(px(36.)),
                        Reel::new(data, look.lines, &self.reel(field.id), reporter)
                            .into_any_element(),
                    ),
                    Layout::Grid(_) if !look.pictures && look.signs.is_none() => (
                        FieldShape::Tall(px(36.)),
                        Choice::new(data, reporter).into_any_element(),
                    ),
                    _ => (
                        FieldShape::Bare,
                        Choice::new(data, reporter).into_any_element(),
                    ),
                }
            }
            Control::Slider {
                value,
                min,
                max,
                stops,
                ..
            } => {
                let at = |v: i64| share(stops, v, *min, *max);
                let data = SliderData {
                    id,
                    name,
                    at: at(*value),
                    several: if field.mixed {
                        look.several.iter().map(|v| at(*v)).collect()
                    } else {
                        Vec::new()
                    },
                    value: said(*value).into(),
                    editing,
                };
                (
                    FieldShape::Bare,
                    Slider::new(data, reporter).into_any_element(),
                )
            }
            Control::Number { value, .. } => {
                let whole = value.map_or_else(String::new, said);
                let unit = self.words(field.wording.unit);
                // A number has its unit apart, a word such as "Never" has none.
                let (value, unit) = match whole.strip_suffix(unit.as_ref()) {
                    Some(number) if value.is_some() => (number.to_owned().into(), unit),
                    _ => (SharedString::from(whole), SharedString::default()),
                };
                let data = StepperData {
                    id,
                    name,
                    value,
                    unit,
                    invalid: field.wrong(),
                    editing,
                    fresh: field.fresh,
                };
                (
                    FieldShape::End,
                    Stepper::new(data, reporter).into_any_element(),
                )
            }
            Control::Pair {
                lower,
                upper,
                min,
                max,
                gap,
                held,
                stops,
            } => {
                let at = |v: i64| share(stops, v, *min, *max);
                let data = PairData {
                    id,
                    name,
                    lower: at(*lower),
                    upper: at(*upper),
                    values: [said(*lower).into(), said(*upper).into()],
                    least: at(lower + gap),
                    forbidden: look.forbidden.map_or(0., at),
                    held: editing.then_some(match held {
                        Which::Lower => End::Lower,
                        Which::Upper => End::Upper,
                    }),
                    ticks: (look.ticks.iter())
                        .map(|v| (at(*v), said(*v).into()))
                        .collect(),
                };
                (
                    FieldShape::Tall(PAIR_BAND),
                    Pair::new(data, reporter).into_any_element(),
                )
            }
            Control::Address { parts, held, .. } => {
                let shown = |part: &Option<u32>| match part {
                    Some(part) => part.to_string().into(),
                    None => SharedString::default(),
                };
                let data = AddressData {
                    id,
                    name,
                    parts: parts.each_ref().map(shown),
                    network: parts[4].unwrap_or(0).min(32),
                    held: editing.then_some(*held),
                    wrong: if field.wrong() {
                        field::wrong_part(parts)
                    } else {
                        None
                    },
                };
                (
                    FieldShape::Tall(address::BAND),
                    Address::new(data, reporter).into_any_element(),
                )
            }
            Control::Words {
                note,
                text: letters,
                ..
            } => {
                let text = self.box_of(field);
                if *note {
                    // Lines can be read, but there is no editor for them yet: while it
                    // is written a note stands on one line.
                    let content = if editing {
                        div().children(text)
                    } else {
                        let lines = words::string(letters);
                        div().children(lines.split('\n').map(|line| div().child(line.to_owned())))
                    };
                    let note = Note {
                        content: content.into_any_element(),
                        editing,
                    };
                    return (FieldShape::Tall(px(42.)), note.into_any_element());
                }
                let shape = if field.view_only {
                    FieldShape::Bare
                } else {
                    FieldShape::Box
                };
                (shape, div().w_full().children(text).into_any_element())
            }
            Control::Own { .. } => {
                let picture = self.panel.own(&self.engine, field, reporter, cx);
                let value = words::value(&self.panel, &spoken(field));
                let shape = div()
                    .debug_selector(|| format!("shows-{id}-{value}"))
                    .relative()
                    .size_full()
                    .child(picture);
                let height = px(look.height);
                let whole = if look.page {
                    FieldShape::Page
                } else if look.wide {
                    FieldShape::Wide(height)
                } else {
                    FieldShape::Whole(height)
                };
                (whole, shape.into_any_element())
            }
        }
    }

    // ---- The question ----

    fn question(&self, reporter: &Reporter, cx: &App) -> Option<Question> {
        if !self.engine.asks() {
            return None;
        }
        let mut look = self.panel.question(&self.engine);
        let left = self.engine.seconds_left();
        for piece in &mut look.picture {
            if let (Piece::Left(seconds, share), Some(left)) = (piece, left) {
                (*seconds, *share) = (left, self.share_left().unwrap_or(0.));
            }
        }
        let view = self.engine.view();
        let fields = (0..view.fields.len()).filter(|at| view.fields[*at].zone == Zone::Question);
        let (mut cancel, mut act) = (None, None);
        for command in self.commands().filter(|it| it.place == Place::Question) {
            if command.key == Chord::Esc {
                cancel = Some(self.button(command));
            } else if command.primary || act.is_none() {
                act = Some(self.button(command));
            }
        }
        Some(Question {
            picture: look.picture,
            text: look.text,
            fields: fields.map(|at| self.field(at, reporter, cx)).collect(),
            cancel,
            act,
            lit: self.engine.keys_are_lit(),
            reporter: reporter.clone(),
        })
    }

    /// How much of the countdown is left.
    fn share_left(&self) -> Option<f32> {
        if let Some(left) = self.panel.left() {
            return Some(left);
        }
        let left = self.engine.seconds_left()?;
        let begun = self.engine.view().countdown.map(|count| count.seconds);
        let all = self.panel.seconds().or(begun)?;
        Some(left as f32 / all.max(1) as f32)
    }

    // ---- The status line ----

    /// What Enter does while the marker is on nothing that takes it, and whether it
    /// can.
    fn enter(&self) -> Option<(SharedString, bool)> {
        // The focus can be on the fields while there are none, as on an empty page.
        if self.engine.asks() || self.engine.in_settings() || self.engine.marked().is_some() {
            return None;
        }
        let main = self.commands().find(|command| command.primary)?;
        let word = self.panel.enter(&self.engine);
        let word = word.unwrap_or_else(|| self.words(main.name));
        let dim = self.panel.command(main.id).dim;
        (!word.is_empty()).then_some((word, !main.asleep && !dim))
    }

    fn status(&self, window: &Window) -> StatusData {
        let line = self.engine.line();
        let mut said = words::sentence(&self.panel, &line.say);
        if let Some(left) = self.engine.seconds_left() {
            said = said.replace("{left}", &left.to_string());
        }
        let mut hints: Vec<(SharedString, SharedString)> = Vec::new();
        if let Some(offer) = line.offer {
            let (again, leave) = words::offer(offer);
            let key = words::key(Chord::Alt(self.engine.panel().retry));
            hints.push((key.into(), again.into()));
            hints.push(("Alt Z".into(), leave.into()));
        }
        // Commands that stand in the line itself.
        let shown = |it: &&Command| it.place == Place::Bar && !self.panel.command(it.id).hidden;
        for command in self.commands().filter(shown) {
            let key = words::key(command.key);
            hints.push((key.into(), self.words(command.name)));
        }
        // Beside the ways out of a failure there is no room for the keys of a field.
        let own = line.offer.is_none().then_some(line.hints);
        hints.extend(own.into_iter().flatten().map(|hint| {
            let (key, does) = words::hint(&self.panel, hint);
            (key.into(), does.into())
        }));
        let counts = self
            .engine
            .view()
            .countdown
            .is_some_and(|count| count.in_bar)
            || (self.engine.view().bar.told && !self.engine.asks());
        let data = StatusData {
            strong: self.panel.strong(&self.engine, &said),
            text: said.into(),
            whole: None,
            fit: None,
            // What the service is at is no news.
            tone: match tone(line.tone) {
                KitTone::Busy if line.service => KitTone::Plain,
                tone => tone,
            },
            enter: self.enter(),
            hints,
            left: if counts && line.source == Source::Rest {
                self.share_left()
            } else {
                None
            },
            amber: self.panel.amber(),
        };
        let width = if self.engine.page_seen() {
            size::LIST_WIDTH
        } else {
            window.viewport_size().width
        };
        self.fitted(data, width, window)
    }

    /// The sentence as it fits into the line, whole if there is a way.
    fn fitted(&self, mut data: StatusData, width: gpui::Pixels, window: &Window) -> StatusData {
        let whole = data.text.clone();
        let usual = (kit::tokens::text::STATUS, 100);
        if sentence_fits(&whole, usual, &data, width, window) {
            return data;
        }
        let parts: Vec<_> = (whole.split(" · "))
            .map(|part| fit::Part {
                text: words::letters(part),
                least: self.panel.is_least(part),
            })
            .collect();
        let named = |name: &String| name.chars().count() > 2 && whole.contains(name.as_str());
        let mut names: Vec<_> = self.panel.names().into_iter().filter(named).collect();
        names.sort_by_key(|name| name.chars().count());
        let name = words::letters(names.last().map_or("", String::as_str));
        // The hint that Tab goes on is the first to give way.
        let mut tight = data.clone();
        tight.hints.retain(|(key, _)| key != "Tab");
        let ways = fit::ways(&parts, &name);
        let last = ways.len().saturating_sub(1);
        for (at, way) in ways.into_iter().enumerate() {
            let line = if way.tight { &tight } else { &data };
            let spec = TextSpec {
                size: px(way.size.height as f32 / 10.),
                ..usual.0
            };
            let text = words::string(&way.text);
            if at == last || sentence_fits(&text, (spec, way.size.width), line, width, window) {
                if way.tight {
                    data = tight;
                }
                data.fit = Some((spec, way.size.width));
                data.whole = (whole != text).then_some(whole);
                data.text = text.into();
                break;
            }
        }
        data
    }
}

fn position(on: bool) -> Position {
    if on { Position::On } else { Position::Off }
}

fn shelf(buttons: Vec<ButtonData>, lit: bool, reporter: &Reporter) -> AnyElement {
    Shelf {
        buttons,
        lit,
        reporter: reporter.clone(),
    }
    .into_any_element()
}

/// Where a value stands on its line, 0 to 1: by the stops of an uneven one.
fn share(stops: &[ruler::Stop], value: i64, min: i64, max: i64) -> f32 {
    if stops.len() < 2 {
        return (value - min) as f32 / (max - min).max(1) as f32;
    }
    // Millionths of a percent.
    ruler::place(stops, value) as f32 / 1e8
}

impl<P: Looks> Render for PanelView<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_in(window, cx);
        let this = cx.entity();
        let listener = this.clone();
        let reporter = Reporter::new(move |event, _, cx| {
            listener.update(cx, |view, cx| view.on_event(event, cx));
        });
        let status = self.status(window);
        self.panel
            .room(f32::from(window.viewport_size().height) - AROUND_BODY);
        let page = (self.engine.page_seen()).then(|| self.page(&reporter, cx));
        let tabs = self.tabs(&reporter);
        let look = self.panel.list(&self.engine);
        let mut rows = None;
        let looking = match &look {
            ListLook::Rows(headings) => headings.iter().any(|it| it.busy),
            _ => false,
        };
        let list = match look {
            ListLook::None => None,
            ListLook::Rows(headings) => {
                let items = self.items(&headings);
                rows = Some(items.clone());
                Some(self.rows(items, false, &reporter))
            }
            ListLook::Ghosts(items) => Some(self.rows(items, true, &reporter)),
            ListLook::Stand(stand) => Some(StandIn(stand).into_any_element()),
        };
        let mut frame = match (list, page) {
            (None, page) => {
                let page = page.unwrap_or_else(|| div().into_any_element());
                Frame::alone(page, status)
            }
            (Some(list), page) => {
                let frame = Frame::new(self.list_head(looking, &reporter), list, status);
                match page {
                    Some(page) => frame.page(page, tabs),
                    None => frame,
                }
            }
        };
        if let Some(question) = self.question(&reporter, cx) {
            frame = frame.over(question);
        }

        // Where things are is known only when this has been drawn.
        let show = std::mem::take(&mut self.to_show);
        if show.row || show.field {
            let chosen = self.engine.selected().map(|row| row.0);
            cx.defer_in(window, move |view, _, cx| {
                let before = view.list.offset();
                if let (true, Some(items), Some(id)) = (show.row, rows, chosen) {
                    show_row(&view.list, &items, id);
                }
                let moved = show.field && view.show_marked();
                if moved || view.list.offset() != before {
                    cx.notify();
                }
            });
        }

        let (typed, held, alted) = (this.clone(), this.clone(), this);
        let area = keys(&self.keys, move |event, window, cx| {
            typed.update(cx, |view, cx| view.on_key(event, window, cx))
        });
        alt(area, move |down, _, cx| {
            alted.update(cx, |view, cx| view.on_alt(down, cx));
        })
        .size_full()
        .font_family(FAMILY)
        .child(hand(move |hand, _, cx| {
            held.update(cx, |view, cx| view.on_hand(hand, cx));
        }))
        .child(frame)
    }
}

impl<P: Looks> PanelView<P> {
    fn rows(&self, items: Vec<Item>, ghost: bool, reporter: &Reporter) -> AnyElement {
        let settings = self.engine.in_settings();
        let chosen = self.engine.selected().map(|row| row.0);
        List::new(items, &self.list, reporter)
            .chosen(chosen, self.engine.page_seen())
            .marked(self.engine.focus() == Focus::List && !self.engine.asks())
            .aside(settings)
            .ghost(ghost)
            .lit(self.engine.keys_are_lit())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{AROUND, AROUND_BODY};
    use kit::tokens::{size, space};

    #[test]
    fn what_is_around_a_page_is_what_the_tokens_say() {
        let head = space::ROW_GAP + size::HEAD_TILE + size::SEATS;
        assert_eq!(AROUND.1, f32::from(head) - 18.);
        assert_eq!(AROUND.2, f32::from(space::HAIR + space::GAP));
        assert_eq!(AROUND.3, f32::from(size::BAND));
        assert_eq!(f32::from(size::PANEL_HEIGHT) - AROUND_BODY, 618.);
    }
}
