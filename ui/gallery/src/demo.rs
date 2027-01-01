//! A whole panel with made-up devices. It answers presses in the plainest way so
//! that it can be tried by hand. It is not the interaction engine: no modes, no
//! drafts, no two-press rule.

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, Styled as _, Window, div,
};
use kit::because;
use kit::button::ButtonData;
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Trouble};
use kit::frame::Frame;
use kit::head::{ListHead, PageBody, PageHead, Tile};
use kit::list::{Item, List, show_row};
use kit::row::{Fact, RowData, Work};
use kit::scroll::ScrollArea;
use kit::seam::{Event, Id, Key, KeyAnswer, KeyPress, Part, Reporter, keys};
use kit::status::{Enter, StatusData, Tone};
use kit::switch::{Belongs, Position, Switch, SwitchData};
use kit::tabs::{TabData, Tabs, Tells};
use kit::text_field::{TextField, TextFieldEvent};
use kit::tokens::{Hue, text};
use kit::{Art, Sign};

const NAME: Id = 3;
const CODE: Id = 4;

/// The panel.
pub struct Demo {
    focus: FocusHandle,
    search: Entity<TextField>,
    name: Entity<TextField>,
    code: Entity<TextField>,
    rows: Vec<RowData>,
    chosen: Id,
    tab: Id,
    trusted: bool,
    power: bool,
    /// Whether the page is folded away.
    pub folded: bool,
    /// Whether the keys in the buttons are lit.
    pub lit: bool,
    status: StatusData,
    list: ScrollHandle,
    page: ScrollHandle,
    /// A field that was pressed and gets the focus with the next drawing.
    pressed: Option<FocusHandle>,
}

/// Rows in every state.
pub fn rows() -> Vec<RowData> {
    let row = RowData::new;
    vec![
        RowData {
            fact: Fact::Level(0.43, "43%".into()),
            buttons: vec![
                ButtonData::new(40, Sign::Mute, "Mute").key("M"),
                ButtonData::new(41, Sign::More, "More").key("."),
            ],
            ..row(1, Art::Buds, Hue::Steel, "Example earbuds")
        },
        RowData {
            live: true,
            lamp: Some(("In use".into(), Tone::Ok)),
            ..row(2, Art::Headphones, Hue::Lilac, "Sample headphones")
        },
        RowData {
            away: true,
            fact: Fact::Level(0.08, "8%".into()),
            ..row(3, Art::Mouse, Hue::Sage, "Test mouse")
        },
        RowData {
            fact: Fact::Count("2".into(), "2 new files".into()),
            ..row(4, Art::Phone, Hue::Teal, "Placeholder phone")
        },
        RowData {
            fact: Fact::Text("2 of 3".into(), Tone::Plain),
            work: Some(Work::Done(0.66)),
            ..row(5, Art::Speaker, Hue::Sand, "Demo speaker")
        },
        RowData {
            fact: Fact::Text("Pairing".into(), Tone::Busy),
            work: Some(Work::Busy),
            ..row(
                6,
                Art::Keyboard,
                Hue::Clay,
                "A keyboard with a name that is too long for its row",
            )
        },
        RowData {
            locked: Some(because!("You blocked it").into()),
            away: true,
            fact: Fact::Sign(Sign::Ban, "Blocked".into(), Tone::Error),
            ..row(7, Art::Unknown, Hue::Rose, "Blocked thing")
        },
        RowData {
            fact: Fact::Text("Failed".into(), Tone::Error),
            lamp: Some(("Failed".into(), Tone::Error)),
            ..row(8, Art::Laptop, Hue::Steel, "Mock laptop")
        },
    ]
}

/// The rows with the headings over their groups.
pub fn items(rows: &[RowData]) -> Vec<Item> {
    let split = rows.len().min(4);
    let heading = |name: &'static str, count: usize| {
        Item::Heading(name.into(), Some(count.to_string().into()))
    };
    let of = |rows: &[RowData]| rows.iter().cloned().map(Item::Row).collect::<Vec<_>>();
    let mut items = vec![heading("Known", split)];
    items.extend(of(&rows[..split]));
    items.push(heading("Nearby", rows.len() - split));
    items.extend(of(&rows[split..]));
    items
}

impl Demo {
    /// The panel as it opens.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            TextField::new(cx)
                .placeholder("Search examples")
                .name("Search")
                .spec(text::SEARCH)
        });
        let name = cx.new(|cx| TextField::new(cx).name("Name"));
        let code = cx.new(|cx| {
            TextField::new(cx)
                .secret()
                .placeholder("Six digits")
                .name("Code")
        });
        let demo = Self {
            focus: cx.focus_handle(),
            search,
            name,
            code,
            rows: rows(),
            chosen: 1,
            tab: 1,
            trusted: true,
            power: true,
            folded: false,
            lit: false,
            status: StatusData {
                text: "Ready".into(),
                enter: Some(Enter {
                    name: "Connect".into(),
                    asleep: None,
                }),
                ..Default::default()
            },
            list: ScrollHandle::new(),
            page: ScrollHandle::new(),
            pressed: None,
        };
        for field in [&demo.search, &demo.name, &demo.code] {
            cx.subscribe(field, |demo, field, event, cx| {
                if *event == TextFieldEvent::Pressed {
                    demo.pressed = Some(field.focus_handle(cx));
                }
                cx.notify();
            })
            .detach();
        }
        demo.show_name(cx);
        demo
    }

    /// Text, selection and composition of the search, for tests.
    pub fn search(&self) -> &Entity<TextField> {
        &self.search
    }

    /// The field that hides what is typed, for tests.
    pub fn code(&self) -> &Entity<TextField> {
        &self.code
    }

    fn show_name(&self, cx: &mut Context<Self>) {
        let row = self.rows.iter().find(|row| row.id == self.chosen);
        let name = row.map(|row| row.name.clone()).unwrap_or_default();
        self.name.update(cx, |field, cx| field.set_text(&name, cx));
    }

    fn choose(&mut self, id: Id, cx: &mut Context<Self>) {
        self.chosen = id;
        show_row(&self.list, &items(&self.rows), id);
        self.show_name(cx);
    }

    fn event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Event::Press(part) = event else { return };
        match part {
            Part::Row(id) if id == self.chosen => self.folded = !self.folded,
            Part::Row(id) => self.choose(id, cx),
            Part::Tab(id) => self.tab = id,
            Part::Field(NAME, _) => window.focus(&self.name.focus_handle(cx), cx),
            Part::Field(CODE, _) => window.focus(&self.code.focus_handle(cx), cx),
            Part::Field(1, _) => self.trusted = !self.trusted,
            Part::Command(30) => self.power = !self.power,
            Part::Search => window.focus(&self.search.focus_handle(cx), cx),
            Part::Field(..) | Part::Command(_) | Part::Tick(_) => {}
        }
        self.status.text = format!("Pressed {part:?}").into();
        cx.notify();
    }

    fn key(&mut self, press: KeyPress, window: &mut Window, cx: &mut Context<Self>) -> KeyAnswer {
        let step = match press.key {
            Key::Down => 1,
            Key::Up => -1,
            Key::Tab => {
                let next = if self.search.focus_handle(cx).is_focused(window) {
                    self.name.focus_handle(cx)
                } else {
                    self.search.focus_handle(cx)
                };
                window.focus(&next, cx);
                return KeyAnswer::Used;
            }
            _ => return KeyAnswer::Pass,
        };
        let at = self.rows.iter().position(|row| row.id == self.chosen);
        let next = at.and_then(|at| at.checked_add_signed(step));
        if let Some(id) = next.and_then(|at| self.rows.get(at)).map(|row| row.id) {
            self.choose(id, cx);
            cx.notify();
        }
        KeyAnswer::Used
    }
}

/// A panel with its page folded away.
pub fn folded(cx: &mut Context<Demo>) -> Demo {
    let mut demo = Demo::new(cx);
    demo.folded = true;
    demo
}

impl gpui::Focusable for Demo {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The tabs of the page.
pub fn tabs() -> Vec<TabData> {
    let tab = |id, sign, name: &'static str| TabData {
        id,
        sign,
        name: name.into(),
        key: None,
        tells: None,
        asleep: None,
    };
    vec![
        tab(1, Sign::Home, "Overview"),
        TabData {
            tells: Some(Tells::Unsaved),
            ..tab(2, Sign::Tune, "Options")
        },
        TabData {
            tells: Some(Tells::Error),
            ..tab(3, Sign::Info, "Details")
        },
        TabData {
            asleep: Some(because!("Nothing was logged").into()),
            ..tab(4, Sign::Lines, "Log")
        },
    ]
}

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(field) = self.pressed.take() {
            window.focus(&field, cx);
        }
        let demo = cx.entity();
        let listener = demo.clone();
        let reporter = Reporter::new(move |event, window, cx| {
            listener.update(cx, |demo, cx| demo.event(event, window, cx));
        });
        let position = |on| if on { Position::On } else { Position::Off };
        let head = ListHead {
            search: self.search.clone(),
            editing: self.search.focus_handle(cx).is_focused(window),
            asleep: None,
            inside: vec![ButtonData::new(31, Sign::Scan, "Look again").key("F5")],
            switch: Some(SwitchData {
                id: 30,
                belongs: Belongs::Panel,
                name: "Example radio".into(),
                position: position(self.power),
                asleep: None,
                key: Some("W".into()),
                sign: None,
                lit: false,
            }),
            buttons: vec![ButtonData::new(32, Sign::Gear, "Settings").key("Alt ↵")],
            busy: false,
            lit: self.lit,
            reporter: reporter.clone(),
        };
        let list = List::new(items(&self.rows), &self.list, &reporter)
            .chosen(Some(self.chosen), !self.folded)
            .marked(true)
            .lit(self.lit);
        let frame = Frame::new(head, list, self.status.clone());
        let row = self.rows.iter().find(|row| row.id == self.chosen);
        let frame = match row.filter(|_| !self.folded) {
            None => frame,
            Some(row) => {
                let editing = |field: &Entity<TextField>| {
                    let editing = field.focus_handle(cx).is_focused(window);
                    (false, editing)
                };
                let address = "00:00:5E:00:53:01";
                let field = |id, sign, name: &'static str, shape, (marked, editing)| FieldData {
                    id,
                    sign,
                    name: name.into(),
                    marked,
                    editing,
                    trouble: Trouble::None,
                    asleep: None,
                    shape,
                    words: None,
                };
                let switch = |id, name: &'static str, on| {
                    let data = SwitchData {
                        id,
                        belongs: Belongs::Field,
                        name: name.into(),
                        position: position(on),
                        asleep: None,
                        key: None,
                        sign: None,
                        lit: false,
                    };
                    Switch::new(data, &reporter)
                };
                let (rest, end) = ((false, false), FieldShape::End);
                let head = PageHead {
                    tile: Tile::Icon(row.icon, row.hue),
                    name: row.name.clone(),
                    state: Some("Paired".into()),
                    lamp: Some(Tone::Plain),
                    main: Some(ButtonData::new(10, Sign::Bt, "Connect").key("C")),
                    enter: true,
                    seats: seats(),
                    brief: false,
                    lit: self.lit,
                    reporter: reporter.clone(),
                };
                let first = Card::default()
                    .child(FieldRow::new(
                        field(1, Sign::Shield, "Trusted", end, rest),
                        switch(1, "Trusted", self.trusted),
                        &reporter,
                    ))
                    .child(FieldRow::new(
                        field(2, Sign::Vol, "Default output", end, (true, false)),
                        switch(2, "Default output", false),
                        &reporter,
                    ));
                let second = Card::default()
                    .child(FieldRow::new(
                        field(
                            NAME,
                            Sign::Edit,
                            "Name",
                            FieldShape::Box,
                            editing(&self.name),
                        ),
                        self.name.clone(),
                        &reporter,
                    ))
                    .child(FieldRow::new(
                        field(
                            CODE,
                            Sign::Key,
                            "Code",
                            FieldShape::Box,
                            editing(&self.code),
                        ),
                        self.code.clone(),
                        &reporter,
                    ))
                    .child(FieldRow::new(
                        FieldData {
                            words: Some(address.into()),
                            ..field(5, Sign::Tag, "Address", FieldShape::Bare, rest)
                        },
                        div().child(address),
                        &reporter,
                    ));
                let body = PageBody::default().child(first).child(second);
                let page = div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(head)
                    .child(ScrollArea::new("page", &self.page, body));
                let tabs = Tabs::new(tabs(), Some(self.tab), &reporter).key("Ctrl Tab", false);
                frame.page(page, Some(tabs))
            }
        };
        keys(&self.focus, move |press, window, cx| {
            demo.update(cx, |demo, cx| demo.key(press.into(), window, cx))
        })
        .size_full()
        .child(frame)
    }
}

/// Secondary buttons in every state.
pub fn seats() -> Vec<ButtonData> {
    vec![
        ButtonData::new(11, Sign::Vol, "Play here").key("O"),
        ButtonData {
            on: Some(true),
            ..ButtonData::new(12, Sign::Mic, "Use the microphone").key("I")
        },
        ButtonData {
            asleep: Some(because!("It is connected").into()),
            ..ButtonData::new(13, Sign::Ban, "Block").key("B")
        },
        ButtonData {
            danger: true,
            ..ButtonData::new(14, Sign::Trash, "Forget").key("D")
        },
        ButtonData {
            busy: true,
            ..ButtonData::new(15, Sign::Again, "Reconnect")
        },
    ]
}
