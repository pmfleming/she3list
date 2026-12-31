use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, EntityInputHandler as _,
    Focusable as _, IntoElement, ParentElement, Pixels, Render, ScrollHandle, Size, Styled as _,
    Window, div, px, rgb, size,
};
use kit::button::{Button, ButtonData, Place};
use kit::chip::{Badge, Chip};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, FieldState};
use kit::frame::Frame;
use kit::head::{ListHead, PageHead};
use kit::list::List;
use kit::scroll::ScrollArea;
use kit::seam::{Part, Reporter, Spot};
use kit::status::{Status, StatusData, Tone};
use kit::switch::{Position, Switch, SwitchData};
use kit::tabs::Tabs;
use kit::text_field::TextField;
use kit::theme::{TextStyled as _, palette};
use kit::tip::Tip;
use kit::tokens::{self, Hue, TextSpec, space, text};
use kit::{Art, Sign, art, sign};

use crate::demo::{self, Demo};

type Build = fn(&mut Window, &mut App) -> AnyView;

/// Something to look at.
#[derive(Clone, Copy)]
pub struct Scene {
    /// Its name, also that of its picture.
    pub name: &'static str,
    /// The size of its window.
    pub size: Size<Pixels>,
    /// Makes its view.
    pub build: Build,
}

/// Every scene.
pub fn scenes() -> Vec<Scene> {
    let scene = |name, width, height, build: Build| Scene {
        name,
        size: size(px(width), px(height)),
        build,
    };
    vec![
        scene("frame", 1040., 815., |window, cx| {
            cx.new(|cx| Demo::new(window, cx)).into()
        }),
        scene("frame-folded", 453., 815., |window, cx| {
            demo(window, cx, |demo| demo.folded = true)
        }),
        // Too narrow for a page: the list stands alone though a page is given.
        scene("frame-narrow", 600., 400., |window, cx| {
            cx.new(|cx| Demo::new(window, cx)).into()
        }),
        scene("frame-lit", 1040., 500., |window, cx| {
            demo(window, cx, |demo| demo.lit = true)
        }),
        scene("frame-over", 1040., 500., |_, cx| view(cx, question)),
        scene("frame-empty", 453., 300., |_, cx| view(cx, empty)),
        scene("rows", 453., 660., |_, cx| view(cx, rows)),
        scene("buttons", 640., 400., |_, cx| view(cx, buttons)),
        scene("switches", 400., 180., |_, cx| view(cx, switches)),
        scene("tabs", 640., 150., |_, cx| view(cx, tabs)),
        scene("status", 640., 480., |_, cx| view(cx, status)),
        scene("fields", 620., 600., fields),
        scene("text-at-rest", 360., 260., |window, cx| {
            texts(window, cx, None)
        }),
        scene("text-selected", 360., 260., |window, cx| {
            texts(window, cx, Some(1))
        }),
        scene("text-composing", 360., 260., |window, cx| {
            texts(window, cx, Some(2))
        }),
        scene("text-secret", 360., 260., |window, cx| {
            texts(window, cx, Some(3))
        }),
        scene("text-long", 360., 260., |window, cx| {
            texts(window, cx, Some(4))
        }),
        scene("scroll", 300., 240., |_, cx| scroll(cx)),
        scene("signs", 720., 480., |_, cx| view(cx, signs)),
        scene("colours", 720., 420., |_, cx| view(cx, colours)),
        scene("type", 560., 560., |_, cx| view(cx, type_scale)),
    ]
}

/// A view that only draws.
struct Still(fn(&mut Window, &mut App) -> AnyElement);

impl Render for Still {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.0)(window, cx)
    }
}

fn view(cx: &mut App, draw: fn(&mut Window, &mut App) -> AnyElement) -> AnyView {
    cx.new(|_| Still(draw)).into()
}

fn demo(window: &mut Window, cx: &mut App, change: impl FnOnce(&mut Demo)) -> AnyView {
    let view = cx.new(|cx| {
        let mut demo = Demo::new(window, cx);
        change(&mut demo);
        demo
    });
    view.into()
}

/// A plain ground with things under each other.
fn sheet(cx: &App) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap(space::GAP)
        .p(space::PAGE)
        .bg(palette(cx).view)
        .text(text::TEXT)
        .text_color(palette(cx).ink)
}

fn line() -> gpui::Div {
    div().flex().flex_none().items_center().gap(space::GAP)
}

fn rows(_: &mut Window, cx: &mut App) -> AnyElement {
    let mut rows = demo::rows();
    for (at, row) in rows.iter_mut().enumerate().skip(3) {
        row.tick = Some(at % 2 == 0);
    }
    let list = List::new(demo::items(&rows), &ScrollHandle::new(), &Reporter::none());
    // Row 8 is chosen without its page, row 1 with it in the scene `frame`.
    let list = list.chosen(Some(8), false);
    sheet(cx).p_0().child(list).into_any_element()
}

fn buttons(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let states = |first: u32| {
        let data = |at, name: &'static str| ButtonData::new(first + at, Sign::Play, name).key("P");
        vec![
            data(0, "Ready"),
            ButtonData {
                on: Some(true),
                ..data(1, "On")
            },
            ButtonData {
                danger: true,
                ..data(2, "Danger")
            },
            ButtonData {
                busy: true,
                ..data(3, "Busy")
            },
            ButtonData {
                asleep: Some("Not now".into()),
                ..data(4, "Asleep")
            },
        ]
    };
    let places = [
        Place::Main,
        Place::Seat,
        Place::Row,
        Place::Head,
        Place::Search,
    ];
    let lines = places.into_iter().enumerate().map(|(at, place)| {
        let states = states(at as u32 * 10).into_iter();
        line().children(states.map(|data| Button::new(data, place, &none)))
    });
    let ink = palette(cx).ink;
    let marks = line()
        .child(
            Button::new(
                ButtonData::new(90, Sign::Play, "Lit").key("Alt P"),
                Place::Seat,
                &none,
            )
            .lit(true),
        )
        .child(Chip::new("Ctrl Tab", ink))
        .child(Chip::new("Alt D", ink).lit(true))
        .child(Badge("2".into()))
        .child(Badge("128".into()));
    sheet(cx)
        .gap(px(18.))
        .children(lines)
        .child(marks)
        .into_any_element()
}

fn switches(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let mut id = 0;
    let mut switches = |asleep, letter: Option<&'static str>| {
        let positions = [Position::Off, Position::On, Position::Mixed];
        line().children(positions.map(|position| {
            id += 1;
            let data = SwitchData {
                part: Part::Field(id, Spot::Whole),
                name: "Example".into(),
                position,
                asleep,
                letter: letter.map(Into::into),
            };
            Switch::new(data, &none)
        }))
    };
    sheet(cx)
        .child(switches(false, None))
        .child(switches(false, Some("W")))
        .child(switches(true, None))
        .into_any_element()
}

fn tabs(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    sheet(cx)
        .child(Tabs::new(demo::tabs(), 1, &none).key("Ctrl Tab", false))
        .child(Tabs::new(demo::tabs(), 3, &none).key("Ctrl Tab", true))
        .into_any_element()
}

fn status(_: &mut Window, cx: &mut App) -> AnyElement {
    let data = |text: &'static str, tone| StatusData {
        text: text.into(),
        tone,
        ..Default::default()
    };
    let all = [
        StatusData {
            enter: Some("Connect".into()),
            hints: vec![("/".into(), "Search".into()), ("?".into(), "Keys".into())],
            ..data("Nothing special", Tone::Plain)
        },
        data("It worked", Tone::Ok),
        StatusData {
            enter: Some("Do it".into()),
            ..data("Press again to forget the example", Tone::Warn)
        },
        StatusData {
            left: Some(0.6),
            ..data("Taking it back in 6 s", Tone::Warn)
        },
        StatusData {
            enter: Some("Try again".into()),
            ..data(
                "The example did not answer, and this sentence is far too long to fit beside what Enter does",
                Tone::Error,
            )
        },
        data("Still at work", Tone::Busy),
        data("Not while it is connected", Tone::Why),
    ];
    sheet(cx).children(all.map(Status::new)).into_any_element()
}

struct Fields {
    texts: Vec<Entity<TextField>>,
}

fn fields(window: &mut Window, cx: &mut App) -> AnyView {
    let texts = [
        "As it was saved",
        "Marked",
        "Being edited",
        "not valid!",
        "Being saved",
        "Not saved",
    ];
    let texts = texts.map(|text| {
        cx.new(|cx| {
            let mut field = TextField::new(window, cx);
            field.set_text(text, window, cx);
            field
        })
    });
    let edited = texts[2].focus_handle(cx);
    window.focus(&edited, cx);
    let texts = texts.into();
    cx.new(|_| Fields { texts }).into()
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let none = Reporter::none();
        let states = [
            ("At rest", FieldState::Rest),
            ("Marked", FieldState::Marked),
            ("Editing", FieldState::Editing),
            ("Invalid", FieldState::Invalid),
            ("Saving", FieldState::Saving),
            ("Failed", FieldState::Failed),
        ];
        let data = |id, name: &'static str, state, shape| FieldData {
            id,
            sign: Sign::Edit,
            name: name.into(),
            state,
            shape,
        };
        let boxes = states.into_iter().zip(&self.texts).enumerate();
        let boxes = boxes.map(|(at, ((name, state), field))| {
            let data = data(at as u32, name, state, FieldShape::Box);
            FieldRow::new(data, field.clone(), &none)
        });
        let switch = |id, asleep| {
            let data = SwitchData {
                part: Part::Command(id),
                name: "Example".into(),
                position: Position::On,
                asleep,
                letter: None,
            };
            Switch::new(data, &none)
        };
        let others = [
            FieldRow::new(
                data(20, "A bare value", FieldState::Rest, FieldShape::Bare),
                div().child("198.51.100.7"),
                &none,
            ),
            FieldRow::new(
                data(
                    21,
                    "At the end, with a long name",
                    FieldState::Marked,
                    FieldShape::End,
                ),
                switch(1, false),
                &none,
            ),
            FieldRow::new(
                data(22, "Does not apply", FieldState::Absent, FieldShape::End),
                switch(2, true),
                &none,
            ),
        ];
        sheet(cx)
            .child(Card::default().children(boxes))
            .child(Card::default().children(others))
    }
}

struct Texts(Vec<Entity<TextField>>);

/// The text field alone; `active` says which one has the caret.
fn texts(window: &mut Window, cx: &mut App, active: Option<usize>) -> AnyView {
    let mut field = |change: fn(&mut TextField, &mut Window, &mut Context<TextField>)| {
        cx.new(|cx| {
            let mut field = TextField::new(window, cx).placeholder("Placeholder");
            change(&mut field, window, cx);
            field
        })
    };
    let mut texts = vec![
        field(|_, _, _| {}),
        field(|field, window, cx| {
            field.set_text("some words selected", window, cx);
            field.select(5..10, window, cx);
        }),
        field(|field, window, cx| {
            field.set_text("before after", window, cx);
            field.select(7..7, window, cx);
            field.replace_and_mark_text_in_range(None, "composed", Some(4..4), window, cx);
        }),
    ];
    texts.push(cx.new(|cx| {
        let mut field = TextField::new(window, cx).secret();
        field.set_text("example secret", window, cx);
        field.select(0..7, window, cx);
        field
    }));
    texts.push(cx.new(|cx| {
        let mut field = TextField::new(window, cx);
        let long = "a line that is much longer than the box it stands in, up to here";
        field.set_text(long, window, cx);
        field.select(usize::MAX..usize::MAX, window, cx);
        field
    }));
    if let Some(field) = active.and_then(|at| texts.get(at)) {
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
    }
    cx.new(|_| Texts(texts)).into()
}

impl Render for Texts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ground = palette(cx).control;
        let boxes = self.0.iter().map(|field| {
            div()
                .px(space::GAP)
                .py(space::SMALL)
                .bg(ground)
                .child(field.clone())
        });
        sheet(cx).children(boxes)
    }
}

fn scroll(cx: &mut App) -> AnyView {
    struct Long(ScrollHandle);
    impl Render for Long {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let lines = (1..=30).map(|line| div().h(px(20.)).child(format!("Line {line}")));
            sheet(cx).child(ScrollArea::new("long", &self.0, div().children(lines)))
        }
    }
    let handle = ScrollHandle::new();
    handle.set_offset(gpui::point(px(0.), px(-130.)));
    cx.new(|_| Long(handle)).into()
}

fn question(_: &mut Window, cx: &mut App) -> AnyElement {
    let colours = palette(cx);
    let none = Reporter::none();
    let head = PageHead {
        icon: Art::Disk.into(),
        hue: Hue::Sand,
        name: "A name of more than twenty-four letters is set smaller and may take two lines before it is cut off at the end".into(),
        state: Some(("Mounted".into(), Tone::Ok)),
        main: Some(ButtonData {
            asleep: Some("Not now".into()),
            ..ButtonData::new(1, Sign::Open, "Open").key("O")
        }),
        seats: demo::seats(),
        lit: false,
        reporter: none.clone(),
    };
    let list = List::new(demo::items(&demo::rows()[..2]), &ScrollHandle::new(), &none);
    let sentence = div()
        .p(px(24.))
        .rounded(tokens::radius::CORNER)
        .bg(colours.card)
        .text(text::QUESTION)
        .child("Something laid over the panel");
    let status = StatusData {
        text: "Waiting".into(),
        ..Default::default()
    };
    Frame::new(div().h(tokens::size::LIST_HEAD), list, status)
        .page(head, None)
        .over(sentence)
        .into_any_element()
}

fn empty(window: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let search = window.use_keyed_state("search", cx, |window, cx| {
        let mut field = TextField::new(window, cx).spec(text::SEARCH);
        field.set_text("no such thing", window, cx);
        field
    });
    let head = ListHead {
        search,
        searching: true,
        inside: Vec::new(),
        switch: None,
        buttons: Vec::new(),
        lit: false,
        reporter: none.clone(),
    };
    let status = StatusData {
        text: "Nothing found".into(),
        ..Default::default()
    };
    let list = List::new(Vec::new(), &ScrollHandle::new(), &none);
    Frame::new(head, list, status).into_any_element()
}

fn signs(_: &mut Window, cx: &mut App) -> AnyElement {
    let ink = palette(cx).ink;
    let signs = Sign::ALL
        .iter()
        .map(|it| sign(*it, px(24.), ink).into_any_element());
    let art = Art::ALL
        .iter()
        .map(|it| art(*it, px(32.)).into_any_element());
    let grid = || div().flex().flex_wrap().gap(px(10.));
    sheet(cx)
        .child(grid().children(signs))
        .child(grid().children(art))
        .into_any_element()
}

fn colours(_: &mut Window, cx: &mut App) -> AnyElement {
    let c = palette(cx);
    let swatch = |colour, name: &'static str, ink| {
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(104.))
            .h(px(44.))
            .rounded(px(10.))
            .bg(colour)
            .text(text::HINT)
            .text_color(ink)
            .child(name)
    };
    let grid = || div().flex().flex_wrap().gap(px(8.));
    let grounds = [
        (c.view, "view"),
        (c.card, "card"),
        (c.tile, "tile"),
        (c.row, "row"),
        (c.control, "control"),
        (c.control_over, "control_over"),
        (c.hairline, "hairline"),
        (c.chosen, "chosen"),
        (c.selection, "selection"),
        (c.scrim, "scrim"),
        (c.veil, "veil"),
        (c.track, "track"),
    ];
    let marks = [
        (c.ink, "ink"),
        (c.ink_strong, "ink_strong"),
        (c.ink_soft, "ink_soft"),
        (c.ink_faint, "ink_faint"),
        (c.outline, "outline"),
        (c.accent, "accent"),
        (c.accent_over, "accent_over"),
        (c.ok, "ok"),
        (c.warn, "warn"),
        (c.error, "error"),
        (c.error_soft, "error_soft"),
        (c.tip, "tip"),
    ];
    let tip = cx.new(|_| Tip {
        text: "A tooltip".into(),
        key: Some("Alt D".into()),
    });
    let hues = Hue::ALL.iter().map(|hue| swatch(hue.rgba(), "hue", rgb(0)));
    sheet(cx)
        .child(grid().children(grounds.map(|(colour, name)| swatch(colour, name, c.ink))))
        .child(grid().children(marks.map(|(colour, name)| swatch(colour, name, c.on_accent))))
        .child(grid().children(hues))
        .child(div().flex().child(tip))
        .into_any_element()
}

fn type_scale(_: &mut Window, cx: &mut App) -> AnyElement {
    let lines: [(&str, TextSpec); 16] = [
        ("Name", text::NAME),
        ("Long name", text::NAME_LONG),
        ("Question", text::QUESTION),
        ("Row", text::ROW),
        ("Row in use", text::ROW_LIVE),
        ("Search", text::SEARCH),
        ("Text", text::TEXT),
        ("Fact", text::FACT),
        ("Status", text::STATUS),
        ("Hint", text::HINT),
        ("Hint, the key", text::HINT_KEY),
        ("Heading", text::HEADING),
        ("Badge", text::BADGE),
        ("Tooltip", text::TIP),
        ("Chip", text::CHIP),
        ("Knob", text::KNOB),
    ];
    sheet(cx)
        .gap(px(8.))
        .children(lines.map(|(name, spec)| {
            div()
                .text(spec)
                .child(format!("{name}: The quick brown fox, 0123456789, ÄÖÜ ß é"))
        }))
        .into_any_element()
}
