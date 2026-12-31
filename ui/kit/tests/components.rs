//! What each component reports when it is used, and what it leaves alone.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render, ScrollDelta,
    ScrollEvent, ScrollHandle, Styled as _, TestAppContext, VisualTestContext, Window, div, point,
    px, size,
};
use kit::button::{Button, ButtonData, Place};
use kit::field_row::{FieldData, FieldRow, FieldShape, FieldState};
use kit::frame::Frame;
use kit::list::{Item, List, show_row};
use kit::row::RowData;
use kit::seam::{Event, Id, Key, KeyAnswer, Part, Reporter, Spot, keys};
use kit::status::StatusData;
use kit::switch::{Position, Switch, SwitchData};
use kit::tabs::{TabData, Tabs};
use kit::text_field::TextField;
use kit::tokens::Hue;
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
fn show<'a>(
    cx: &'a mut TestAppContext,
    draw: impl Fn(&Reporter, &mut Window, &mut App) -> AnyElement + 'static,
) -> (Heard, &'a mut VisualTestContext) {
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
        Event::Point(_) => None,
    });
    presses.collect()
}

#[gpui::test]
fn a_button_reports_presses_and_the_pointer_even_asleep(cx: &mut TestAppContext) {
    let (heard, cx) = show(cx, |reporter, _, _| {
        let asleep = ButtonData {
            asleep: Some("Not now".into()),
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
    let pointed = Event::Point(Some(Part::Command(2)));
    assert!(heard.borrow().contains(&pointed));
    cx.simulate_mouse_move(point(px(900.), px(500.)), None, Modifiers::default());
    assert_eq!(heard.borrow().last(), Some(&Event::Point(None)));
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
            asleep: false,
            letter: None,
        };
        let field = FieldData {
            id: 7,
            sign: Sign::Bell,
            name: "Example".into(),
            state: FieldState::Rest,
            shape: FieldShape::End,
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
            mark: None,
            asleep: asleep.then(|| "Empty".into()),
        };
        Tabs::new(
            vec![tab(1, false), tab(2, false), tab(3, true)],
            1,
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
            actions: vec![ButtonData::new(9, Sign::Mute, "Mute")],
            ..RowData::new(1, Art::Disk, Hue::Sand, "Row")
        };
        let other = RowData {
            id: 2,
            actions: vec![ButtonData::new(8, Sign::Mute, "Mute")],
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

struct Typing {
    focus: FocusHandle,
    field: Entity<TextField>,
    keys: Rc<RefCell<Vec<Key>>>,
}

impl Render for Typing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let heard = self.keys.clone();
        keys(&self.focus, move |press, _, _| {
            heard.borrow_mut().push(press.key);
            // The owner keeps `j` for itself, as the engine does in browse mode.
            match press.key {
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
    let (typing, cx) = cx.add_window_view(|window, cx| Typing {
        focus: cx.focus_handle(),
        field: cx.new(|cx| TextField::new(window, cx)),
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
