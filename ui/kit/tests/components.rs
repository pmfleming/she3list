//! What each component reports when it is used, and what it leaves alone.

mod tree;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render, ScrollDelta,
    ScrollEvent, ScrollHandle, Styled as _, TestAppContext, VisualTestContext, Window, div, point,
    px, size,
};
use kit::address::{Address, AddressData};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chart::Area;
use kit::choice::{Arrangement, Choice, ChoiceData, OptionData, Reel};
use kit::declare::{Component, Described, Kind, Reports};
use kit::drawn;

use kit::fan::{Fan, FanData, HEIGHT, Hold, Waves};
use kit::field_row::{FieldData, FieldRow, FieldShape, Trouble};
use kit::flow::{Column, ColumnData, Seat, Stand};
use kit::frame::Frame;
use kit::lane::{self, Lane, LaneData, Shown};
use kit::lines::ReadLine;
use kit::list::{Item, List, show_row};
use kit::row::{Chosen, Row, RowData};
use kit::seam::{Event, Hand, Id, Key, KeyAnswer, KeyPress, Part, Reporter, Spot, hand, keys};
use kit::slider::{Slider, SliderData};
use kit::status::{StatusData, Tone};
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Belongs, Position, Switch, SwitchData};
use kit::tabs::{TabData, Tabs};
use kit::text_field::TextField;
use kit::tokens::Hue;
use kit::vessel::{Grips, GripsData};
use kit::{Art, Sign};

type Draw = Box<dyn Fn(&Reporter, &mut Window, &mut App) -> AnyElement>;

struct Stage {
    draw: Draw,
    reporter: Reporter,
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.draw)(&self.reporter, window, cx)
    }
}

type Heard = Rc<RefCell<Vec<Event>>>;

/// Shows one component in a window and records what it reports.
fn show(
    cx: &mut TestAppContext,
    draw: impl Fn(&Reporter, &mut Window, &mut App) -> AnyElement + 'static,
) -> (Heard, &mut VisualTestContext) {
    let heard = Heard::default();
    let hearing = heard.clone();
    let reporter = Reporter::new(move |event, _, _| hearing.borrow_mut().push(event));
    let (_, cx) = cx.add_window_view(|_, _| Stage {
        draw: Box::new(draw),
        reporter,
    });
    cx.simulate_resize(size(px(1040.), px(600.)));
    cx.run_until_parked();
    (heard, cx)
}

fn press(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector);
    let bounds = bounds.unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

fn presses(heard: &Heard) -> Vec<Part> {
    let heard = heard.borrow();
    let presses = heard.iter().filter_map(|event| match event {
        Event::Press(part) => Some(*part),
        _ => None,
    });
    presses.collect()
}

#[gpui::test]
fn a_button_reports_presses_and_the_pointer_even_asleep(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let asleep = ButtonData {
            asleep: Some(because!("Not now").into()),
            ..ButtonData::new(2, Sign::Play, "Play")
        };
        let ready = ButtonData::new(1, Sign::Play, "Play");
        div()
            .flex()
            .child(Button::new(ready, Place::Main, reporter))
            .child(Button::new(asleep, Place::Seat, reporter))
            .into_any_element()
    });
    press(cx, "button-1");
    press(cx, "button-2");
    assert_eq!(presses(&heard), [Part::Command(1), Part::Command(2)]);
    let pointed = |heard: &Heard| heard.borrow().contains(&Event::Point(Part::Command(2)));
    assert!(!pointed(&heard), "a click is no move");
    let place = cx.debug_bounds("button-2").unwrap().center();
    cx.simulate_mouse_move(place, None, Modifiers::default());
    assert!(pointed(&heard));
    heard.borrow_mut().clear();
    cx.simulate_mouse_move(point(px(900.), px(500.)), None, Modifiers::default());
    assert!(heard.borrow().is_empty());
}

#[gpui::test]
fn a_press_let_go_elsewhere_is_not_one(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let data = ButtonData::new(1, Sign::Play, "Play");
        div()
            .flex()
            .child(Button::new(data, Place::Main, reporter))
            .into_any_element()
    });
    let at = cx.debug_bounds("button-1").unwrap().center();
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(at, left, Modifiers::default());
    cx.simulate_mouse_up(point(px(900.), px(500.)), left, Modifiers::default());
    assert_eq!(presses(&heard), []);
}

#[gpui::test]
fn a_switch_and_its_line_report_once(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let switch = SwitchData {
            id: 7,
            belongs: Belongs::Field,
            name: "Example".into(),
            position: Position::Mixed,
            asleep: None,
            key: None,
            sign: None,
            lit: false,
        };
        let field = FieldData {
            id: 7,
            sign: Sign::Bell,
            name: "Example".into(),
            marked: false,
            editing: false,
            trouble: Trouble::None,
            asleep: None,
            shape: FieldShape::End,
            words: None,
        };
        let line = FieldRow::new(field, Switch::new(switch, reporter), reporter);
        div().size_full().child(line).into_any_element()
    });
    press(cx, "switch-Field(7, Whole)");
    assert_eq!(presses(&heard), [Part::Field(7, Spot::Whole)]);
    press(cx, "field-7");
    assert_eq!(presses(&heard).len(), 2);
}

#[gpui::test]
fn tabs_report_which(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let tab = |id, asleep: bool| TabData {
            id,
            sign: Sign::Home,
            name: "Tab".into(),
            key: None,
            tells: None,
            asleep: asleep.then(|| because!("Empty").into()),
        };
        Tabs::new(
            vec![tab(1, false), tab(2, false), tab(3, true)],
            Some(1),
            reporter,
        )
        .into_any_element()
    });
    press(cx, "tab-2");
    press(cx, "tab-3");
    assert_eq!(presses(&heard), [Part::Tab(2), Part::Tab(3)]);
}

fn many(count: Id) -> Vec<Item> {
    let mut items = vec![Item::Heading("Group".into(), None)];
    items.extend((0..count).map(|id| Item::Row(RowData::new(id, Art::Disk, Hue::Sand, "Row"))));
    items
}

#[gpui::test]
fn a_long_list_builds_only_what_is_seen(cx: &mut TestAppContext) {
    let handle = ScrollHandle::new();
    let kept = handle.clone();
    let (heard, cx) = show(cx, move |reporter, _, _| {
        let list = List::new(many(10_000), &handle, reporter).chosen(Some(3), true);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .into_any_element()
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    press(cx, "row-3");
    assert_eq!(presses(&heard), [Part::Row(3)]);
    assert!(cx.debug_bounds("row-20").is_none());

    show_row(&kept, &many(10_000), 9_999);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let last = cx.debug_bounds("row-9999").expect("the last row is drawn");
    assert!(
        last.bottom() <= px(600.) && last.top() > px(400.),
        "{last:?}"
    );
    assert!(cx.debug_bounds("row-3").is_none());

    // The wheel scrolls back.
    cx.simulate_event(ScrollEvent {
        position: point(px(100.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(1_000_000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(kept.offset().y, px(0.));
    assert!(cx.debug_bounds("row-0").is_some());
}

#[gpui::test]
fn the_tick_and_the_buttons_of_a_row_are_not_the_row(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let row = RowData {
            tick: Some(false),
            buttons: vec![ButtonData::new(9, Sign::Mute, "Mute")],
            ..RowData::new(1, Art::Disk, Hue::Sand, "Row")
        };
        let other = RowData {
            id: 2,
            buttons: vec![ButtonData::new(8, Sign::Mute, "Mute")],
            ..row.clone()
        };
        let items = vec![Item::Row(row), Item::Row(other)];
        let list = List::new(items, &ScrollHandle::new(), reporter).chosen(Some(1), false);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .into_any_element()
    });
    press(cx, "tick-1");
    press(cx, "button-9");
    assert_eq!(presses(&heard), [Part::Tick(1), Part::Command(9)]);
    assert!(
        cx.debug_bounds("button-8").is_none(),
        "only the chosen row shows its buttons"
    );
}

#[gpui::test]
fn the_page_needs_room(cx: &mut TestAppContext) {
    let (_, cx) = show(cx, |_, _, _| {
        Frame::new(div(), div().flex_1(), StatusData::default())
            .page(div(), None)
            .into_any_element()
    });
    let page = cx.debug_bounds("page").expect("the page");
    assert_eq!(page.right(), px(1039.));
    assert_eq!(page.left(), px(452.));
    assert_eq!(cx.debug_bounds("status").unwrap().right(), px(452.));
    cx.simulate_resize(size(px(500.), px(600.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("page").is_none());
    assert_eq!(cx.debug_bounds("status").unwrap().right(), px(499.));
}

#[gpui::test]
fn nothing_behind_a_question_can_be_pressed(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let button = |id| Button::new(ButtonData::new(id, Sign::Play, "Go"), Place::Seat, reporter);
        Frame::new(
            div().flex().child(button(1)),
            div().flex_1(),
            StatusData::default(),
        )
        .over(button(2))
        .into_any_element()
    });
    press(cx, "button-1");
    press(cx, "button-2");
    assert_eq!(presses(&heard), [Part::Command(2)]);
}

fn line(id: Id, value: impl IntoElement, reporter: &Reporter) -> AnyElement {
    let field = FieldData {
        id,
        sign: Sign::Bell,
        name: "Example".into(),
        marked: false,
        editing: false,
        trouble: Trouble::None,
        asleep: None,
        shape: FieldShape::Bare,
        words: None,
    };
    FieldRow::new(field, value, reporter).into_any_element()
}

fn choice(id: Id, arrangement: Arrangement) -> ChoiceData {
    let option = |id: Id| OptionData {
        id,
        icon: Some(Art::Disk.into()),
        name: format!("Option {id}").into(),
        asleep: (id == 3).then(|| because!("Not now").into()),
    };
    ChoiceData {
        id,
        name: "Example".into(),
        asleep: None,
        options: (0..6).map(option).collect(),
        chosen: Some(1),
        wanted: None,
        editing: false,
        arrangement,
    }
}

/// An option, a sign or a part of an address is reported once, and not also as the
/// line it stands in.
#[gpui::test]
fn a_part_of_a_field_is_reported_alone(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let number = StepperData {
            id: 4,
            name: "Example".into(),
            asleep: None,
            value: "5".into(),
            unit: "".into(),
            invalid: false,
            editing: false,
            fresh: false,
        };
        let address = AddressData {
            id: 5,
            name: "Example".into(),
            asleep: None,
            parts: ["198", "51", "100", "7", "24"].map(Into::into),
            network: 24,
            editing: None,
            invalid: None,
        };
        let pick = |id, arrangement| Choice::new(choice(id, arrangement), reporter);
        let reel = Reel::new(
            choice(6, Arrangement::Line),
            3,
            &ScrollHandle::new(),
            reporter,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(line(1, pick(1, Arrangement::Line), reporter))
            .child(line(2, pick(2, Arrangement::Lines(4)), reporter))
            .child(line(3, pick(3, Arrangement::Pictures), reporter))
            .child(line(4, Stepper::new(number, reporter), reporter))
            .child(line(5, Address::new(address, reporter), reporter))
            .child(line(6, reel, reporter))
            .child(line(7, pick(7, Arrangement::Signs(40)), reporter))
            .into_any_element()
    });
    for part in [
        "option-1-3",
        "chosen-2-1",
        "option-3-5",
        "Less-4",
        "More-4",
        "shows-4-5",
        "part-5-4",
        "option-6-2",
        "option-7-4",
    ] {
        press(cx, part);
    }
    assert_eq!(
        presses(&heard),
        [
            Part::Field(1, Spot::Option(3)),
            Part::Field(2, Spot::Option(1)),
            Part::Field(3, Spot::Option(5)),
            Part::Field(4, Spot::Less),
            Part::Field(4, Spot::More),
            Part::Field(4, Spot::Whole),
            Part::Field(5, Spot::Part(4)),
            Part::Field(6, Spot::Option(2)),
            Part::Field(7, Spot::Option(4)),
        ]
    );
}

/// What the hand does, in the order in which it is reported.
#[gpui::test]
fn a_drag_ends_before_its_click(cx: &mut TestAppContext) {
    let hands = Rc::new(RefCell::new(Vec::new()));
    let (heard, pressed) = (Heard::default(), Rc::new(RefCell::new(None)));
    let (kept, hearing, before) = (hands.clone(), heard.clone(), pressed.clone());
    let (_, cx) = show(cx, move |_, _, _| {
        let events = hearing.clone();
        let reporter = &Reporter::new(move |event, _, _| events.borrow_mut().push(event));
        let slider = SliderData {
            id: 7,
            name: "Example".into(),
            asleep: None,
            share: 0.5,
            shares: Vec::new(),
            value: "50%".into(),
            editing: false,
        };
        let (moves, heard, before) = (kept.clone(), hearing.clone(), before.clone());
        div()
            .size_full()
            .child(line(7, Slider::new(slider, reporter), reporter))
            .child(hand(move |hand, _, _| {
                if hand == Hand::LetGo {
                    *before.borrow_mut() = Some(presses(&heard));
                }
                moves.borrow_mut().push(hand);
            }))
            .into_any_element()
    });
    let slider = cx.debug_bounds("slider-7").unwrap();
    let start = point(slider.left() + px(60.), slider.center().y);
    let (left, none) = (gpui::MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(start, left, none);
    let track = match heard.borrow().last() {
        Some(Event::Grab(7, track, at)) => {
            assert_eq!(*at, start);
            *track
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(track.grip(start).x, 50);
    // Outside of everything it is still heard of.
    let far = point(px(900.), px(550.));
    let moved = |at| Hand::Moved { at, held: true };
    cx.simulate_mouse_move(far, Some(left), none);
    cx.simulate_mouse_move(start, Some(left), none);
    cx.simulate_mouse_up(start, left, none);
    assert_eq!(*hands.borrow(), [moved(far), moved(start), Hand::LetGo]);
    assert_eq!(*pressed.borrow(), Some(Vec::new()), "the end comes first");
    assert_eq!(presses(&heard), [Part::Field(7, Spot::Whole)]);
}

/// Two of them lie over one picture, and one sleeps. Each hears only of its own places.
#[gpui::test]
fn grips_take_the_hand_only_at_their_places(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let place = |left: f32, top: f32| Area {
            left,
            top,
            right: left + 40.,
            bottom: top + 20.,
        };
        let grips = |id, top| GripsData {
            id,
            name: format!("Example {id}").into(),
            value: "5%".into(),
            asleep: (id == 2).then(|| because!("Not now").into()),
            editing: false,
            seat: place(200., top),
            places: vec![place(0., top), place(100., top)],
        };
        let fields = [grips(1, 20.), grips(2, 60.)];
        let fields = fields.map(|it| Grips::new(it, reporter));
        let picture = div().relative().w(px(300.)).h(px(400.));
        picture.children(fields).into_any_element()
    });
    press(cx, "track-1-0");
    press(cx, "track-2-1");
    let whole = |id| Part::Field(id, Spot::Whole);
    assert_eq!(presses(&heard), [whole(1), whole(2)]);
}

/// Anywhere on its picture, also while it sleeps.
#[gpui::test]
fn the_hand_takes_a_line_of_time_anywhere(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let data = LaneData {
            id: 3,
            name: "Example".into(),
            value: "5 min".into(),
            asleep: Some(because!("Not now").into()),
            sign: Sign::Cell,
            shown: Shown::Empty(Sign::Linked),
        };
        Lane::new(data, reporter).into_any_element()
    });
    let corner = point(px(lane::SIZE.0 - 4.), px(4.));
    cx.simulate_click(corner, Modifiers::default());
    assert_eq!(presses(&heard), [Part::Field(3, Spot::Whole)]);
    let grabbed = heard
        .borrow()
        .iter()
        .any(|it| matches!(it, Event::Grab(3, track, _) if track.picture));
    assert!(grabbed);
}

struct Typing {
    focus: FocusHandle,
    field: Entity<TextField>,
    keys: Rc<RefCell<Vec<Key>>>,
}

impl Render for Typing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let heard = self.keys.clone();
        keys(&self.focus, move |press, _, _| {
            let key = KeyPress::from(press).key;
            heard.borrow_mut().push(key);
            // The owner keeps `j` for itself, as the engine does in browse mode.
            match key {
                Key::Char('j') | Key::Tab => KeyAnswer::Used,
                _ => KeyAnswer::Pass,
            }
        })
        .id("area")
        .size_full()
        .child(self.field.clone())
    }
}

#[gpui::test]
fn the_owner_sees_every_key_before_the_text(cx: &mut TestAppContext) {
    let (typing, cx) = cx.add_window_view(|_, cx| Typing {
        focus: cx.focus_handle(),
        field: cx.new(TextField::new),
        keys: Rc::default(),
    });
    let (focus, field, heard) = typing.read_with(cx, |typing, _| {
        (
            typing.focus.clone(),
            typing.field.clone(),
            typing.keys.clone(),
        )
    });
    cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("a j b tab left");
    field.read_with(cx, |field, _| {
        assert_eq!((field.text(), field.buffer().caret()), ("ab", 1));
    });
    assert_eq!(heard.borrow().len(), 5);

    // With no field open the area itself hears the keys.
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    assert_eq!(heard.borrow().last(), Some(&Key::Char('x')));
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "ab"
    );
}

/// A value that the hand takes at some places of a picture.
struct Placed(Id);

impl Component for Placed {
    type Data = Self;
    const PURPOSE: &'static str = "A value with places on a picture.";
    const SCENES: &'static [&'static str] = &[];

    fn describe(Self(id): &Self) -> Described {
        let kind = Kind::Slider {
            name: format!("Example {id}").into(),
            value: "5%".into(),
        };
        Described::new(kind)
            .reports(Reports::Press(Part::Field(*id, Spot::Whole)))
            .with_places(*id)
    }
}

/// Things on a picture, which the hand can also move there.
struct Seats;

impl Component for Seats {
    type Data = Self;
    const PURPOSE: &'static str = "Things on a picture.";
    const SCENES: &'static [&'static str] = &[];

    fn describe(_: &Self) -> Described {
        let things = ["Moss", "Fern"].map(|name| {
            let name = name.into();
            let chosen = name == "Fern";
            Described::new(Kind::Thing { name, chosen }).says("Loud")
        });
        let name = "Seats".into();
        Described::new(Kind::Things { name })
            .reports(Reports::Press(Part::Field(5, Spot::Whole)))
            .with_picture(5)
            .with_things(5, things)
    }
}

/// Each is told of by its name, and a press on it is the hand on the picture too.
#[gpui::test]
fn things_on_a_picture_are_told_and_pressed_one_by_one(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let said = Seats::said(&Seats);
        let place = |top: f32| Area {
            left: 10.,
            top,
            right: 110.,
            bottom: top + 40.,
        };
        let things = said.things(reporter, [place(20.), place(80.)].map(Into::into));
        let picture = div().id("seats").w(px(300.)).h(px(200.)).relative();
        let picture = picture.child(said.track(reporter)).children(things);
        said.put_on(picture, Some(reporter)).into_any_element()
    });
    press(cx, "thing-5-1");
    let events = heard.take();
    assert!(
        matches!(events[..], [Event::Grab(5, track, at), Event::Press(Part::Field(5, Spot::Option(1)))]
            if track.grip(at).y == 100),
        "{events:?}"
    );
    let named = tree::named(&tree::tree(cx));
    let mut named: Vec<_> = named.iter().map(|(name, it)| (&name[..], it)).collect();
    named.sort_by_key(|it| it.0);
    let told = |it: &serde_json::Value| (it["role"].clone(), it["selected"].clone());
    let told: Vec<_> = named.iter().map(|(name, it)| (*name, told(it))).collect();
    let thing = |chosen: bool| ("ListBoxOption".into(), chosen.into());
    let seats = ("ListBox".into(), serde_json::Value::Null);
    let all = [
        ("Seats", seats),
        ("Seats: Fern", thing(true)),
        ("Seats: Moss", thing(false)),
    ];
    assert_eq!(told, all);
    assert_eq!(tree::said(named[1].1, "description"), "Loud");
    assert_eq!(tree::apart(cx), [""; 0]);
}

/// Whatever is told otherwise than it was put on, and whatever is told twice or not at all.
#[gpui::test]
fn what_is_told_is_compared_in_all_its_parts(cx: &mut TestAppContext) {
    let (_, cx) = show(cx, |reporter, _, _| {
        let switch = SwitchData {
            id: 7,
            belongs: Belongs::Field,
            name: "Example".into(),
            position: Position::On,
            asleep: None,
            key: None,
            sign: None,
            lit: false,
        };
        let tab = |id, name: &'static str| TabData {
            id,
            sign: Sign::Bell,
            name: name.into(),
            key: None,
            asleep: None,
            tells: None,
        };
        let tabs = vec![tab(1, "Radio"), tab(2, "Light")];
        let slider = SliderData {
            id: 8,
            name: "Loudness".into(),
            asleep: None,
            share: 0.5,
            shares: Vec::new(),
            value: "50%".into(),
            editing: false,
        };
        div()
            .child(Switch::new(switch, reporter))
            .child(Tabs::new(tabs, Some(1), reporter))
            .child(Slider::new(slider, reporter))
            .into_any_element()
    });
    let (things, put) = tree::once(cx);
    let wrong = tree::differ(&things, &put);
    assert!(wrong.is_empty(), "{wrong:#?}");
    let missed = |change: &dyn Fn(&mut Vec<serde_json::Value>)| {
        let mut things = things.clone();
        change(&mut things);
        tree::differ(&things, &put).is_empty()
    };
    let keys = [
        "value",
        "toggled",
        "selected",
        "position_in_set",
        "size_of_set",
        "on_action",
    ];
    for key in keys {
        let missed = missed(&|things| {
            let thing = things.iter_mut().find(|it| !it[key].is_null());
            thing.unwrap_or_else(|| panic!("nothing has {key}"))[key] = "another".into();
        });
        assert!(!missed, "another {key} is not found");
    }
    assert!(!missed(&|things| things.push(things[0].clone())), "twice");
    assert!(!missed(&|things| things.truncate(1)), "not at all");
}

/// Two of them share a picture, each all over it.
#[gpui::test]
fn the_hand_takes_a_field_only_at_its_places_on_a_picture(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let place = |left: f32, top: f32| Area {
            left,
            top,
            right: left + 40.,
            bottom: top + 20.,
        };
        let fields = [(1, 20.), (2, 60.)].map(|(id, top)| {
            let said = Placed::said(&Placed(id));
            let places = [place(0., top), place(100., top)].map(Into::into);
            let all = div().id(("placed", id)).absolute().inset_0();
            said.put_on(all.child(said.track_in(reporter, places)), Some(reporter))
        });
        let picture = div().absolute().left(px(50.)).top(px(30.));
        let picture = picture.w(px(300.)).h(px(400.));
        picture.children(fields).into_any_element()
    });
    press(cx, "track-1-0");
    press(cx, "track-2-1");
    let whole = |id| Part::Field(id, Spot::Whole);
    assert_eq!(presses(&heard), [whole(1), whole(2)]);
    let grabs = heard.take().into_iter().filter_map(|it| match it {
        Event::Grab(id, track, at) => Some((id, track.grip(at))),
        _ => None,
    });
    let grabs = grabs.map(|(id, it)| (id, it.x, it.y, it.width));
    assert_eq!(
        grabs.collect::<Vec<_>>(),
        [(1, 20, 30, 300), (2, 120, 70, 300)],
        "the hand is counted from the whole picture"
    );
    // Between them there is nothing, and the pointer is told of where it is.
    cx.simulate_click(point(px(120.), px(60.)), Modifiers::default());
    assert_eq!(*heard.borrow(), []);
    let over = point(px(50. + 110.), px(30. + 65.));
    cx.simulate_mouse_move(over, None, Modifiers::default());
    let pointed = heard.borrow().iter().any(|it| match it {
        Event::Over(2, track, at) => (track.grip(*at).x, track.grip(*at).y) == (110, 65),
        _ => false,
    });
    assert!(pointed, "{:?}", heard.borrow());
    assert!(heard.borrow().contains(&Event::Point(whole(2))));
}

/// What may not be used says why when the pointer rests on it, as what sleeps does. What
/// lies on it and sleeps itself says its own reason.
#[gpui::test]
fn what_is_locked_says_why_under_the_pointer(cx: &mut TestAppContext) {
    let (_, cx) = show(cx, |reporter, _, _| {
        let row = |id, name: &'static str| RowData {
            locked: Some(because!("You shut it out").into()),
            ..RowData::new(id, Art::Disk, Hue::Sand, name)
        };
        let adds = ButtonData {
            asleep: Some(because!("The list is full").into()),
            ..ButtonData::new(9, Sign::Plus, "Save Fern")
        };
        let rows = [
            row(1, "Moss"),
            RowData {
                adds: Some(adds),
                ..row(2, "Fern")
            },
        ];
        let rows = rows.map(|data| Row::new(data, Chosen::No, reporter));
        let line = |name: &'static str, locked| {
            let line = ReadLine {
                sign: Sign::Bt,
                name: name.into(),
                value: "12".into(),
                name_width: px(100.),
                locked,
                end: None,
            };
            div().debug_selector(move || name.to_owned()).child(line)
        };
        div()
            .size_full()
            .children(rows)
            .child(line("Number", Some(because!("The thing brings it").into())))
            .child(line("Radio", None))
            .into_any_element()
    });
    drawn::watch();
    let mut tip = |over: &'static str| {
        let at = cx.debug_bounds(over).unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.run_until_parked();
        // The one before goes away.
        drawn::take();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let drawn = drawn::take();
        let tip = (drawn.iter().rev()).find(|it| it.said.component() == "Tip");
        tip.map(|it| match &it.said.kind {
            Kind::Words { text, .. } => text.to_string(),
            kind => panic!("a tip is {kind:?}"),
        })
    };
    assert_eq!(tip("row-1").as_deref(), Some("You shut it out"));
    assert_eq!(tip("adds-2").as_deref(), Some("The list is full"));
    assert_eq!(tip("Number").as_deref(), Some("The thing brings it"));
    assert_eq!(tip("Radio"), None);
}

/// Both are pictures, which their owner reads: it is told where on them the hand is, also
/// while it holds nothing and while they sleep.
#[gpui::test]
fn a_fan_and_a_column_report_presses_and_the_hand_on_their_picture(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let fan = FanData {
            id: 3,
            name: "Level".into(),
            asleep: Some(because!("Nothing plays").into()),
            value: "60%".into(),
            hue: Hue::Teal,
            share: Some(0.6),
            waves: Waves::Plain,
            hold: Hold::Known,
            was: None,
            typed: None,
            sign: None,
            says: "".into(),
        };
        let seat = |name: &'static str| Seat {
            icon: Sign::Tag.into(),
            hue: Hue::Teal,
            live: false,
            name: name.into(),
            note: "".into(),
            sign: None,
            value: "".into(),
            tone: Tone::Plain,
            says: "".into(),
            stand: Stand::Plain,
        };
        let column = ColumnData {
            id: 4,
            name: "Programs".into(),
            asleep: None,
            places: vec![seat("Fern"), seat("Moss")],
            before: "".into(),
            after: "".into(),
            says: "".into(),
        };
        let place = || div().flex_none().w(px(190.)).h(px(HEIGHT));
        div()
            .flex()
            .child(place().child(Fan::new(fan, 190., reporter)))
            .child(place().child(Column::new(column, 190., reporter)))
            .into_any_element()
    });
    for (id, selector) in [(3, "track-3"), (4, "track-4")] {
        heard.borrow_mut().clear();
        press(cx, selector);
        let whole = Part::Field(id, Spot::Whole);
        assert_eq!(presses(&heard), [whole]);
        let at = cx.debug_bounds(selector).unwrap().center();
        let grabs = heard.borrow().iter().any(|event| {
            matches!(event, Event::Grab(it, track, place)
                if *it == id && track.picture && *place == at)
        });
        assert!(grabs, "{selector}");
        heard.borrow_mut().clear();
        cx.simulate_mouse_move(at + point(px(5.), px(5.)), None, Modifiers::default());
        let heard = heard.borrow();
        let over = |event: &&Event| matches!(event, Event::Over(it, ..) if *it == id);
        assert_eq!(heard.iter().filter(over).count(), 1, "{selector}");
        assert!(heard.contains(&Event::Point(whole)), "{selector}");
    }
    // A seat is where its thing is drawn, also on a picture that is smaller than it was meant.
    for at in 0..2_u8 {
        let seat = cx.debug_bounds(["thing-4-0", "thing-4-1"][usize::from(at)]);
        let picture = cx.debug_bounds("track-4").unwrap();
        let (y, by) = (
            seat.unwrap().center().y - picture.top(),
            picture.size.height / px(HEIGHT),
        );
        let seat = kit::flow::seat_at(2, f32::from(y) / by, HEIGHT / 2.);
        assert_eq!(seat, Some(usize::from(at)));
    }
}
