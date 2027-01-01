use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, EntityInputHandler as _,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement, Pixels, Render,
    ScrollHandle, SharedString, Size, Styled as _, Window, div, px, rgb, size,
};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chip::{Badge, Chip};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Trouble};
use kit::frame::Frame;
use kit::head::{ListHead, PageHead, Tile};
use kit::list::List;
use kit::reason::Because;
use kit::row::{Ends, Fact, RowData};
use kit::scroll::ScrollArea;
use kit::seam::Reporter;
use kit::status::{Enter, Status, StatusData, Tone};
use kit::switch::{Belongs, Position, Switch, SwitchData};
use kit::tabs::{TabData, Tabs};
use kit::text_field::TextField;
use kit::theme::{TextStyled as _, palette};
use kit::tip::Tip;
use kit::tokens::{self, Hue, TextSpec, space, text};
use kit::{Art, Sign, art, sign};

use sample::Instead;

use crate::charts;
use crate::demo::{self, Demo};
use crate::levels;
use crate::parts::{choices, lines, numbers, questions, stand_ins, toasts};
use crate::playing;
use crate::sound;

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// What a hand does before the picture is taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Holds Alt until the keys light up.
    Alt,
    /// Rests the pointer here until a tooltip shows.
    Point(f32, f32),
}

type Plain = fn(&mut Window, &mut App) -> AnyView;

/// Something to look at.
#[derive(Clone)]
pub struct Scene {
    /// Its name, also that of its picture.
    pub name: SharedString,
    /// The size of its window.
    pub size: Size<Pixels>,
    /// Makes its view.
    pub build: Build,
    /// What is done with it once it is there.
    pub steps: Vec<Step>,
}

/// Every scene.
pub fn scenes() -> Vec<Scene> {
    let scene = |name: &'static str, width, height, build: Plain| Scene {
        name: name.into(),
        size: size(px(width), px(height)),
        build: Rc::new(build),
        steps: Vec::new(),
    };
    let parts = vec![
        scene("frame", 1040., 815., |_, cx| cx.new(Demo::new).into()),
        scene("frame-folded", 453., 815., |_, cx| {
            demo(cx, |demo| demo.folded = true)
        }),
        // Too narrow for a page: the list stands alone though a page is given.
        scene("frame-narrow", 600., 400., |_, cx| cx.new(Demo::new).into()),
        scene("frame-lit", 1040., 500., |_, cx| {
            demo(cx, |demo| demo.lit = true)
        }),
        scene("frame-over", 1040., 500., |_, cx| view(cx, question)),
        scene("frame-empty", 453., 300., |_, cx| view(cx, empty)),
        scene("rows", 453., 730., |_, cx| view(cx, rows)),
        scene("buttons", 760., 700., |_, cx| view(cx, buttons)),
        scene("switches", 400., 180., |_, cx| view(cx, switches)),
        scene("tabs", 640., 150., |_, cx| view(cx, tabs)),
        scene("status", 640., 480., |_, cx| view(cx, status)),
        scene("fields", 620., 640., fields),
        scene("numbers", 620., 620., |_, cx| view(cx, numbers)),
        scene("choices", 620., 540., |_, cx| view(cx, choices)),
        scene("lines", 620., 520., |_, cx| view(cx, lines)),
        scene("artwork", 1080., 880., |_, cx| view(cx, playing::artwork)),
        scene("seeks", 590., 770., |_, cx| view(cx, playing::seeks)),
        scene("clocks", 590., 790., |_, cx| view(cx, playing::clocks)),
        scene("players", 453., 500., |_, cx| view(cx, playing::players)),
        scene("charts", 620., 700., |_, cx| view(cx, charts::charts)),
        scene("marks", 500., 390., |_, cx| view(cx, charts::marks)),
        scene("histories", 620., 860., |_, cx| view(cx, levels::histories)),
        scene("levels", 620., 620., |_, cx| view(cx, levels::levels)),
        scene("lanes", 580., 800., |_, cx| view(cx, levels::lanes)),
        scene("picker", 453., 720., |_, cx| view(cx, charts::picker)),
        scene("fans", 1040., 1040., |_, cx| view(cx, sound::fans)),
        scene("seats", 400., 640., |_, cx| view(cx, sound::seats)),
        scene("doubts", 453., 340., |_, cx| view(cx, sound::doubts)),
        scene("questions", 900., 470., |_, cx| view(cx, questions)),
        scene("toasts", 430., 420., |_, cx| view(cx, toasts)),
        scene("stand-ins", 1040., 815., |_, cx| view(cx, stand_ins)),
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
        scene("signs", 720., 560., |_, cx| view(cx, signs)),
        scene("colours", 720., 420., |_, cx| view(cx, colours)),
        scene("type", 560., 560., |_, cx| view(cx, type_scale)),
    ];
    let states = sample::SCENES
        .into_iter()
        .map(|name| state(name, Instead::new()));
    let media = media::SCENES
        .into_iter()
        .map(|name| media_state(name, Instead::new()));
    let time = time_weather::SCENES
        .into_iter()
        .map(|name| time_state(name, Instead::new()));
    let audio = audio::SCENES
        .into_iter()
        .map(|name| audio_state(name, Instead::new()));
    let battery = battery::SCENES
        .into_iter()
        .chain(battery::MORE)
        .map(|name| battery_state(name, Instead::new()));
    let low = ["main", "care", "energy", "blocked", "twohealth", "critical"].map(battery_low);
    let battery = battery.chain(low);
    let panels = states.chain(media).chain(time).chain(battery).chain(audio);
    parts.into_iter().chain(panels).collect()
}

/// A state of the Battery panel, as a scene.
pub fn battery_state(name: &'static str, instead: Instead) -> Scene {
    Scene {
        name: format!("state-battery-{name}").into(),
        size: panel_size(name == "shut"),
        build: Rc::new(move |_, cx| battery::open(name, instead.clone(), cx).into()),
        // The tip shows as much of the reason as is kept.
        steps: if name == "blockedlong" {
            vec![Step::Point(800., 706.)]
        } else {
            Vec::new()
        },
    }
}

/// The same on a screen that is only 720 high: the picture gets smaller, not the controls.
fn battery_low(name: &'static str) -> Scene {
    let mut scene = battery_state(name, Instead::new());
    scene.name = format!("low-battery-{name}").into();
    scene.size.height = px(656.);
    scene
}

/// A state of the Audio panel, as a scene.
pub fn audio_state(name: &'static str, instead: Instead) -> Scene {
    let narrow = matches!(name, "collapsed" | "search");
    Scene {
        name: format!("state-audio-{name}").into(),
        size: panel_size(narrow),
        build: Rc::new(move |_, cx| audio::open(name, instead.clone(), cx).into()),
        steps: Vec::new(),
    }
}

/// A state of the Time and weather panel, as a scene.
pub fn time_state(name: &'static str, instead: Instead) -> Scene {
    let narrow = matches!(name, "collapsed" | "found");
    Scene {
        name: format!("state-time-{name}").into(),
        size: panel_size(narrow),
        build: Rc::new(move |_, cx| time_weather::open(name, instead.clone(), cx).into()),
        steps: Vec::new(),
    }
}

/// A state of the Media panel, as a scene.
pub fn media_state(name: &'static str, instead: Instead) -> Scene {
    let narrow = matches!(name, "collapsed" | "other" | "search");
    Scene {
        name: format!("state-media-{name}").into(),
        size: panel_size(narrow),
        build: Rc::new(move |_, cx| media::open(name, instead.clone(), cx).into()),
        steps: Vec::new(),
    }
}

/// The size of a panel, or of its list alone.
fn panel_size(narrow: bool) -> Size<Pixels> {
    let width = if narrow {
        tokens::size::LIST_WIDTH
    } else {
        tokens::size::PANEL_WIDTH
    };
    size(width, tokens::size::PANEL_HEIGHT)
}

/// A state of the sample panel, as a scene. `instead` has other words for it.
pub fn state(name: &'static str, instead: Instead) -> Scene {
    let narrow = matches!(name, "shut" | "solo" | "log");
    Scene {
        name: format!("state-{name}").into(),
        size: panel_size(narrow),
        build: Rc::new(move |_, cx| sample::open(name, instead.clone(), cx)),
        steps: if name == "alt" {
            // On the button that drops the thing.
            vec![Step::Alt, Step::Point(931., 116.)]
        } else {
            Vec::new()
        },
    }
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

fn demo(cx: &mut App, change: impl FnOnce(&mut Demo)) -> AnyView {
    let view = cx.new(|cx| {
        let mut demo = Demo::new(cx);
        change(&mut demo);
        demo
    });
    view.into()
}

/// A plain ground with things under each other.
pub(crate) fn sheet(cx: &App) -> gpui::Div {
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

/// A place for one of several things of which a panel has one only, so that they are
/// not taken for the same.
pub(crate) fn apart(at: usize) -> gpui::Stateful<gpui::Div> {
    div().id(("one", at)).flex().flex_col().flex_none()
}

pub(crate) fn line() -> gpui::Div {
    div().flex().flex_none().items_center().gap(space::GAP)
}

fn rows(_: &mut Window, cx: &mut App) -> AnyElement {
    let mut rows = demo::rows();
    for (at, row) in rows.iter_mut().enumerate().skip(3) {
        row.tick = Some(at % 2 == 0);
    }
    rows.extend([
        RowData {
            fact: Fact::Ends(Ends {
                words: "3 h left".into(),
                tone: Tone::Warn,
                value: "64%".into(),
                ..Ends::default()
            }),
            ..RowData::new(9, Art::Battery, Hue::Sage, "Example battery")
        },
        RowData {
            fact: Fact::Ends(Ends {
                words: "at 20%".into(),
                faint: true,
                key: "K".into(),
                ..Ends::default()
            }),
            ..RowData::new(10, Art::Padlock, Hue::Steel, "Example lock")
        },
    ]);
    let list = List::new(demo::items(&rows), &ScrollHandle::new(), &Reporter::none());
    // Row 8 is chosen without its page, row 1 with it in the scene `frame`.
    let list = list.chosen(Some(8), false);
    sheet(cx).p_0().child(list).into_any_element()
}

fn buttons(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let states = |line: u32| {
        let data = |at, name: &'static str| {
            let name = match line {
                0 => name.into(),
                line => format!("{name} {line}"),
            };
            ButtonData::new(line * 10 + at, Sign::Play, name).key("P")
        };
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
                asleep: Some(because!("Not now").into()),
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
        Place::Shelf,
        Place::Pick,
        Place::Flat,
        Place::Cancel,
        Place::Act,
    ];
    let lines = places.into_iter().enumerate().map(|(at, place)| {
        let states = states(at as u32).into_iter();
        line().children(states.map(|data| {
            let enter = place == Place::Main;
            Button::new(data, place, &none).enter(enter)
        }))
    });
    let ink = palette(cx).ink;
    let marks = line()
        .child(
            Button::new(
                ButtonData::new(100, Sign::Play, "Lit").key("Alt P"),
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
    let mut switches = |asleep: Option<Because>, key: Option<&'static str>| {
        let positions = [Position::Off, Position::On, Position::Mixed];
        line().children(positions.map(|position| {
            id += 1;
            let name = format!("Example {id}");
            let data = SwitchData {
                id,
                belongs: Belongs::Field,
                name: name.into(),
                position,
                asleep: asleep.map(Into::into),
                key: key.map(Into::into),
                sign: None,
                lit: false,
            };
            Switch::new(data, &none)
        }))
    };
    sheet(cx)
        .child(switches(None, None))
        .child(switches(None, Some("W")))
        .child(switches(Some(because!("Not now")), None))
        .into_any_element()
}

fn tabs(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    // Only the signs of the tabs are seen.
    let others = demo::tabs().into_iter().map(|tab| TabData {
        id: tab.id + 10,
        name: format!("{} elsewhere", tab.name).into(),
        ..tab
    });
    let others = Tabs::new(others.collect(), Some(13), &none);
    sheet(cx)
        .child(Tabs::new(demo::tabs(), Some(1), &none).key("Ctrl Tab", false))
        .child(others.key("Ctrl Tab", true))
        .into_any_element()
}

fn status(_: &mut Window, cx: &mut App) -> AnyElement {
    let enter = |name: &'static str, asleep: Option<Because>| {
        let name = name.into();
        let asleep = asleep.map(Into::into);
        Some(Enter { name, asleep })
    };
    let data = |text: &'static str, tone| StatusData {
        text: text.into(),
        tone,
        ..Default::default()
    };
    let all = [
        StatusData {
            enter: enter("Connect", None),
            hints: vec![("/".into(), "Search".into()), ("?".into(), "Keys".into())],
            ..data("Nothing special", Tone::Plain)
        },
        data("It worked", Tone::Ok),
        StatusData {
            enter: enter("Do it", Some(because!("Nothing is chosen"))),
            ..data("Press again to forget the example", Tone::Warn)
        },
        StatusData {
            share: Some(0.6),
            ..data("Taking it back in 6 s", Tone::Warn)
        },
        StatusData {
            enter: enter("Try again", None),
            ..data(
                "The example did not answer, and this sentence is far too long to fit beside what Enter does",
                Tone::Error,
            )
        },
        StatusData {
            strong: 1,
            fit: Some((text::STATUS, 84)),
            ..data("3 of 9 picked, in narrower letters", Tone::Plain)
        },
        data("Still at work", Tone::Busy),
        data("Not while it is connected", Tone::Why),
    ];
    // A panel has one of them, so they have to be kept apart here.
    let all = all.into_iter().zip(0_usize..);
    let all = all.map(|(data, at)| apart(at).child(Status::new(data)));
    sheet(cx).children(all).into_any_element()
}

struct Fields {
    texts: Vec<Entity<TextField>>,
}

/// The names of the fields with a text, whether the marker is on them, whether they are being
/// edited, and what stands in their way.
const FIELDS: [(&str, bool, bool, Trouble); 7] = [
    ("At rest", false, false, Trouble::None),
    ("Marked", true, false, Trouble::None),
    ("Editing", false, true, Trouble::None),
    ("Invalid", false, true, Trouble::Invalid),
    ("Saving", false, false, Trouble::Saving),
    ("Waiting", false, false, Trouble::Waiting),
    ("Failed", true, false, Trouble::Failed),
];

fn fields(window: &mut Window, cx: &mut App) -> AnyView {
    let texts = [
        "As it was saved",
        "Marked",
        "Being edited",
        "not valid!",
        "Being saved",
        "Waits for its turn",
        "Not saved",
    ];
    let names = FIELDS.map(|(name, ..)| name);
    let mut names = names.into_iter();
    let texts = texts.map(|text| {
        let name = names.next().unwrap_or_default();
        cx.new(|cx| {
            let mut field = TextField::new(cx).name(name);
            field.set_text(text, cx);
            field
        })
    });
    let edited = texts[2].focus_handle(cx);
    window.focus(&edited, cx);
    let texts = texts.into();
    cx.new(|_| Fields { texts }).into()
}

pub(crate) fn field(id: u32, name: &'static str, shape: FieldShape) -> FieldData {
    FieldData {
        id,
        sign: Sign::Edit,
        name: name.into(),
        marked: false,
        editing: false,
        trouble: Trouble::None,
        asleep: None,
        shape,
        words: None,
    }
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let none = Reporter::none();
        let boxes = FIELDS.into_iter().zip(&self.texts).enumerate();
        let boxes = boxes.map(|(at, ((name, marked, editing, trouble), field))| {
            let data = FieldData {
                marked,
                editing,
                trouble,
                ..self::field(at as u32, name, FieldShape::Box)
            };
            FieldRow::new(data, field.clone(), &none)
        });
        let switch = |id, name: &'static str, asleep: Option<Because>| {
            let data = SwitchData {
                id,
                belongs: Belongs::Field,
                name: name.into(),
                position: Position::On,
                asleep: asleep.map(Into::into),
                key: None,
                sign: None,
                lit: false,
            };
            Switch::new(data, &none)
        };
        let absent = because!("It is not there");
        let others = [
            FieldRow::new(
                FieldData {
                    words: Some("198.51.100.7".into()),
                    ..field(20, "A bare value", FieldShape::Bare)
                },
                div().child("198.51.100.7"),
                &none,
            ),
            FieldRow::new(
                FieldData {
                    marked: true,
                    ..field(21, "At the end, with a long name", FieldShape::End)
                },
                switch(21, "At the end, with a long name", None),
                &none,
            ),
            FieldRow::new(
                FieldData {
                    asleep: Some(absent.into()),
                    ..field(22, "Does not apply", FieldShape::End)
                },
                switch(22, "Does not apply", Some(absent)),
                &none,
            ),
        ];
        sheet(cx)
            .child(Card::default().children(boxes))
            .child(Card::default().children(others))
    }
}

struct Texts(Vec<Entity<TextField>>);

/// What is done with a text before it is looked at.
type Change = fn(&mut TextField, &mut Window, &mut Context<TextField>);

/// The text field alone; `active` says which one has the caret.
fn texts(window: &mut Window, cx: &mut App, active: Option<usize>) -> AnyView {
    let mut field = |name: &'static str, change: Change| {
        cx.new(|cx| {
            let mut field = TextField::new(cx).name(name).placeholder("Placeholder");
            change(&mut field, window, cx);
            field
        })
    };
    let mut texts = vec![
        field("Empty", |_, _, _| {}),
        field("Selected", |field, _, cx| {
            field.set_text("some words selected", cx);
            field.select(5..10, cx);
        }),
        field("Composing", |field, window, cx| {
            field.set_text("before after", cx);
            field.select(7..7, cx);
            field.replace_and_mark_text_in_range(None, "composed", Some(4..4), window, cx);
        }),
    ];
    texts.push(cx.new(|cx| {
        let mut field = TextField::new(cx).name("Secret").secret();
        field.set_text("example secret", cx);
        field.select(0..7, cx);
        field
    }));
    texts.push(cx.new(|cx| {
        let mut field = TextField::new(cx).name("Long");
        let long = "a line that is much longer than the box it stands in, up to here";
        field.set_text(long, cx);
        field.select(usize::MAX..usize::MAX, cx);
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
        tile: Tile::Icon(Art::Disk.into(), Hue::Sand),
        name: "A name of more than twenty-four letters is set smaller and may take two lines before it is cut off at the end".into(),
        state: Some("Mounted".into()),
 lamp: Some(Tone::Ok),
        main: Some(ButtonData {
            asleep: Some(because!("Not now").into()),
            ..ButtonData::new(1, Sign::Open, "Open").key("O")
        }),
        enter: false,
        seats: demo::seats(),
        brief: false,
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
    let search = window.use_keyed_state("search", cx, |_, cx| {
        let mut field = TextField::new(cx).name("Search").spec(text::SEARCH);
        field.set_text("no such thing", cx);
        field
    });
    let head = ListHead {
        search,
        editing: true,
        asleep: None,
        inside: Vec::new(),
        switch: None,
        buttons: Vec::new(),
        busy: true,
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
