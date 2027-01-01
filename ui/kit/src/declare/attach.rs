//! How the hand and assistive technology reach what reports something. Only
//! [`Described`](super::Described) can use it, so nothing reports what it does not say.

use gpui::{
    AccessibleAction, App, DispatchPhase, Div, HitboxBehavior, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
};

use crate::seam::{Event, Id, Part, Reporter, Track};

/// Makes `element` report presses and the pointer as `part`.
pub(super) fn press(reporter: &Reporter, element: Stateful<Div>, part: Part) -> Stateful<Div> {
    let (press, point, told) = (reporter.clone(), reporter.clone(), reporter.clone());
    let element = told_press(element, move |window, cx| {
        told.report(Event::Press(part), window, cx);
    });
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
    let (reporter, over) = (reporter.clone(), reporter.clone());
    let hold = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let track = Track { bounds, picture };
            let over_box = hitbox.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    reporter.report(Event::Grab(id, track, event.position), window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && picture && over_box.is_hovered(window) {
                    over.report(Event::Over(id, track, event.position), window, cx);
                }
            });
        },
    );
    div()
        .debug_selector(|| format!("track-{id}"))
        .absolute()
        .inset_0()
        .child(hold.size_full())
}
