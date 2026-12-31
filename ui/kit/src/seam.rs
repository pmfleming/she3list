//! Where the interaction engine (`kit-core`) will be connected.
//!
//! The kit never decides. It hands over three kinds of input and is told what to
//! draw through the plain data of its components:
//!
//! | From the kit | To `kit-core` |
//! |---|---|
//! | [`Event::Press`] | `Input::Press`; [`Part`] mirrors its `Target` |
//! | [`Event::Point`] | `Input::Point`; mirrors `Pointed` |
//! | [`Event::Over`] | nothing: the panel hears of it from the frame |
//! | [`Event::Grab`], then [`hand`] | `Input::DragStart`, `DragMove`, `DragEnd`; [`Grip`] mirrors its `Grip` |
//! | [`KeyPress`] from [`keys`] | `Input::Key`; [`Key`] mirrors its `Key` |
//! | [`alt`] | `Input::Alt` |
//! | [`crate::text_field::TextFieldEvent`] | `Input::Typed`, `Input::Search`, `Input::Chosen` |
//! | [`KeyAnswer`] | the reverse way: `Handled` |
//!
//! The connection itself is the crate `frame`. `kit-core` counts characters in code
//! points and the kit in bytes; converting is part of the connection. Two rules
//! belong to whoever connects them:
//!
//! * Keys arrive only while something inside [`keys`] has GPUI's focus. When the
//!   engine leaves a text field, focus the handle given to [`keys`], not nothing.
//! * A [`crate::text_field::TextField`] reports a press and does not take the
//!   focus. Focus it when the engine says the field is open.

use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, Div, FocusHandle, HitboxBehavior, InteractiveElement as _,
    IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Stateful, Styled as _, Window,
    canvas, div, point, px, size,
};

/// The caller's name for a command, a tab, a row, a field or an option.
pub type Id = u32;

/// A part of the screen that answers to the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// A button.
    Command(Id),
    /// A tab.
    Tab(Id),
    /// A row of the list.
    Row(Id),
    /// The tick box of a row.
    Tick(Id),
    /// A field of the page.
    Field(Id, Spot),
    /// The search box.
    Search,
}

/// Where on a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
    /// Anywhere.
    Whole,
    /// On one of its options.
    Option(Id),
    /// On the minus sign.
    Less,
    /// On the plus sign.
    More,
    /// On this part of an address, counted from 0.
    Part(u32),
}

/// A line, a row of bits or a picture that is dragged on, where it lay when the
/// hand took hold of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// Where it is in the window.
    pub bounds: Bounds<Pixels>,
    /// It is a picture, which its owner reads by itself.
    pub picture: bool,
}

/// The hand on a [`Track`], in whole pixels as `kit-core` counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grip {
    /// From the start of the line. May lie outside it.
    pub x: i32,
    /// The length of the line.
    pub width: u32,
    /// From the top.
    pub y: i32,
    /// How far above or below the line the hand is.
    pub beyond: u32,
    /// See [`Track::picture`].
    pub picture: bool,
}

impl Track {
    /// The hand at `at`, a place in the window.
    pub fn grip(&self, at: Point<Pixels>) -> Grip {
        let whole = |pixels: Pixels| f32::from(pixels).round() as i32;
        let above = self.bounds.top() - at.y;
        let below = at.y - self.bounds.bottom();
        Grip {
            x: whole(at.x - self.bounds.left()),
            width: whole(self.bounds.size.width).max(0) as u32,
            y: whole(at.y - self.bounds.top()),
            beyond: whole(above.max(below)).max(0) as u32,
            picture: self.picture,
        }
    }
}

/// What a component reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The left button was pressed and released on it. Sleeping parts report
    /// too: the engine answers with the reason.
    Press(Part),
    /// The pointer moves, and is on this part. One part may lie on another, such as
    /// a button on a row; then both report, the uppermost first. A move on nothing
    /// is told only by [`hand`], which hears of every move before the parts do.
    Point(Part),
    /// The left button went down on the line or the picture of a field. What the
    /// hand does next comes from [`hand`].
    Grab(Id, Track, Point<Pixels>),
    /// The pointer moves over the picture of a field, and holds nothing.
    Over(Id, Track, Point<Pixels>),
}

/// Who hears the events. Cheap to clone; every component takes one.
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

    /// Reports an event.
    pub fn report(&self, event: Event, window: &mut Window, cx: &mut App) {
        (self.0)(event, window, cx);
    }

    /// Makes `element` report presses and the pointer as `part`.
    pub(crate) fn attach(&self, element: Stateful<Div>, part: Part) -> Stateful<Div> {
        use gpui::StatefulInteractiveElement as _;
        let (press, point) = (self.clone(), self.clone());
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

    /// Something laid over a line or a picture that lets the hand take hold of it.
    pub fn track(&self, id: Id, picture: bool) -> impl IntoElement + use<> {
        self.hold(id, picture, None)
    }

    /// The same over a piece of a larger picture. The piece lies at `at` on it, and the
    /// hand is counted from the corner of the whole, which is so large.
    pub fn piece(&self, id: Id, at: (f32, f32), whole: (f32, f32)) -> impl IntoElement + use<> {
        self.hold(id, true, Some((at, whole)))
    }

    fn hold(
        &self,
        id: Id,
        picture: bool,
        part: Option<((f32, f32), (f32, f32))>,
    ) -> impl IntoElement + use<> {
        let (reporter, over) = (self.clone(), self.clone());
        let hold = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let bounds = match part {
                    None => bounds,
                    Some(((left, top), (wide, high))) => Bounds::new(
                        bounds.origin - point(px(left), px(top)),
                        size(px(wide), px(high)),
                    ),
                };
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
}

/// What the hand does anywhere in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hand {
    /// It is here now.
    Moved {
        /// The place in the window.
        at: Point<Pixels>,
        /// The left button is down. When it is not, while something was held, it
        /// was let go outside the window.
        held: bool,
    },
    /// The left button is up.
    LetGo,
    /// The pointer has left the window.
    Left,
}

/// Follows the hand in all of the window. Give it to the window's root all the
/// time. It serves two ends:
///
/// * After an [`Event::Grab`] it tells how the hand goes on. It hears of everything
///   before the parts under the pointer do: a click that ends a drag comes after the
///   drag's end.
/// * It tells of every move, also where there is nothing, and before the parts there
///   report their [`Event::Point`].
pub fn hand(listener: impl Fn(Hand, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let listener = Rc::new(listener);
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let moved = listener.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let held = event.pressed_button == Some(MouseButton::Left);
                    let at = event.position;
                    moved(Hand::Moved { at, held }, window, cx);
                }
            });
            let left = listener.clone();
            window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    left(Hand::Left, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    listener(Hand::LetGo, window, cx);
                }
            });
        },
    )
    .absolute()
    .size(px(0.))
}

/// Tells `listener` when Alt goes down or up. Modifiers come to the focused
/// element, so this belongs on the area of [`keys`].
pub fn alt(area: Div, listener: impl Fn(bool, &mut Window, &mut App) + 'static) -> Div {
    area.on_modifiers_changed(move |event: &ModifiersChangedEvent, window, cx| {
        listener(event.modifiers.alt, window, cx);
    })
}

/// A key, named as `kit-core` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Key {
    /// The character the key gives, shift included; the space among them.
    Char(char),
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// F1 to F12.
    F(u8),
    /// Any other.
    Other,
}

/// A key with what is held down beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the names say it")]
pub struct KeyPress {
    pub key: Key,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

impl From<&KeyDownEvent> for KeyPress {
    fn from(event: &KeyDownEvent) -> Self {
        let stroke = &event.keystroke;
        let held = stroke.modifiers;
        let one = |text: &str| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        };
        let function = |name: &str| {
            let number = name.strip_prefix('f')?.parse().ok()?;
            (1..=12).contains(&number).then_some(Key::F(number))
        };
        let key = match stroke.key.as_str() {
            "enter" => Key::Enter,
            "escape" => Key::Escape,
            "tab" => Key::Tab,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "space" => Key::Char(' '),
            // With Ctrl or Alt there is no typed character, only the key.
            name => (stroke.key_char.as_deref().and_then(one))
                .or_else(|| one(name))
                .map(Key::Char)
                .or_else(|| function(name))
                .unwrap_or(Key::Other),
        };
        Self {
            key,
            shift: held.shift,
            ctrl: held.control,
            alt: held.alt,
            meta: held.platform,
        }
    }
}

/// What the owner did with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAnswer {
    /// Used it. Nothing else sees it.
    Used,
    /// Not used: the focused text field gets it, and after that the window.
    Pass,
}

/// An area whose keys go to `listener` first, before any text field inside it.
/// `focus` is what to focus while no text field is open. `KeyPress::from` names the
/// key as the engine does.
pub fn keys(
    focus: &FocusHandle,
    listener: impl Fn(&KeyDownEvent, &mut Window, &mut App) -> KeyAnswer + 'static,
) -> Div {
    div()
        .track_focus(focus)
        .capture_key_down(move |event, window, cx| {
            if listener(event, window, cx) == KeyAnswer::Used {
                cx.stop_propagation();
            }
        })
}

#[cfg(test)]
mod tests {
    use gpui::Keystroke;

    use super::*;

    fn press(source: &'static str, typed: Option<&str>) -> KeyPress {
        let mut keystroke = Keystroke::parse(source).unwrap();
        keystroke.key_char = typed.map(str::to_owned);
        KeyPress::from(&KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        })
    }

    #[test]
    fn a_grip_counts_from_the_line() {
        let track = Track {
            bounds: Bounds::new(point(px(100.), px(50.)), size(px(200.), px(16.))),
            picture: false,
        };
        let grip = |x, y| {
            let grip = track.grip(point(px(x), px(y)));
            (grip.x, grip.width, grip.y, grip.beyond)
        };
        assert_eq!(grip(150.4, 60.), (50, 200, 10, 0));
        assert_eq!(grip(90., 40.), (-10, 200, -10, 10));
        assert_eq!(grip(400., 126.), (300, 200, 76, 60));
    }

    #[test]
    fn keys_are_named_as_the_engine_names_them() {
        assert_eq!(press("a", Some("a")).key, Key::Char('a'));
        assert_eq!(press("shift-a", Some("A")).key, Key::Char('A'));
        assert_eq!(press("space", Some(" ")).key, Key::Char(' '));
        assert_eq!(press("alt-d", None).key, Key::Char('d'));
        assert_eq!(press("f5", None).key, Key::F(5));
        assert_eq!(press("f", Some("f")).key, Key::Char('f'));
        assert_eq!(press("f13", None).key, Key::Other);
        assert_eq!(press("pageup", None).key, Key::PageUp);
        let chord = press("ctrl-shift-tab", None);
        assert_eq!(
            (chord.key, chord.ctrl, chord.shift, chord.alt, chord.meta),
            (Key::Tab, true, true, false, false)
        );
    }
}
