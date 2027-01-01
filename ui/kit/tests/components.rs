//! What each component reports when it is used, and what it leaves alone.

use std::cell::RefCell;
use std::rc::Rc;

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
use kit::field_row::{FieldData, FieldRow, FieldShape, Marker, Trouble};
use kit::frame::Frame;
use kit::lane::{self, Lane, LaneData, Shown};
use kit::list::{Item, List, show_row};
use kit::row::RowData;
use kit::seam::{Event, Hand, Id, Key, KeyAnswer, KeyPress, Part, Reporter, Spot, hand, keys};
use kit::slider::{Slider, SliderData};
use kit::status::StatusData;
use kit::stepper::{Stepper, StepperData};
use kit::switch::{Position, Switch, SwitchData};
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
        let part = Part::Field(7, Spot::Whole);
        let switch = SwitchData {
            part,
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
            marker: Marker::None,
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
            mark: None,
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
        marker: Marker::None,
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
            held: None,
            wrong: None,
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
    let kept = hands.clone();
    let (heard, cx) = show(cx, move |reporter, _, _| {
        let slider = SliderData {
            id: 7,
            name: "Example".into(),
            asleep: None,
            share: 0.5,
            shares: Vec::new(),
            value: "50%".into(),
            editing: false,
        };
        let (moves, order) = (kept.clone(), reporter.clone());
        div()
            .size_full()
            .child(line(7, Slider::new(slider, reporter), reporter))
            .child(hand(move |hand, window, cx| {
                if hand == Hand::LetGo {
                    // Into the same record, to see the order.
                    order.report(Event::Press(Part::Search), window, cx);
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
    assert_eq!(
        presses(&heard),
        [Part::Search, Part::Field(7, Spot::Whole)],
        "the end comes first"
    );
}

/// Two fields lie on one picture: each hears only of its own places, and for both the hand
/// is counted from the corner of the picture.
#[gpui::test]
fn the_hand_takes_a_field_only_at_its_places_on_a_picture(cx: &mut TestAppContext) {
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
            whole: (300., 400.),
        };
        let picture = div().absolute().left(px(50.)).top(px(30.));
        let picture = picture.w(px(300.)).h(px(400.));
        let fields = [grips(1, 20.), grips(2, 60.)];
        let fields = fields.map(|it| Grips::new(it, reporter));
        picture.children(fields).into_any_element()
    });
    press(cx, "grip-1-0");
    press(cx, "grip-2-1");
    let whole = |id| Part::Field(id, Spot::Whole);
    assert_eq!(presses(&heard), [whole(1), whole(2)]);
    let grabs = |heard: &Heard| {
        let heard = heard.borrow();
        let grabs = heard.iter().filter_map(|it| match it {
            Event::Grab(id, track, at) => Some((*id, track.grip(*at))),
            _ => None,
        });
        grabs.collect::<Vec<_>>()
    };
    let taken = grabs(&heard);
    let taken: Vec<_> = taken
        .iter()
        .map(|(id, grip)| (*id, grip.x, grip.y))
        .collect();
    assert_eq!(taken, [(1, 20, 30), (2, 120, 70)]);
    heard.borrow_mut().clear();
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
