//! How the hand and assistive technology reach what reports something. Only
//! [`Described`](super::Described) can use it, so nothing reports what it does not say.
//!
//! No component: it holds how the hand reaches what reports something.

use std::rc::Rc;

use gpui::{
    AccessibleAction, App, Bounds, DispatchPhase, Div, Hitbox, HitboxBehavior,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, Pixels, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div,
};

use crate::seam::{Event, Id, Part, Track};

/// Who hears the events. Cheap to clone; every component takes one, to put on what it says.
/// It reports nothing for anybody else: a component that wants to report something says so in
/// its `describe`.
///
/// ```compile_fail,E0624
/// # fn press(window: &mut gpui::Window, cx: &mut gpui::App) {
/// use kit::seam::{Event, Part, Reporter};
///
/// Reporter::none().report(Event::Press(Part::Search), window, cx);
/// # }
/// ```
#[derive(Clone)]
pub struct Reporter(Rc<Listener>);

type Listener = dyn Fn(Event, &mut Window, &mut App);

impl Reporter {
    /// Reports go to `listener`.
    pub fn new(listener: impl Fn(Event, &mut Window, &mut App) + 'static) -> Self {
        Self(Rc::new(listener))
    }

    /// For places that only show things.
    pub fn none() -> Self {
        Self::new(|_, _, _| {})
    }

    fn report(&self, event: Event, window: &mut Window, cx: &mut App) {
        (self.0)(event, window, cx);
    }
}

/// Makes `element` report presses and the pointer as `part`.
pub(super) fn press(reporter: &Reporter, element: Stateful<Div>, part: Part) -> Stateful<Div> {
    by_hand(reporter, told(reporter, element, part), part)
}

/// Makes `element` report only the presses of assistive technology.
pub(super) fn told(reporter: &Reporter, element: Stateful<Div>, part: Part) -> Stateful<Div> {
    let reporter = reporter.clone();
    told_press(element, move |window, cx| {
        reporter.report(Event::Press(part), window, cx);
    })
}

/// Makes `element` report what the mouse does on it. Without [`told_press`], GPUI answers a
/// press of assistive technology with the mouse on the middle of it.
pub(super) fn by_hand(reporter: &Reporter, element: Stateful<Div>, part: Part) -> Stateful<Div> {
    let (press, point) = (reporter.clone(), reporter.clone());
    element
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            press.report(Event::Press(part), window, cx);
        })
        // Not GPUI's own hover events: those also come when something is drawn
        // under a pointer that rests, and stay away when a part moves to
        // another place of the page.
        .on_mouse_move(move |_, window, cx| {
            point.report(Event::Point(part), window, cx);
        })
}

/// Makes `element` hear a press by assistive technology. Else GPUI would press the mouse on
/// the middle of it, and on a line or a group that is one of the values.
pub(super) fn told_press(
    element: Stateful<Div>,
    pressed: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    element.on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
        pressed(window, cx);
    })
}

/// Something laid over a line or a picture that lets the hand take hold of it.
pub(super) fn track(reporter: &Reporter, id: Id, picture: bool) -> impl IntoElement + use<> {
    div()
        .debug_selector(|| format!("track-{id}"))
        .absolute()
        .inset_0()
        .child(hold(reporter, id, picture, |whole| vec![whole]))
}

/// The same at some places of a picture, which are counted from its corner. There the hand
/// also presses `pressed`.
pub(super) fn places(
    reporter: &Reporter,
    id: Id,
    pressed: Option<Part>,
    places: Vec<Bounds<Pixels>>,
) -> impl IntoElement + use<> {
    let presses = places.iter().enumerate().map(|(at, place)| {
        let element = self::at(*place)
            .id(("place", at))
            .debug_selector(|| format!("track-{id}-{at}"));
        match pressed {
            Some(part) => by_hand(reporter, element, part),
            None => element,
        }
    });
    let presses: Vec<_> = presses.collect();
    let hold = hold(reporter, id, true, move |whole| {
        let places = places.iter();
        places.map(|it| *it + whole.origin).collect()
    });
    div().absolute().inset_0().child(hold).children(presses)
}

/// Something at this place of what it stands in.
pub(super) fn at(place: Bounds<Pixels>) -> Div {
    div()
        .absolute()
        .left(place.left())
        .top(place.top())
        .w(place.size.width)
        .h(place.size.height)
}

/// Lets the hand take hold of it at these places of the whole, which it is counted from.
fn hold<P>(reporter: &Reporter, id: Id, picture: bool, places: P) -> impl IntoElement + use<P>
where
    P: FnOnce(Bounds<Pixels>) -> Vec<Bounds<Pixels>> + 'static,
{
    let (reporter, over) = (reporter.clone(), reporter.clone());
    let hold = canvas(
        |bounds, window, _| {
            let places = places(bounds).into_iter();
            let boxes = places.map(|it| window.insert_hitbox(it, HitboxBehavior::Normal));
            Rc::from_iter(boxes)
        },
        move |bounds, boxes: Rc<[Hitbox]>, window, _| {
            let track = Track { bounds, picture };
            let is_on = |boxes: &[Hitbox], window: &Window| {
                let mut boxes = boxes.iter();
                boxes.any(|it| it.is_hovered(window))
            };
            let over_boxes = boxes.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && is_on(&boxes, window)
                {
                    reporter.report(Event::Grab(id, track, event.position), window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && picture && is_on(&over_boxes, window) {
                    over.report(Event::Over(id, track, event.position), window, cx);
                }
            });
        },
    );
    hold.size_full()
}
