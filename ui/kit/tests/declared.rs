//! What components say of themselves, and what assistive technology hears of it.

use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, Styled as _, TestAppContext, Window, div, px,
};
use kit::address::{Address, AddressData};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chart::{Area, Chart, ChartData, Drawing, Fitted};
use kit::chip::{Badge, Chip};
use kit::choice::{Arrangement, Choice, ChoiceData, OptionData, Reel};
use kit::declare::{Component, Described, Kind, Reports, State, Typed, components};
use kit::field_row::{Card, FieldData, FieldRow, FieldShape, Marker, Trouble};
use kit::frame::Frame;
use kit::head::{ListHead, PageBody, PageHead, Tile};
use kit::lane::{Handle, Handles, Lane, LaneData, Ruler, Shown};
use kit::lines::{
    ClockLine, Figures, KeyPart, KeysLine, Known, KnownLine, LogLine, Note, ReadLine,
};
use kit::list::{Item, List};
use kit::page::{Gauge, Gauges, Nothing, PageBones, PagePicture, Picked, Shelf, Stand, StandIn};
use kit::picture::{Artwork, Cover};
use kit::question::{Picture, Question};
use kit::reason::Reason;
use kit::ring::Ring;
use kit::row::{Chosen, Heading, Row, RowData, Work};
use kit::scroll::ScrollArea;
use kit::seam::{Id, Part, Reporter, Spot};
use kit::seek::{Seek, SeekData, SeekMark};
use kit::sheet::{Sheet, SheetCard};
use kit::slider::{End, Pair, PairData, Slider, SliderData};
use kit::status::{Status, StatusData, Tone};
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Position, Switch, SwitchData};
use kit::tabs::{Mark, TabData, Tabs};
use kit::text_field::TextField;
use kit::tiles::{Strip, TileData, Tiles};
use kit::tip::Tip;
use kit::toast::{Toast, ToastData};
use kit::tokens::Hue;
use kit::vessel::{Grips, GripsData, Vessel, VesselData};
use kit::{Art, Sign};

type Draw = dyn Fn(&Reporter, &mut App) -> Vec<AnyElement>;

struct Stage(Box<Draw>);

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = (self.0)(&Reporter::none(), cx);
        div().size_full().flex().flex_col().children(drawn)
    }
}

/// What a screen reader is told of these, one line for each thing, further in for what
/// is inside another.
fn told(
    cx: &mut TestAppContext,
    draw: impl Fn(&Reporter, &mut App) -> Vec<AnyElement> + 'static,
) -> Vec<String> {
    fn walk(nodes: &serde_json::Value, id: &str, depth: usize, lines: &mut Vec<String>) {
        let node = &nodes[id];
        let said = |key: &str| {
            let value = &node["aria"][key];
            let words = match value.as_str() {
                Some(words) => words.to_owned(),
                None => value.to_string(),
            };
            (!value.is_null()).then(|| format!(" {key}={words}"))
        };
        let role = node["aria"]["role"].as_str().unwrap();
        let rest = ["label", "value", "description", "toggled", "selected"];
        let rest: String = rest.into_iter().filter_map(said).collect();
        if depth > 0 {
            lines.push(format!("{}{role}{rest}", "  ".repeat(depth - 1)));
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(nodes, child.as_str().unwrap(), depth + 1, lines);
        }
    }
    cx.update(|cx| kit::init(cx).unwrap());
    let (_, cx) = cx.add_window_view(|_, _| Stage(Box::new(draw)));
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json());
    let tree: serde_json::Value = serde_json::from_str(&tree.unwrap()).unwrap();
    let mut lines = Vec::new();
    walk(
        &tree["nodes"],
        tree["root"].as_str().unwrap(),
        0,
        &mut lines,
    );
    lines
}

fn switch(id: u32, position: Position) -> SwitchData {
    SwitchData {
        part: Part::Field(id, Spot::Whole),
        name: "Wi-Fi".into(),
        position,
        asleep: None,
        key: None,
        sign: None,
        lit: false,
    }
}

#[test]
fn a_switch_says_how_it_stands_and_what_it_reports() {
    let said = Switch::describe(&switch(7, Position::Mixed));
    let kind = Kind::Switch {
        name: "Wi-Fi".into(),
        position: Position::Mixed,
    };
    let part = Part::Field(7, Spot::Whole);
    assert_eq!(said, Described::new(kind).reports(Reports::Press(part)));
}

#[gpui::test]
fn a_switch_is_told_with_its_name_and_position(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let all = [
            Position::Off,
            Position::On,
            Position::Mixed,
            Position::Unknown,
        ];
        let all = all.into_iter().zip(1..);
        all.map(|(position, id)| Switch::new(switch(id, position), reporter).into_any_element())
            .collect()
    });
    assert_eq!(
        told,
        [
            "Switch label=Wi-Fi toggled=False",
            "Switch label=Wi-Fi toggled=True",
            "Switch label=Wi-Fi description=On for some toggled=Mixed",
            "Switch label=Wi-Fi description=Not known toggled=Mixed",
        ]
    );
}

#[gpui::test]
fn a_switch_that_sleeps_is_told_with_its_reason(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let asleep = SwitchData {
            asleep: Some(because!("No city found").into()),
            ..switch(1, Position::Off)
        };
        vec![Switch::new(asleep, reporter).into_any_element()]
    });
    let wanted = "Switch label=Wi-Fi description=No city found toggled=False";
    assert_eq!(told, [wanted]);
}

#[gpui::test]
fn a_button_is_told_with_its_reason(cx: &mut TestAppContext) {
    let held = ButtonData {
        on: Some(true),
        busy: true,
        danger: true,
        ..ButtonData::new(3, Sign::Mic, "Listen")
    };
    let said = Button::describe(&held);
    assert_eq!(said.states, [State::Busy, State::Danger]);
    assert_eq!(said.reports, Reports::Press(Part::Command(3)));
    let told = told(cx, |reporter, _| {
        let asleep = ButtonData {
            asleep: Some(because!("Not now").into()),
            ..ButtonData::new(1, Sign::Play, "Play")
        };
        let held = ButtonData {
            on: Some(false),
            busy: true,
            danger: true,
            ..ButtonData::new(2, Sign::Mic, "Listen")
        };
        let all = [asleep, held].map(|it| Button::new(it, Place::Seat, reporter));
        all.map(IntoElement::into_any_element).into()
    });
    assert_eq!(
        told,
        [
            "Button label=Play description=Not now",
            "Button label=Listen description=Busy toggled=False"
        ]
    );
}

fn tabs(reporter: &Reporter) -> Tabs {
    let tab = |id, name: &'static str| TabData {
        id,
        sign: Sign::Tag,
        name: name.into(),
        key: None,
        mark: None,
        asleep: None,
    };
    let second = TabData {
        mark: Some(Mark::Unsaved),
        ..tab(2, "Settings")
    };
    let third = TabData {
        asleep: Some(because!("Pick one first").into()),
        mark: Some(Mark::Error),
        ..tab(3, "About")
    };
    Tabs::new(vec![tab(1, "Main"), second, third], Some(1), reporter)
}

#[gpui::test]
fn the_tabs_say_which_is_open_and_which_sleeps(cx: &mut TestAppContext) {
    let said = Tabs::describe(&tabs(&Reporter::none()));
    let second = said.at(Part::Tab(2));
    let kind = Kind::Tab {
        name: "Settings".into(),
        open: false,
        at: 2,
        of: 3,
    };
    assert_eq!(
        (&second.kind, &second.states[..]),
        (&kind, &[State::Unsaved][..])
    );
    assert_eq!(said.at(Part::Tab(3)).states, [State::Failed]);
    let told = told(cx, |reporter, _| vec![tabs(reporter).into_any_element()]);
    assert_eq!(
        told,
        [
            "TabList",
            "  Tab label=Main selected=true",
            "  Tab label=Settings description=Not saved selected=false",
            "  Tab label=About description=Failed · Pick one first selected=false",
        ]
    );
}

fn choice() -> ChoiceData {
    let option = |id, name: &'static str, asleep| OptionData {
        id,
        icon: None,
        name: name.into(),
        asleep,
    };
    ChoiceData {
        id: 7,
        name: "Mode".into(),
        asleep: None,
        options: vec![
            option(1, "Quiet", None),
            option(2, "Loud", None),
            option(3, "Off", Some(because!("Nothing plays").into())),
        ],
        chosen: Some(1),
        wanted: Some(2),
        editing: true,
        arrangement: Arrangement::Line,
    }
}

fn tiles(reporter: &Reporter) -> Tiles {
    let tile = |id, name: &'static str| TileData {
        id,
        name: name.into(),
        strip: Strip {
            cover: Cover::Sign(Sign::Play),
            buttons: Vec::new(),
        },
        asleep: None,
    };
    Tiles {
        id: 8,
        name: "Buttons".into(),
        asleep: None,
        tiles: vec![tile(1, "Tracks"), tile(2, "Seconds")],
        chosen: Some(2),
        editing: false,
        reporter: reporter.clone(),
    }
}

#[gpui::test]
fn one_of_several_is_told_the_same_way_however_it_is_drawn(cx: &mut TestAppContext) {
    let said = Choice::describe(&choice());
    assert_eq!(said, Reel::describe(&choice()));
    assert_eq!(said.states, [State::Editing]);
    let option = |id| said.at(Part::Field(7, Spot::Option(id)));
    assert_eq!(option(2).states, [State::Wanted]);
    assert_eq!(option(3).asleep, Some(because!("Nothing plays").into()));
    assert_eq!(Tiles::describe(&tiles(&Reporter::none())).parts.len(), 2);

    let told = told(cx, |reporter, _| {
        let reel = ChoiceData { id: 9, ..choice() };
        vec![
            Choice::new(choice(), reporter).into_any_element(),
            Reel::new(reel, 3, &ScrollHandle::new(), reporter).into_any_element(),
            tiles(reporter).into_any_element(),
        ]
    });
    let options = [
        "RadioGroup label=Mode",
        "  RadioButton label=Quiet toggled=True",
        "  RadioButton label=Loud description=Asked for, not saved toggled=False",
        "  RadioButton label=Off description=Nothing plays toggled=False",
    ];
    assert_eq!(told[..4], options);
    assert_eq!(told[4..8], options);
    let tiles = [
        "RadioGroup label=Buttons",
        "  RadioButton label=Tracks toggled=False",
        "  RadioButton label=Seconds toggled=True",
    ];
    assert_eq!(told[8..], tiles);
}

fn slider() -> SliderData {
    SliderData {
        id: 1,
        name: "Loudness".into(),
        asleep: None,
        share: 0.5,
        shares: vec![0.2, 0.5],
        value: "50%".into(),
        editing: true,
    }
}

fn pair() -> PairData {
    PairData {
        id: 2,
        name: "Charge".into(),
        asleep: None,
        lower: 0.2,
        upper: 0.8,
        values: ["20%".into(), "80%".into()],
        least: 0.3,
        forbidden: 0.,
        held: Some(End::Lower),
        ticks: Vec::new(),
    }
}

fn seek(mark: SeekMark) -> SeekData {
    SeekData {
        id: 3,
        name: "Place".into(),
        asleep: None,
        value: "1:20".into(),
        length: Some("4:00".into()),
        share: Some(0.3),
        mark,
        lit: true,
        ticks: Vec::new(),
    }
}

#[gpui::test]
fn a_value_on_a_line_is_told_in_words(cx: &mut TestAppContext) {
    let states = Slider::describe(&slider()).states;
    assert_eq!(states, [State::Editing, State::Mixed]);
    assert_eq!(Pair::describe(&pair()).states, [State::Editing]);
    let states = |mark| Seek::describe(&seek(mark)).states;
    assert_eq!(states(SeekMark::Here), []);
    assert_eq!(states(SeekMark::Aim(0.5)), [State::Editing]);
    assert_eq!(states(SeekMark::Asked(0.5)), [State::Busy]);
    let told = told(cx, |reporter, _| {
        vec![
            Slider::new(slider(), reporter).into_any_element(),
            Pair::new(pair(), reporter).into_any_element(),
            Seek::new(seek(SeekMark::Here), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Slider label=Loudness value= description=Several values",
            "Slider label=Charge value=20% to 80%",
            "Slider label=Place value=1:20",
        ]
    );
}

fn lane(id: Id, asleep: Option<Reason>, shown: Shown) -> LaneData {
    LaneData {
        id,
        name: format!("Idle {id}").into(),
        value: "30 min, 2 h".into(),
        asleep,
        sign: Sign::Cell,
        shown,
    }
}

fn handles() -> Handles {
    let handle = |at, name: &'static str| Handle {
        at,
        name: name.into(),
        wrong: false,
        held: false,
    };
    Handles {
        ruler: Ruler {
            stops: &[(0, 0.), (60, 50.)],
            last: (600, 90.),
        },
        parts: [Hue::Sage, Hue::Lilac, Hue::Teal].map(|hue| (Sign::Clock, hue.rgba())),
        first: handle(30, "30 min"),
        second: Some(handle(120, "2 h")),
        aside: None,
    }
}

/// Also when it is the same as another line, and only its edge is drawn.
#[gpui::test]
fn a_line_with_two_handles_is_one_value(cx: &mut TestAppContext) {
    let same = || Some(because!("Same as on battery").into());
    let said = Lane::describe(&lane(1, same(), Shown::Empty(Sign::Linked)));
    assert_eq!(said.asleep, same());
    assert_eq!(said.reports, Reports::Press(Part::Field(1, Spot::Whole)));
    let tracks: Vec<_> = said.parts.iter().map(|it| it.reports).collect();
    assert_eq!(tracks, [Reports::Picture(1)]);
    assert_eq!(said.states, []);
    let mut held = handles();
    held.first.held = true;
    let held = lane(1, None, Shown::Handles(Box::new(held)));
    assert_eq!(Lane::describe(&held).states, [State::Editing]);
    let told = told(cx, move |reporter, _| {
        let all = [
            lane(1, None, Shown::Handles(Box::new(handles()))),
            lane(2, same(), Shown::Empty(Sign::Linked)),
        ];
        let all = all.map(|it| Lane::new(it, reporter).into_any_element());
        all.into()
    });
    assert_eq!(
        told,
        [
            "Slider label=Idle 1 value=30 min, 2 h",
            "Slider label=Idle 2 value=30 min, 2 h description=Same as on battery",
        ]
    );
}

/// The picture has the charge, and each field on it its own value, once.
#[gpui::test]
fn a_battery_and_what_is_set_on_it_are_told_apart(cx: &mut TestAppContext) {
    let low = |asleep| {
        let place = |top: f32| Area {
            left: 10.,
            top,
            right: 30.,
            bottom: top + 20.,
        };
        GripsData {
            id: 7,
            name: "Low level".into(),
            value: "20%".into(),
            asleep,
            editing: true,
            seat: place(0.),
            places: vec![place(100.), place(200.)],
            whole: (300., 600.),
        }
    };
    let said = Grips::describe(&low(None));
    assert_eq!(said.states, [State::Editing]);
    assert_eq!(said.reports, Reports::Press(Part::Field(7, Spot::Whole)));
    assert_eq!(said.parts.len(), 2);
    let pieces = said.parts.iter().all(|it| {
        let is_piece = matches!(it.reports, Reports::Piece { id: 7, .. });
        is_piece && it.kind == Kind::Track
    });
    assert!(pieces, "{said:?}");
    let told = told(cx, move |reporter, _| {
        let vessel = VesselData {
            name: "Charge".into(),
            value: "64%".into(),
            charge: 64,
            ..VesselData::default()
        };
        let asleep = Some(because!("Nobody knows it").into());
        vec![
            Vessel::new(vessel).into_any_element(),
            Grips::new(low(asleep), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Image label=Charge value=64%",
            "Slider label=Low level value=20% description=Nobody knows it",
        ]
    );
}

fn stepper() -> StepperData {
    StepperData {
        id: 4,
        name: "Sleeps in".into(),
        asleep: None,
        value: "15".into(),
        unit: " min".into(),
        invalid: false,
        editing: false,
        fresh: false,
    }
}

fn address() -> AddressData {
    AddressData {
        id: 5,
        name: "Its net".into(),
        asleep: None,
        parts: ["192", "0", "2", "700", "24"].map(Into::into),
        network: 24,
        held: Some(2),
        wrong: Some(3),
    }
}

#[gpui::test]
fn a_number_and_an_address_name_their_parts(cx: &mut TestAppContext) {
    let said = Address::describe(&address());
    let states = |at| said.at(Part::Field(5, Spot::Part(at))).states;
    assert_eq!(states(2), [State::Editing]);
    assert_eq!(states(3), [State::Invalid]);
    let told = told(cx, |reporter, _| {
        vec![
            Stepper::new(stepper(), reporter).into_any_element(),
            Address::new(address(), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "SpinButton label=Sleeps in value=15 min",
            "  Button label=Sleeps in: less",
            "  Button label=Sleeps in: more",
            "Group label=Its net value=192.0.2.700/24",
            "  SpinButton label=Its net: number 1 value=192",
            "  SpinButton label=Its net: number 2 value=0",
            "  SpinButton label=Its net: number 3 value=2",
            "  SpinButton label=Its net: number 4 value=700 description=Not valid",
            "  SpinButton label=Its net: length value=24",
        ]
    );
}

fn field(trouble: Trouble, marker: Marker) -> FieldData {
    FieldData {
        id: 6,
        sign: Sign::Tag,
        name: "Its name".into(),
        marker,
        trouble,
        asleep: None,
        shape: FieldShape::Box,
        words: None,
    }
}

/// A field that is a part of a larger picture lies over all of it, and so over the others.
#[gpui::test]
fn a_field_on_a_larger_picture_reports_nothing_itself(cx: &mut TestAppContext) {
    let free = || FieldData {
        shape: FieldShape::Free(20., 40.),
        ..field(Trouble::Failed, Marker::On)
    };
    let said = FieldRow::describe(&free());
    assert_eq!(said.reports, Reports::Nothing);
    assert_eq!(said.states, [State::Marked, State::Failed]);
    let only = FieldData {
        shape: FieldShape::Only,
        ..field(Trouble::None, Marker::None)
    };
    let said = FieldRow::describe(&only).reports;
    assert_eq!(said, Reports::Press(Part::Field(6, Spot::Whole)));
    let told = told(cx, move |reporter, _| {
        let row = FieldRow::new(free(), div(), reporter).into_any_element();
        vec![div().relative().size_full().child(row).into_any_element()]
    });
    assert_eq!(told, ["Status label=Its name: Not saved"]);
}

#[gpui::test]
fn what_stands_in_a_field_or_the_search_is_told_and_not_what_is_around_it(cx: &mut TestAppContext) {
    let said = FieldRow::describe(&field(Trouble::Failed, Marker::On));
    assert_eq!(said.states, [State::Marked, State::Failed]);
    assert_eq!(said.reports, Reports::Press(Part::Field(6, Spot::Whole)));
    let asleep = FieldData {
        asleep: Some(because!("Nobody is there").into()),
        ..field(Trouble::None, Marker::None)
    };
    let said = FieldRow::describe(&asleep).asleep;
    assert_eq!(said, Some(because!("Nobody is there").into()));
    let told = told(cx, |reporter, cx| {
        let search = cx.new(|cx| TextField::new(cx).label("Search"));
        let secret = cx.new(|cx| {
            let mut field = TextField::new(cx).label("Word").secret();
            field.set_text("abc", cx);
            field
        });
        let head = ListHead {
            search,
            searching: true,
            asleep: None,
            inside: vec![ButtonData::new(1, Sign::Near, "Look again")],
            switch: None,
            buttons: Vec::new(),
            busy: false,
            lit: false,
            reporter: reporter.clone(),
        };
        let said = ListHead::describe(&head);
        assert_eq!(said.at(Part::Search).states, [State::Editing]);
        let failed = field(Trouble::Failed, Marker::None);
        let only_words = FieldData {
            id: 7,
            words: Some("Moss".into()),
            ..field(Trouble::None, Marker::None)
        };
        vec![
            head.into_any_element(),
            FieldRow::new(failed, secret, reporter).into_any_element(),
            FieldRow::new(only_words, div().child("Moss"), reporter).into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "TextInput label=Search value=",
            "Button label=Look again",
            "PasswordInput label=Word value=•••",
            "Status label=Its name: Not saved",
            "Group label=Its name value=Moss",
        ]
    );
}

/// GPUI takes two things for one if their elements have one id, and panics over it in a test.
#[gpui::test]
fn two_of_every_control_stand_side_by_side(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, cx| {
        let mut both = |first: Id| -> Vec<AnyElement> {
            let id = |at| first + at;
            let named = |name: &str| format!("{name} {first}").into();
            let text = cx.new(|cx| TextField::new(cx).label(format!("Text {first}")));
            let of = |at, name: &str, value: AnyElement| {
                let data = FieldData {
                    id: id(at),
                    name: named(name),
                    ..field(Trouble::Saving, Marker::None)
                };
                FieldRow::new(data, value, reporter).into_any_element()
            };
            let choice = |at, name: &str| ChoiceData {
                id: id(at),
                name: named(name),
                ..choice()
            };
            let slider = SliderData {
                id: id(1),
                name: named("Slider"),
                ..slider()
            };
            let pair = PairData {
                id: id(2),
                name: named("Pair"),
                ..pair()
            };
            let seek = SeekData {
                id: id(3),
                name: named("Seek"),
                ..seek(SeekMark::Here)
            };
            let stepper = StepperData {
                id: id(4),
                name: named("Stepper"),
                ..stepper()
            };
            let address = AddressData {
                id: id(5),
                name: named("Address"),
                ..address()
            };
            let tiles = Tiles {
                id: id(8),
                name: named("Tiles"),
                ..tiles(reporter)
            };
            let reel = Reel::new(choice(7, "Reel"), 3, &ScrollHandle::new(), reporter);
            vec![
                of(
                    1,
                    "Slider",
                    Slider::new(slider, reporter).into_any_element(),
                ),
                of(2, "Pair", Pair::new(pair, reporter).into_any_element()),
                of(3, "Seek", Seek::new(seek, reporter).into_any_element()),
                of(
                    4,
                    "Stepper",
                    Stepper::new(stepper, reporter).into_any_element(),
                ),
                of(
                    5,
                    "Address",
                    Address::new(address, reporter).into_any_element(),
                ),
                of(
                    6,
                    "Choice",
                    Choice::new(choice(6, "Choice"), reporter).into_any_element(),
                ),
                of(7, "Reel", reel.into_any_element()),
                of(8, "Tiles", tiles.into_any_element()),
                of(9, "Text", text.into_any_element()),
            ]
        };
        [both(10), both(30)].into_iter().flatten().collect()
    });
    let of = |first: &str| {
        let all = told.iter().filter(|it| it.contains(first));
        all.count()
    };
    // Nine controls, two steps, five numbers, and nine that are being saved.
    assert_eq!((of(" 10"), of(" 30")), (25, 25), "{told:#?}");
}

/// Nothing behind a question can be pressed, so it is not offered either.
#[gpui::test]
fn what_lies_behind_a_question_is_not_told(cx: &mut TestAppContext) {
    let frame = |asks| {
        move |reporter: &Reporter, _: &mut App| {
            let button = |id, name: &str| {
                let data = ButtonData::new(id, Sign::Play, name.to_owned());
                Button::new(data, Place::Seat, reporter)
            };
            let status = StatusData {
                text: "Saved".into(),
                ..StatusData::default()
            };
            let frame = Frame::new(button(1, "Over the list"), button(2, "In it"), status);
            let frame = frame.page(button(3, "On the page"), Some(tabs(reporter)));
            let frame = match asks {
                true => frame.over(button(4, "Yes")),
                false => frame,
            };
            vec![div().h(px(300.)).child(frame).into_any_element()]
        }
    };
    let roles = |told: Vec<String>| {
        let roles = told.iter().map(|it| it.trim().split(' ').next().unwrap());
        roles.map(str::to_owned).collect::<Vec<_>>().join(" ")
    };
    let plain = roles(told(cx, frame(false)));
    assert_eq!(
        plain,
        "Group Button Button Status Button TabList Tab Tab Tab"
    );
    assert_eq!(roles(told(cx, frame(true))), "Group Status Button");
}

/// Not in the description, not when that is printed, and not in what is told.
#[gpui::test]
fn nobody_learns_a_secret_from_what_is_told(cx: &mut TestAppContext) {
    let field = cx.new(|cx| TextField::new(cx).label("Word").secret());
    field.update(cx, |field, cx| field.set_text("Moss7", cx));
    for shown in [false, true] {
        field.update(cx, |field, cx| {
            field.reveal(shown, cx);
            let said = TextField::describe(field);
            let Kind::Text { value, .. } = &said.kind else {
                panic!("a field for text is {:?}", said.kind);
            };
            assert_eq!(*value, Typed::Secret(5));
            assert!(!format!("{said:?}").contains("Moss"), "{said:?}");
        });
        let field = field.clone();
        let told = told(cx, move |_, _| vec![field.clone().into_any_element()]);
        assert_eq!(told, ["PasswordInput label=Word value=•••••"]);
    }
}

fn row(reporter: &Reporter) -> Row {
    let data = RowData {
        tick: Some(true),
        adds: Some(ButtonData::new(9, Sign::Plus, "Save Example disk")),
        work: Some(Work::Running),
        quiet: true,
        note: "the old one".into(),
        buttons: vec![ButtonData::new(5, Sign::Play, "Play")],
        ..RowData::new(2, Art::Disk, Hue::Sand, "Example disk")
    };
    Row::new(data, Chosen::Open, reporter)
}

#[gpui::test]
fn a_row_names_what_can_be_pressed_on_it(cx: &mut TestAppContext) {
    let said = Row::describe(&row(&Reporter::none()).marked(true));
    assert_eq!(said.states, [State::Marked, State::Busy, State::Quiet]);
    assert_eq!(said.reports, Reports::Press(Part::Row(2)));
    let ghost = Row::describe(&row(&Reporter::none()).ghost(true));
    let reports = [&ghost].into_iter().chain(&ghost.parts);
    let reports: Vec<_> = reports.map(|it| it.reports).collect();
    assert_eq!(reports, [Reports::Nothing; 3], "nothing answers on a shade");
    let told = told(cx, |reporter, _| {
        let heading = Heading {
            name: "Near by".into(),
            count: Some("2".into()),
            busy: true,
        };
        vec![heading.into_any_element(), row(reporter).into_any_element()]
    });
    assert_eq!(
        told,
        [
            "Heading label=Near by, 2 description=Busy",
            "ListItem label=Example disk, the old one description=Busy · Out of reach selected=true",
            "  Button label=Save Example disk",
            "    CheckBox label=Pick Example disk, the old one toggled=True",
            "  Button label=Play",
        ]
    );
}

#[gpui::test]
fn a_row_is_told_with_all_that_is_true_of_the_thing(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let plain = |id, name: &'static str| RowData::new(id, Art::Disk, Hue::Sand, name);
        let rows = [
            RowData {
                live: true,
                ..plain(1, "Moss")
            },
            RowData {
                quiet: true,
                ..plain(2, "Fern")
            },
            RowData {
                blocked: true,
                ..plain(3, "Reed")
            },
            RowData {
                gone: true,
                ..plain(4, "Slate")
            },
        ];
        let rows = rows.map(|data| Row::new(data, Chosen::No, reporter));
        rows.map(IntoElement::into_any_element).into()
    });
    assert_eq!(
        told,
        [
            "ListItem label=Moss description=In use selected=false",
            "ListItem label=Fern description=Out of reach selected=false",
            "ListItem label=Reed description=Not allowed selected=false",
            "ListItem label=Slate description=Gone selected=false",
        ]
    );
}

/// What stands in the line is told by itself and knows nothing of it. Only words do not.
#[gpui::test]
fn what_is_wrong_with_a_field_is_told_once(cx: &mut TestAppContext) {
    let all = [
        (Trouble::Invalid, "Not valid", "Not valid"),
        (Trouble::Failed, "Not saved", "Failed"),
        (Trouble::Saving, "Being saved", "Being saved"),
        (Trouble::Waiting, "Waits to be saved", "Waits to be saved"),
    ];
    for (trouble, beside, itself) in all {
        let told = told(cx, move |reporter, _| {
            let control = field(trouble, Marker::None);
            let words = FieldData {
                id: 7,
                name: "Its net".into(),
                words: Some("Moss".into()),
                ..field(trouble, Marker::None)
            };
            let line = |data| FieldRow::new(data, div(), reporter).into_any_element();
            vec![line(control), line(words)]
        });
        let beside = format!("Status label=Its name: {beside}");
        let itself = format!("Group label=Its net value=Moss description={itself}");
        assert_eq!(told, [beside, itself]);
    }
}

#[test]
fn a_list_counts_its_rows_and_not_its_headings() {
    let plain = |id| Item::Row(RowData::new(id, Art::Disk, Hue::Sand, "Example disk"));
    let items = vec![Item::Heading("Near by".into(), None), plain(1), plain(2)];
    let list = List::new(items, &ScrollHandle::new(), &Reporter::none());
    assert_eq!(List::describe(&list).kind, Kind::List { count: 2 });
    let heading = Heading {
        name: "Near by".into(),
        count: None,
        busy: true,
    };
    assert_eq!(Heading::describe(&heading).states, [State::Busy]);
}

#[gpui::test]
fn what_comes_up_says_what_it_is_about(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let status = StatusData {
            text: "Saved".into(),
            whole: Some("Saved for all of them".into()),
            tone: Tone::Ok,
            ..StatusData::default()
        };
        let toast = ToastData {
            id: 1,
            icon: Art::Disk.into(),
            hue: Hue::Sand,
            name: "Example disk".into(),
            age: "now".into(),
            text: "It is full".into(),
            tone: Tone::Warn,
            buttons: Vec::new(),
            share: None,
            marked: true,
        };
        assert_eq!(Toast::describe(&toast).states, [State::Marked]);
        let question = Question {
            picture: Vec::new(),
            text: "Drop it?".into(),
            fields: Vec::new(),
            cancel: None,
            act: None,
            lit: false,
            reporter: reporter.clone(),
        };
        let frame = Frame::new(div(), div(), status.clone());
        vec![
            div().h(px(300.)).child(frame).into_any_element(),
            Toast::new(toast, reporter).into_any_element(),
            question.into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Group",
            "  Status label=Saved for all of them",
            "Alert label=Example disk: It is full",
            "AlertDialog label=Question: Drop it?",
        ]
    );
    let plain = Status::describe(&StatusData {
        text: "Saved".into(),
        ..StatusData::default()
    });
    assert_eq!(plain.kind.name().unwrap(), "Saved");
}

#[gpui::test]
fn a_picture_says_what_it_shows(cx: &mut TestAppContext) {
    let told = told(cx, |reporter, _| {
        let artwork = Artwork {
            cover: Cover::Sign(Sign::Play),
            hue: Hue::Sand,
            faded: true,
            name: "Example song".into(),
        };
        assert_eq!(Artwork::describe(&artwork).states, [State::Gone]);
        let chart = ChartData {
            id: 1,
            name: "Warmth".into(),
            value: "12 to 19 degrees".into(),
            ..ChartData::default()
        };
        vec![
            artwork.into_any_element(),
            div()
                .h(px(80.))
                .child(Chart::new(chart, reporter))
                .into_any_element(),
        ]
    });
    assert_eq!(
        told,
        [
            "Image label=Example song description=Gone",
            "Image label=Warmth value=12 to 19 degrees"
        ]
    );
}

/// A press on any of them is a press on the field.
#[test]
fn what_is_in_a_field_that_does_not_apply_says_why() {
    let why = || Some(because!("Nobody is there").into());
    let tiles = tiles(&Reporter::none());
    let all = [
        Choice::describe(&ChoiceData {
            asleep: why(),
            ..choice()
        }),
        Tiles::describe(&Tiles {
            asleep: why(),
            ..tiles
        }),
        Slider::describe(&SliderData {
            asleep: why(),
            ..slider()
        }),
        Pair::describe(&PairData {
            asleep: why(),
            ..pair()
        }),
        Seek::describe(&SeekData {
            asleep: why(),
            ..seek(SeekMark::Here)
        }),
        Stepper::describe(&StepperData {
            asleep: why(),
            ..stepper()
        }),
        Address::describe(&AddressData {
            asleep: why(),
            ..address()
        }),
    ];
    for said in all {
        let parts = said.parts.iter().filter(|it| it.kind != Kind::Track);
        for it in [&said].into_iter().chain(parts) {
            assert_eq!(it.asleep, why(), "{it:?}");
        }
    }
}

/// A message has words of its own beside its reason.
#[gpui::test]
fn a_reason_takes_no_other_words_away(cx: &mut TestAppContext) {
    let told = told(cx, |_, _| {
        let kind = Kind::Message {
            name: "Example disk".into(),
            text: "It is full".into(),
            tone: Tone::Warn,
        };
        let said = Described::new(kind).asleep(Some(because!("Not now").into()));
        vec![said.put_on(div().id("both"), None).into_any_element()]
    });
    let wanted = "Alert label=Example disk: It is full description=Not now";
    assert_eq!(told, [wanted]);
}

/// The words of something that can only be read, after what they are about.
fn words<C: Component>(data: &C::Data) -> String {
    match C::describe(data).kind {
        Kind::Words { name, text } => match name {
            Some(name) => format!("{name}: {text}"),
            None => text.to_string(),
        },
        kind => panic!("{} is {kind:?}", C::describe(data).component()),
    }
}

#[test]
fn what_can_only_be_read_gives_its_words() {
    let read = ReadLine {
        sign: Sign::Bt,
        name: "Number".into(),
        value: "12".into(),
        name_width: px(100.),
        locked: true,
        end: None,
    };
    assert_eq!(words::<ReadLine>(&read), "Number: 12");
    assert_eq!(ReadLine::describe(&read).states, [State::Locked]);
    let log = LogLine {
        sign: Sign::Bt,
        tone: Tone::Error,
        time: "10:20".into(),
        text: "It stopped".into(),
    };
    assert_eq!(words::<LogLine>(&log), "10:20, It stopped");
    assert_eq!(LogLine::describe(&log).states, [State::Failed]);
    let known = |text: &'static str| Known {
        sign: Sign::Bt,
        text: text.into(),
        keeps: false,
    };
    let known = KnownLine(vec![known("Radio"), known("Live")]);
    assert_eq!(words::<KnownLine>(&known), "Radio, Live");
    let clock = |note: &'static str| ClockLine {
        time: "2:30".into(),
        figures: Figures::Aimed,
        note: note.into(),
        buttons: Vec::new(),
    };
    assert_eq!(words::<ClockLine>(&clock("")), "2:30");
    assert_eq!(words::<ClockLine>(&clock("of 4:00")), "2:30, of 4:00");
    let key = |key: &'static str| KeyPart::Key(key.into());
    let why = Some(because!("Nothing plays").into());
    let keys = KeysLine {
        sign: Sign::Bt,
        name: "In the bar".into(),
        parts: vec![key("A"), KeyPart::Does(Sign::Play, why), key("B")],
    };
    assert_eq!(words::<KeysLine>(&keys), "In the bar: A, B");
    let parts = KeysLine::describe(&keys).parts;
    let asleep = parts.iter().filter_map(|it| it.asleep.as_ref());
    assert_eq!(asleep.count(), 1, "what a key cannot do says why");
    let head = PageHead {
        tile: Tile::Number("2".into()),
        name: "Example disk".into(),
        state: Some(("Full".into(), None)),
        main: None,
        enter: false,
        seats: Vec::new(),
        brief: false,
        lit: false,
        reporter: Reporter::none(),
    };
    assert_eq!(words::<PageHead>(&head), "Example disk: Full");
    let card = SheetCard {
        mark: None,
        title: "Keys".into(),
        content: Vec::new(),
        text: Some("They light up".into()),
    };
    assert_eq!(words::<SheetCard>(&card), "Keys: They light up");
    let sheet = Sheet {
        title: "All keys".into(),
        columns: Vec::new(),
    };
    assert_eq!(words::<Sheet>(&sheet), "All keys");
    let tip = Tip {
        text: "Drop it".into(),
        key: None,
    };
    assert_eq!(words::<Tip>(&tip), "Drop it");
    let nothing = Nothing {
        pieces: Vec::new(),
        text: Some("Nothing yet".into()),
    };
    assert_eq!(words::<Nothing>(&nothing), "Nothing yet");
    let gauges = Gauges(vec![Gauge {
        share: Some(0.5),
        art: Art::Disk,
        value: "50%".into(),
        name: Some("Disk".into()),
        hue: Hue::Sand,
    }]);
    let gauge = Kind::Words {
        name: Some("Disk".into()),
        text: "50%".into(),
    };
    assert_eq!(Gauges::describe(&gauges).parts, [Described::new(gauge)]);
}

fn kind<C: Component>(data: &C::Data) -> Kind {
    C::describe(data).kind
}

#[test]
fn what_says_nothing_itself_says_so() {
    let none = Reporter::none();
    let empty = || div().into_any_element();
    let note = Note {
        content: empty(),
        editing: true,
    };
    assert_eq!(Note::describe(&note).states, [State::Editing]);
    let shelf = Shelf {
        buttons: Vec::new(),
        lit: false,
        reporter: none.clone(),
    };
    let picked = Picked {
        things: Vec::new(),
        buttons: Vec::new(),
        lit: false,
        reporter: none,
    };
    let scrolled = ScrollArea::new("area", &ScrollHandle::new(), div());
    let fitted = Fitted::new((10., 10.), |_, _, _| div().into_any_element());
    let holders = [
        kind::<Card>(&Card::default()),
        kind::<PageBody>(&PageBody::default()),
        kind::<Note>(&note),
        kind::<Shelf>(&shelf),
        kind::<Picked>(&picked),
        kind::<PagePicture>(&PagePicture(empty())),
        kind::<ScrollArea>(&scrolled),
        kind::<Fitted>(&fitted),
    ];
    assert!(holders.iter().all(|kind| *kind == Kind::Holder));
    let ink = gpui::rgba(0);
    let picture = Picture {
        pieces: Vec::new(),
        big: false,
    };
    let ornaments = [
        kind::<Chip>(&Chip::new("D", ink)),
        kind::<Badge>(&Badge("2".into())),
        kind::<Ring>(&Ring::new(None, px(20.), px(2.), ink)),
        kind::<Picture>(&picture),
        kind::<Drawing>(&Drawing::new(Vec::new())),
        kind::<StandIn>(&StandIn(Stand::Holes(1))),
        kind::<PageBones>(&PageBones),
    ];
    assert!(ornaments.iter().all(|kind| *kind == Kind::Ornament));
    let silent = holders.iter().chain(&ornaments);
    assert!(silent.into_iter().all(|kind| kind.role().is_none()));
}

#[test]
fn a_declared_component_knows_its_file() {
    let all = components();
    let of = |name| all.iter().find(|it| it.type_name() == name).unwrap();
    assert_eq!(of("Switch").file(), "switch.rs");
    assert_eq!(of("Chart").file(), "chart/graph.rs");
}
