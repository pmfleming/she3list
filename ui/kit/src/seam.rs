//! Where the interaction engine (`kit-core`) will be connected.
//!
//! The kit never decides. It hands over three kinds of input and is told what to
//! draw through the plain data of its components:
//!
//! | From the kit | To `kit-core` |
//! |---|---|
//! | [`Event::Press`] | `Input::Press`; [`Part`] mirrors its `Target` |
//! | [`Event::Point`] | `Input::Point`; mirrors `Pointed` |
//! | [`KeyPress`] from [`keys`] | `Input::Key`; [`Key`] mirrors its `Key` |
//! | [`crate::text_field::TextFieldEvent`] | `Input::Typed`, `Input::Search`, `Input::Chosen` |
//! | [`KeyAnswer`] | the reverse way: `Handled` |
//!
//! `kit-core` counts characters in code points and the kit in bytes; converting
//! is part of the connection. Two rules belong to whoever connects them:
//!
//! * Keys arrive only while something inside [`keys`] has GPUI's focus. When the
//!   engine leaves a text field, focus the handle given to [`keys`], not nothing.
//! * A [`crate::text_field::TextField`] reports a press and does not take the
//!   focus. Focus it when the engine says the field is open.

use std::rc::Rc;

use gpui::{App, Div, FocusHandle, InteractiveElement as _, KeyDownEvent, Stateful, Window, div};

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
}

/// What a component reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The left button was pressed and released on it. Sleeping parts report
    /// too: the engine answers with the reason.
    Press(Part),
    /// The pointer came onto a part, or left it.
    Point(Option<Part>),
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
            .on_hover(move |inside, window, cx| {
                let part = inside.then_some(part);
                point.report(Event::Point(part), window, cx);
            })
    }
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
/// `focus` is what to focus while no text field is open.
pub fn keys(
    focus: &FocusHandle,
    listener: impl Fn(KeyPress, &mut Window, &mut App) -> KeyAnswer + 'static,
) -> Div {
    div()
        .track_focus(focus)
        .capture_key_down(move |event, window, cx| {
            if listener(event.into(), window, cx) == KeyAnswer::Used {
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
