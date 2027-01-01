//! What a component says of itself, in one place.
//!
//! Every component implements [`Component`]. Its `describe` turns the plain data that it
//! draws into a [`Described`]: what kind of thing it is, its name, how it stands, why it
//! sleeps, what it reports, and the parts of it that are told of or answer to the hand. It is
//! a pure function, so it can be asked without a window.
//!
//! All that is known of a component from outside is read from there. Role, name and state
//! for assistive technology and all that it reports come from [`Said::put_on`], the
//! only place in the kit that attaches them. What it puts on, the tests read from
//! [`crate::drawn`].
//!
//! No component: it holds what a component says of itself.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "this is the one place, see ui/clippy.toml"
)]

mod attach;
mod said;

use gpui::{AccessibleAction, Role, SharedString, Toggled};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::buffer::DOT;
use crate::reason::Reason;
use crate::seam::{Id, Part, Spot};
use crate::status::Tone;
use crate::switch::Position;

pub use attach::Reporter;
pub use said::Said;

/// Something the kit draws.
pub trait Component {
    /// What it is described from: its plain data, or the component itself where the data
    /// alone does not say how it stands.
    type Data;
    /// What it is for, in a sentence. `COMPONENTS.md` has it from here.
    const PURPOSE: &'static str;
    /// The scenes of the gallery that show it. At least one.
    const SCENES: &'static [&'static str];
    /// What it says of itself: its parts first, and itself last. All of it is made here,
    /// so that a reader finds it in one place.
    fn describe(data: &Self::Data) -> Described;
    /// The same with the name of the component, to be drawn with. Whoever draws this data
    /// calls this, also a function of a panel that is no component.
    fn said(data: &Self::Data) -> Said {
        let mut said = Self::describe(data);
        said.belongs_to(type_name(std::any::type_name::<Self>()), false);
        Said::new(said)
    }
}

/// The name of a type without its path.
fn type_name(path: &'static str) -> &'static str {
    path.rsplit("::").next().unwrap_or(path)
}

/// What a component, or a part of one, says of itself.
///
/// A component that stands inside another one, such as a button on a row, is no part of
/// it: it describes itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    /// See [`Described::component`].
    component: &'static str,
    /// See [`Described::is_part`].
    part: bool,
    /// What kind of thing it is, with what that kind needs.
    pub kind: Kind,
    /// Why it cannot be used now, if it cannot. What reports presses does so while it
    /// sleeps: what one does then is for the engine to say.
    pub asleep: Option<Reason>,
    /// Why it may not be used at all, or only be read, if that is so.
    pub locked: Option<Reason>,
    /// What else is true of it now.
    pub states: Vec<State>,
    /// What it reports.
    pub reports: Reports,
    /// What it draws that is told of or answers by itself, in its order.
    pub parts: Vec<Described>,
}

/// What a thing reports to the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reports {
    /// Nothing. The hand goes through to what is under it.
    #[default]
    Nothing,
    /// A press, and the pointer on it, as this part.
    Press(Part),
    /// The hand that drags on the line of this field.
    Line(Id),
    /// The same on a picture, and the pointer over it. What is where, the picture's owner
    /// knows.
    Picture(Id),
    /// The same, but only at some places of the picture: there may be other fields on it.
    /// Where they are is said where it is drawn, see [`Said::track_in`].
    Places(Id),
}

/// The kinds of things the design has. Each holds what has to be known of it, so that a
/// switch without a name or a position does not compile.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// It does something when it is pressed.
    Button {
        /// What it does.
        name: SharedString,
        /// Whether it is down, for one that stays down.
        on: Option<bool>,
    },
    /// It is on or off.
    Switch {
        /// What it switches.
        name: SharedString,
        /// How it stands.
        position: Position,
    },
    /// One of several. Its parts are the options.
    Choice {
        /// What is chosen.
        name: SharedString,
    },
    /// One of the options of a choice.
    Option {
        /// What it is called.
        name: SharedString,
        /// It is the chosen one.
        chosen: bool,
    },
    /// A value on a line. The hand drags it.
    Slider {
        /// What it sets.
        name: SharedString,
        /// The value in words.
        value: SharedString,
    },
    /// A number that is typed or counted up and down.
    Number {
        /// What it counts.
        name: SharedString,
        /// The number with its unit. Empty while nothing is typed.
        value: SharedString,
    },
    /// A network address. Its parts are its numbers.
    Address {
        /// What it is the address of.
        name: SharedString,
        /// All of it.
        value: SharedString,
    },
    /// A text that can be typed.
    Text {
        /// What belongs there.
        name: SharedString,
        /// What is typed there.
        value: Typed,
    },
    /// A line of a page with something that can be set in it. What stands there is told by
    /// itself, with the name and the reason of the line. Only words are told here.
    Field {
        /// What it sets.
        name: SharedString,
        /// The words that stand there, if it is no more than words.
        words: Option<Typed>,
    },
    /// The box that the list is searched with. Assistive technology is told of the text in
    /// it, which has its name.
    Search,
    /// The line of tabs under a page. Its parts are the tabs.
    Tabs,
    /// One of the tabs.
    Tab {
        /// What is in it.
        name: SharedString,
        /// It is the one that is seen.
        open: bool,
        /// Which one it is, counted from 1.
        at: usize,
        /// How many there are.
        of: usize,
    },
    /// The list of a panel.
    List {
        /// How many rows it has.
        count: usize,
    },
    /// A thing in the list.
    Row {
        /// What the thing is called, with what tells it from another one of that name.
        name: SharedString,
        /// It is the chosen one.
        chosen: bool,
    },
    /// The box that picks a row, while several rows are being picked.
    Tick {
        /// The row that it picks.
        name: SharedString,
        /// The row is picked.
        picked: bool,
    },
    /// What stands over things that belong together.
    Heading {
        /// What they are called.
        name: SharedString,
    },
    /// A picture or a chart that says something.
    Picture {
        /// What it shows.
        name: SharedString,
        /// The same in a sentence, if there is more to say than its name.
        value: Option<SharedString>,
    },
    /// Several things on one picture, which the hand takes or presses there. Its parts are
    /// the things.
    Things {
        /// What they are.
        name: SharedString,
    },
    /// One of the things on a picture.
    Thing {
        /// What it is called.
        name: SharedString,
        /// It is the chosen one.
        chosen: bool,
    },
    /// A question over the panel, which has to be answered first.
    Question {
        /// What is asked.
        text: SharedString,
    },
    /// Something that comes up by itself.
    Message {
        /// Who it is from.
        name: SharedString,
        /// What it says.
        text: SharedString,
        /// How it sounds.
        tone: Tone,
    },
    /// The line that says what just happened.
    Status {
        /// The whole sentence, also if only a part of it is drawn.
        text: SharedString,
        /// How it sounds.
        tone: Tone,
    },
    /// A key that stands by itself, and what it does.
    Key {
        /// The key and what it does, such as "Enter: Open".
        name: SharedString,
    },
    /// The whole panel.
    Panel,
    /// Words to read, which nothing can be done with. Assistive technology is not told
    /// of them yet.
    Words {
        /// What they are about, if they are about something.
        name: Option<SharedString>,
        /// The words.
        text: SharedString,
    },
    /// The place on a thing where the hand takes hold of its value.
    Track,
    /// It gives other things their place and says nothing itself.
    Holder,
    /// It is only to be seen. What it means is said by what it stands on.
    Ornament,
}

/// What is typed somewhere, as far as others may know it. Of a secret that is its length,
/// also while its letters are shown: whatever is made from a description, and whatever
/// prints one, cannot give it away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// The text.
    Text(SharedString),
    /// So many letters of a secret.
    Secret(usize),
}

impl<T: Into<SharedString>> From<T> for Typed {
    fn from(text: T) -> Self {
        Self::Text(text.into())
    }
}

impl Typed {
    /// A secret. Its letters are counted, and not kept.
    pub fn secret(text: &str) -> Self {
        Self::Secret(text.graphemes(true).filter(|it| *it != "\n").count())
    }

    /// As it is told: a dot for each letter of a secret.
    pub fn told(&self) -> SharedString {
        match self {
            Self::Text(text) => text.clone(),
            Self::Secret(length) => DOT.repeat(*length).into(),
        }
    }
}

/// What can be true of a thing beside what its [`Kind`] holds.
///
/// A new state belongs here only if things of several panels can have it. What one panel
/// knows of its things it says in its own words, with [`Described::says`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The marker of the keyboard is on it.
    Marked,
    /// It takes the keys.
    Editing,
    /// It is at work.
    Busy,
    /// It removes something.
    Danger,
    /// Several things have different values here.
    Mixed,
    /// Its value cannot be saved as it is.
    Invalid,
    /// Saving it failed, or something in it did.
    Failed,
    /// It is being saved.
    Saving,
    /// It waits until another one is saved.
    Waiting,
    /// Something in it is not saved.
    Unsaved,
    /// It was asked for, and could not be saved.
    Wanted,
    /// The thing is in use now.
    Live,
    /// The thing is out of reach.
    Away,
    /// The thing is gone.
    Gone,
    /// What its panel says of it, in the words of the panel. It may not be empty: see
    /// [`Described::says`].
    Said(SharedString),
}

impl State {
    /// How it is told in words. `None` for what nobody has to be told: where the marker is,
    /// what takes the keys, and that something removes what its name says it removes.
    pub fn told(&self) -> Option<&str> {
        Some(match self {
            Self::Marked | Self::Editing | Self::Danger => return None,
            Self::Busy => "Busy",
            Self::Mixed => "Several values",
            Self::Invalid => "Not valid",
            Self::Failed => "Failed",
            Self::Saving => "Being saved",
            Self::Waiting => "Waits to be saved",
            Self::Unsaved => "Not saved",
            Self::Wanted => "Asked for, not saved",
            Self::Live => "In use",
            Self::Away => "Out of reach",
            Self::Gone => "Gone",
            Self::Said(words) => words,
        })
    }
}

impl Kind {
    /// What assistive technology is told that it is. `None` for what it is not told of.
    pub fn role(&self) -> Option<Role> {
        Some(match self {
            Self::Button { .. } => Role::Button,
            Self::Switch { .. } => Role::Switch,
            Self::Choice { .. } => Role::RadioGroup,
            Self::Option { .. } => Role::RadioButton,
            Self::Slider { .. } => Role::Slider,
            Self::Number { .. } => Role::SpinButton,
            Self::Address { .. } => Role::Group,
            Self::Text { value, .. } => match value {
                Typed::Text(_) => Role::TextInput,
                Typed::Secret(_) => Role::PasswordInput,
            },
            Self::Field { words, .. } => match words {
                Some(_) => Role::Group,
                None => return None,
            },
            Self::Tabs => Role::TabList,
            Self::Tab { .. } => Role::Tab,
            Self::List { .. } => Role::List,
            Self::Row { .. } => Role::ListItem,
            Self::Tick { .. } => Role::CheckBox,
            Self::Heading { .. } => Role::Heading,
            Self::Picture { .. } => Role::Image,
            Self::Things { .. } => Role::ListBox,
            Self::Thing { .. } => Role::ListBoxOption,
            Self::Question { .. } => Role::AlertDialog,
            Self::Message { .. } => Role::Alert,
            Self::Status { .. } => Role::Status,
            Self::Key { .. } => Role::Note,
            Self::Panel => Role::Group,
            Self::Search | Self::Words { .. } | Self::Track | Self::Holder | Self::Ornament => {
                return None;
            }
        })
    }

    /// What it is called, so that it can be told from all else on the screen. The status
    /// line is called what it says, and a message whom it is from and what it says.
    pub fn name(&self) -> Option<SharedString> {
        Some(match self {
            Self::Button { name, .. }
            | Self::Switch { name, .. }
            | Self::Choice { name }
            | Self::Option { name, .. }
            | Self::Slider { name, .. }
            | Self::Number { name, .. }
            | Self::Address { name, .. }
            | Self::Text { name, .. }
            | Self::Field { name, .. }
            | Self::Tab { name, .. }
            | Self::Row { name, .. }
            | Self::Heading { name }
            | Self::Picture { name, .. }
            | Self::Things { name }
            | Self::Thing { name, .. }
            | Self::Key { name } => name.clone(),
            Self::Tick { name, .. } => format!("Pick {name}").into(),
            Self::Message { name, text, .. } => format!("{name}: {text}").into(),
            // The button that does it often has the same words.
            Self::Question { text } => format!("Question: {text}").into(),
            Self::Status { text, .. } => text.clone(),
            Self::Words { name, .. } => return name.clone(),
            Self::Tabs
            | Self::List { .. }
            | Self::Search
            | Self::Panel
            | Self::Track
            | Self::Holder
            | Self::Ornament => return None,
        })
    }
}

/// What assistive technology is told of a thing beside its role, its name and its
/// description.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stand {
    /// Its value in words.
    pub value: Option<SharedString>,
    /// Whether it is on.
    pub on: Option<Toggled>,
    /// Whether it is the chosen one.
    pub chosen: Option<bool>,
    /// Which one of several it is, counted from 1.
    pub at: Option<usize>,
    /// How many there are of them, or in it.
    pub of: Option<usize>,
    /// What the three positions of a switch do not say. It begins the description.
    pub words: Option<&'static str>,
}

impl Kind {
    /// What else is told of it. This is the one place that says it, and every kind has to be
    /// named here.
    pub fn stand(&self) -> Stand {
        let none = Stand::default();
        let turned = |on: bool| Stand {
            on: Some(on.into()),
            ..Stand::default()
        };
        let value = |value: &SharedString| Stand {
            value: Some(value.clone()),
            ..Stand::default()
        };
        match self {
            Self::Button { on, .. } => on.map(turned).unwrap_or_default(),
            Self::Switch { position, .. } => match position {
                Position::On => turned(true),
                Position::Off => turned(false),
                // All three are neither on nor off.
                Position::Mixed | Position::Unknown | Position::Doubt => Stand {
                    on: Some(Toggled::Mixed),
                    words: Some(match position {
                        Position::Mixed => "On for some",
                        Position::Doubt => "Not known, it may be on",
                        _ => "Not known",
                    }),
                    ..none
                },
            },
            Self::Option { chosen: on, .. } | Self::Tick { picked: on, .. } => turned(*on),
            Self::Slider { value: it, .. }
            | Self::Number { value: it, .. }
            | Self::Address { value: it, .. }
            | Self::Picture {
                value: Some(it), ..
            } => value(it),
            Self::Text { value: it, .. }
            | Self::Field {
                words: Some(it), ..
            } => value(&it.told()),
            Self::Tab { open, at, of, .. } => Stand {
                chosen: Some(*open),
                at: Some(*at),
                of: Some(*of),
                ..none
            },
            Self::List { count } => Stand {
                of: Some(*count),
                ..none
            },
            Self::Row { chosen, .. } | Self::Thing { chosen, .. } => Stand {
                chosen: Some(*chosen),
                ..none
            },
            Self::Choice { .. }
            | Self::Field { words: None, .. }
            | Self::Search
            | Self::Tabs
            | Self::Heading { .. }
            | Self::Picture { value: None, .. }
            | Self::Things { .. }
            | Self::Question { .. }
            | Self::Message { .. }
            | Self::Status { .. }
            | Self::Key { .. }
            | Self::Panel
            | Self::Words { .. }
            | Self::Track
            | Self::Holder
            | Self::Ornament => none,
        }
    }
}

impl Described {
    /// Something of this kind that can be used and reports nothing.
    pub fn new(kind: Kind) -> Self {
        Self {
            component: "",
            part: false,
            kind,
            asleep: None,
            locked: None,
            states: Vec::new(),
            reports: Reports::Nothing,
            parts: Vec::new(),
        }
    }

    /// Why it cannot be used now, if it cannot.
    #[must_use]
    pub fn asleep(mut self, asleep: Option<Reason>) -> Self {
        self.asleep = asleep;
        self
    }

    /// Why it may not be used at all, or only be read, if that is so. That does not pass by
    /// itself, as what keeps it asleep can.
    #[must_use]
    pub fn locked(mut self, locked: Option<Reason>) -> Self {
        self.locked = locked;
        self
    }

    /// `state` is true of it, if `so`.
    #[must_use]
    pub fn is(mut self, state: State, so: bool) -> Self {
        if so {
            self.states.push(state);
        }
        self
    }

    /// What is true of it in the words of its panel, such as "Nothing comes through", or what
    /// a sign on it says that stands there without words. Empty words say nothing.
    #[must_use]
    pub fn says(self, words: impl Into<SharedString>) -> Self {
        let words = words.into();
        let so = !words.is_empty();
        self.is(State::Said(words), so)
    }

    /// What it reports.
    #[must_use]
    pub fn reports(mut self, reports: Reports) -> Self {
        self.reports = reports;
        self
    }

    /// The hand takes hold of it on its line.
    #[must_use]
    pub fn with_line(self, id: Id) -> Self {
        self.with([Self::new(Kind::Track).reports(Reports::Line(id))])
    }

    /// The hand takes hold of it on its picture.
    #[must_use]
    pub fn with_picture(self, id: Id) -> Self {
        self.with([Self::new(Kind::Track).reports(Reports::Picture(id))])
    }

    /// The hand takes hold of it at some places of its picture, and nowhere else. It presses
    /// it there too, and not on all that it is put on.
    #[must_use]
    pub fn with_places(self, id: Id) -> Self {
        self.with([Self::new(Kind::Track).reports(Reports::Places(id))])
    }

    /// The things on it, each of the kind [`Kind::Thing`]. Each reports a press as an option
    /// of this field, counted from 0 in their order. What is on the screen of them is drawn
    /// with [`Said::things`].
    #[must_use]
    pub fn with_things(self, id: Id, things: impl IntoIterator<Item = Self>) -> Self {
        let things = things.into_iter().zip(0..);
        self.with(things.map(|(thing, at)| {
            debug_assert!(matches!(thing.kind, Kind::Thing { .. }), "{thing:?}");
            thing.reports(Reports::Press(Part::Field(id, Spot::Option(at))))
        }))
    }

    /// The hand reaches it only at its places.
    fn is_placed(&self) -> bool {
        let mut parts = self.parts.iter();
        parts.any(|it| matches!(it.reports, Reports::Places(_)))
    }

    /// Its parts.
    #[must_use]
    pub fn with(mut self, parts: impl IntoIterator<Item = Self>) -> Self {
        self.parts.extend(parts);
        self
    }

    /// The component that said it, or that it is a part of. Empty for what was described
    /// without one.
    pub fn component(&self) -> &'static str {
        self.component
    }

    /// What assistive technology is told that it is, if it is told of it.
    pub fn role(&self) -> Option<Role> {
        self.kind.role()
    }

    /// What assistive technology is told that it is called.
    pub fn name(&self) -> Option<SharedString> {
        self.kind.name()
    }

    /// What assistive technology is told of it beside its name and its value: how it stands,
    /// and last why it sleeps or is locked. What two of them say is told once. GPUI cannot say by itself
    /// that something sleeps, that it is at work or that it is wrong.
    pub fn description(&self) -> Option<SharedString> {
        let position = self.kind.stand().words;
        let states = self.states.iter().filter_map(|state| state.told());
        let why = self.reasons().map(|why| why.text().as_ref());
        let mut all: Vec<&str> = Vec::new();
        for words in position.into_iter().chain(states).chain(why) {
            if !all.contains(&words) {
                all.push(words);
            }
        }
        (!all.is_empty()).then(|| all.join(" · ").into())
    }

    /// Why it cannot be used now, and why it may not be used at all, if either is so.
    pub fn reasons(&self) -> impl Iterator<Item = &Reason> {
        self.asleep.iter().chain(&self.locked)
    }

    /// What assistive technology can do with it. A text that is typed tells its owner of a
    /// press by itself, and takes the keys.
    pub fn answers(&self) -> &'static [AccessibleAction] {
        match (&self.kind, self.reports) {
            (Kind::Text { .. }, _) => &[AccessibleAction::Click, AccessibleAction::Focus],
            (_, Reports::Press(_)) => &[AccessibleAction::Click],
            _ => &[],
        }
    }

    /// Whether it is a part of that component, and not all of it.
    pub fn is_part(&self) -> bool {
        self.part
    }

    fn belongs_to(&mut self, component: &'static str, part: bool) {
        (self.component, self.part) = (component, part);
        for part in &mut self.parts {
            part.belongs_to(component, true);
        }
    }

    /// The one of its parts that is so. A component that draws a part which it did not
    /// describe stops a debug build. Else that part says nothing and does not answer.
    pub fn part(&self, is_it: impl Fn(&Self) -> bool) -> Self {
        let found = self.parts.iter().find(|it| is_it(it));
        debug_assert!(found.is_some(), "{self:?} has no such part");
        found.cloned().unwrap_or_else(|| Self::new(Kind::Ornament))
    }

    /// The one of its parts that reports a press as this.
    pub fn at(&self, part: Part) -> Self {
        self.part(|it| it.reports == Reports::Press(part))
    }

    /// The same for a panel's own picture, which no component describes.
    ///
    /// Only the crate `frame` may call it, for what a panel gives it: see `ui/clippy.toml`.
    pub fn of_a_panel(self) -> Said {
        Said::new(self)
    }
}

/// A component that is declared, without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declared {
    /// See [`Component::PURPOSE`].
    pub purpose: &'static str,
    /// See [`Component::SCENES`].
    pub scenes: &'static [&'static str],
    /// The type with its path, such as `kit::chart::graph::Chart`.
    pub path: &'static str,
}

impl Declared {
    pub(crate) fn of<C: Component>() -> Self {
        Self {
            purpose: C::PURPOSE,
            scenes: C::SCENES,
            path: std::any::type_name::<C>(),
        }
    }

    /// The name of the type.
    pub fn type_name(&self) -> &'static str {
        type_name(self.path)
    }

    /// The file it is in, from `ui/kit/src`.
    pub fn file(&self) -> String {
        let within = self.path.split("::").skip(1);
        let folders: Vec<_> = within.take_while(|it| *it != self.type_name()).collect();
        folders.join("/") + ".rs"
    }
}

/// Every component of the kit. Each file names its own; a test says so if one is not here.
pub fn components() -> Vec<Declared> {
    use crate::*;
    let files = [
        address::COMPONENTS,
        button::COMPONENTS,
        chart::drawing::COMPONENTS,
        chart::fitted::COMPONENTS,
        chart::graph::COMPONENTS,
        chip::COMPONENTS,
        choice::COMPONENTS,
        fan::COMPONENTS,
        field_row::COMPONENTS,
        flow::COMPONENTS,
        frame::COMPONENTS,
        head::COMPONENTS,
        lane::COMPONENTS,
        lines::COMPONENTS,
        list::COMPONENTS,
        page::COMPONENTS,
        picture::COMPONENTS,
        question::COMPONENTS,
        ring::COMPONENTS,
        row::COMPONENTS,
        scroll::COMPONENTS,
        seek::COMPONENTS,
        sheet::COMPONENTS,
        slider::COMPONENTS,
        status::COMPONENTS,
        stepper::COMPONENTS,
        switch::COMPONENTS,
        tabs::COMPONENTS,
        text_field::COMPONENTS,
        tiles::COMPONENTS,
        tip::COMPONENTS,
        toast::COMPONENTS,
        vessel::COMPONENTS,
    ];
    let all = files.into_iter().flatten();
    all.map(|declared| declared()).collect()
}
