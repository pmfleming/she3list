//! What a component says of itself, in one place.
//!
//! Every component implements [`Component`]. Its `describe` turns the plain data that it
//! draws into a [`Described`]: what kind of thing it is, its name, how it stands, why it
//! sleeps, what it reports, and the parts of it that answer to the hand. It is a pure
//! function, so it can be asked without a window.
//!
//! All that is known of a component from outside is read from there. Role, name and state
//! for assistive technology and the reports of a press come from [`Described::put_on`], the
//! only place in the kit that sets them. `COMPONENTS.md` is written from the
//! declarations, and the tests go through [`components`].

use gpui::{Div, Role, SharedString, Stateful, StatefulInteractiveElement as _, Toggled};

use crate::buffer::DOT;
use crate::reason::Reason;
use crate::seam::{Part, Reporter};
use crate::status::Tone;
use crate::switch::Position;

/// Something the kit draws.
pub trait Component {
    /// What it is described from: its plain data, or the component itself where the data
    /// alone does not say how it stands.
    type Data;
    /// What it is called in the documents.
    const NAME: &'static str;
    /// The scenes of the gallery that show it. At least one.
    const SCENES: &'static [&'static str];
    /// What it says of itself: its parts first, and itself last. All of it is made here,
    /// so that a reader, and the documents, find it in one place.
    fn describe(data: &Self::Data) -> Described;
}

/// What a component, or a part of one, says of itself.
///
/// A component that stands inside another one, such as a button on a row, is no part of
/// it: it describes itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    /// What kind of thing it is, with what that kind needs.
    pub kind: Kind,
    /// Why it cannot be used now, if it cannot. It still reports presses: the engine
    /// answers them with the reason.
    pub asleep: Option<Reason>,
    /// What else is true of it now.
    pub states: Vec<State>,
    /// What a press on it reports. `None` if it does not answer.
    pub part: Option<Part>,
    /// The parts that answer by themselves, in their order.
    pub parts: Vec<Described>,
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
    /// A line of a page with something that can be set in it.
    Field {
        /// What it sets.
        name: SharedString,
    },
    /// The box that the list is searched with.
    Search {
        /// What it is called.
        name: SharedString,
    },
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
        /// What the thing is called.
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

impl Typed {
    /// As it is told: a dot for each letter of a secret.
    pub fn told(&self) -> SharedString {
        match self {
            Self::Text(text) => text.clone(),
            Self::Secret(length) => DOT.repeat(*length).into(),
        }
    }
}

/// What can be true of a thing beside what its [`Kind`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    Quiet,
    /// The thing may not be used.
    Blocked,
    /// The thing is gone.
    Gone,
    /// It can only be read, among things that can be set.
    Locked,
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
            Self::Field { .. } => Role::Group,
            Self::Search { .. } => Role::Search,
            Self::Tabs => Role::TabList,
            Self::Tab { .. } => Role::Tab,
            Self::List { .. } => Role::List,
            Self::Row { .. } => Role::ListItem,
            Self::Tick { .. } => Role::CheckBox,
            Self::Heading { .. } => Role::Heading,
            Self::Picture { .. } => Role::Image,
            Self::Question { .. } => Role::AlertDialog,
            Self::Message { .. } => Role::Alert,
            Self::Status { .. } => Role::Status,
            Self::Key { .. } => Role::Note,
            Self::Panel => Role::Group,
            Self::Words { .. } | Self::Holder | Self::Ornament => return None,
        })
    }

    /// What it is called. A question and the status line are called what they say.
    pub fn name(&self) -> Option<&SharedString> {
        match self {
            Self::Button { name, .. }
            | Self::Switch { name, .. }
            | Self::Choice { name }
            | Self::Option { name, .. }
            | Self::Slider { name, .. }
            | Self::Number { name, .. }
            | Self::Address { name, .. }
            | Self::Text { name, .. }
            | Self::Field { name }
            | Self::Search { name }
            | Self::Tab { name, .. }
            | Self::Row { name, .. }
            | Self::Tick { name, .. }
            | Self::Heading { name }
            | Self::Picture { name, .. }
            | Self::Key { name }
            | Self::Message { name, .. } => Some(name),
            Self::Question { text } | Self::Status { text, .. } => Some(text),
            Self::Words { name, .. } => name.as_ref(),
            Self::Tabs | Self::List { .. } | Self::Panel | Self::Holder | Self::Ornament => None,
        }
    }
}

impl Described {
    /// Something of this kind that can be used and does not answer to a press.
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            asleep: None,
            states: Vec::new(),
            part: None,
            parts: Vec::new(),
        }
    }

    /// Why it cannot be used now, if it cannot.
    #[must_use]
    pub fn asleep(mut self, asleep: Option<Reason>) -> Self {
        self.asleep = asleep;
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

    /// What a press on it reports.
    #[must_use]
    pub fn reports(mut self, part: Part) -> Self {
        self.part = Some(part);
        self
    }

    /// Its parts.
    #[must_use]
    pub fn with(mut self, parts: impl IntoIterator<Item = Self>) -> Self {
        self.parts.extend(parts);
        self
    }

    /// The one of its parts that reports this.
    pub fn at(&self, part: Part) -> Option<&Self> {
        self.parts.iter().find(|it| it.part == Some(part))
    }

    /// Makes `element` what this says: its role, its name and its state for assistive
    /// technology, and its reports to `reporter`. Components that answer to nothing have
    /// no reporter.
    pub fn put_on(&self, element: Stateful<Div>, reporter: Option<&Reporter>) -> Stateful<Div> {
        debug_assert!(
            self.part.is_none() || reporter.is_some(),
            "{self:?} has nobody to report to"
        );
        let toggled = |on| if on { Toggled::True } else { Toggled::False };
        let element = match self.kind.role() {
            Some(role) => element.role(role),
            None => element,
        };
        let element = match self.kind.name() {
            Some(name) => element.aria_label(name.clone()),
            None => element,
        };
        let element = match &self.kind {
            Kind::Button { on: Some(on), .. } => element.aria_toggled(toggled(*on)),
            Kind::Switch { position, .. } => element.aria_toggled(match position {
                Position::Off => Toggled::False,
                Position::On => Toggled::True,
                Position::Mixed | Position::Unknown => Toggled::Mixed,
            }),
            Kind::Option { chosen, .. } => element.aria_toggled(toggled(*chosen)),
            Kind::Tick { picked, .. } => element.aria_toggled(toggled(*picked)),
            Kind::Slider { value, .. }
            | Kind::Number { value, .. }
            | Kind::Address { value, .. }
            | Kind::Picture {
                value: Some(value), ..
            } => element.aria_value(value.clone()),
            Kind::Text { value, .. } => element.aria_value(value.told()),
            Kind::Tab { open, at, of, .. } => element
                .aria_selected(*open)
                .aria_position_in_set(*at)
                .aria_size_of_set(*of),
            Kind::List { count } => element.aria_size_of_set(*count),
            Kind::Row { chosen, .. } => element.aria_selected(*chosen),
            _ => element,
        };
        // GPUI cannot say that something sleeps, only why. It has one place for that and for
        // the text of a message.
        let text = match &self.kind {
            Kind::Message { text, .. } => Some(text),
            _ => None,
        };
        let why = self.asleep.as_ref().map(Reason::text);
        let element = match (text, why) {
            (Some(text), Some(why)) => element.aria_description(format!("{text} · {why}")),
            (Some(only), None) | (None, Some(only)) => element.aria_description(only.clone()),
            (None, None) => element,
        };
        match (self.part, reporter) {
            (Some(part), Some(reporter)) => reporter.attach(element, part),
            _ => element,
        }
    }
}

/// A component that is declared, without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declared {
    /// See [`Component::NAME`].
    pub name: &'static str,
    /// See [`Component::SCENES`].
    pub scenes: &'static [&'static str],
    /// The type with its path, such as `kit::chart::graph::Chart`.
    pub path: &'static str,
}

impl Declared {
    fn of<C: Component>() -> Self {
        Self {
            name: C::NAME,
            scenes: C::SCENES,
            path: std::any::type_name::<C>(),
        }
    }

    /// The name of the type.
    pub fn type_name(&self) -> &'static str {
        self.path.rsplit("::").next().unwrap_or(self.path)
    }

    /// The file it is in, from `ui/kit/src`.
    pub fn file(&self) -> String {
        let within = self.path.split("::").skip(1);
        let folders: Vec<_> = within.take_while(|it| *it != self.type_name()).collect();
        folders.join("/") + ".rs"
    }
}

/// Every component of the kit. A new one is added here; a test says so if it is not.
pub fn components() -> Vec<Declared> {
    use crate::*;
    vec![
        Declared::of::<address::Address>(),
        Declared::of::<button::Button>(),
        Declared::of::<chart::Chart>(),
        Declared::of::<chart::Drawing>(),
        Declared::of::<chart::Fitted>(),
        Declared::of::<chip::Badge>(),
        Declared::of::<chip::Chip>(),
        Declared::of::<choice::Choice>(),
        Declared::of::<choice::Reel>(),
        Declared::of::<field_row::Card>(),
        Declared::of::<field_row::FieldRow>(),
        Declared::of::<frame::Frame>(),
        Declared::of::<head::ListHead>(),
        Declared::of::<head::PageBody>(),
        Declared::of::<head::PageHead>(),
        Declared::of::<lines::ClockLine>(),
        Declared::of::<lines::KeysLine>(),
        Declared::of::<lines::KnownLine>(),
        Declared::of::<lines::LogLine>(),
        Declared::of::<lines::Note>(),
        Declared::of::<lines::ReadLine>(),
        Declared::of::<list::List>(),
        Declared::of::<page::Gauges>(),
        Declared::of::<page::Nothing>(),
        Declared::of::<page::PageBones>(),
        Declared::of::<page::PagePicture>(),
        Declared::of::<page::Picked>(),
        Declared::of::<page::Shelf>(),
        Declared::of::<page::StandIn>(),
        Declared::of::<picture::Artwork>(),
        Declared::of::<question::Picture>(),
        Declared::of::<question::Question>(),
        Declared::of::<ring::Ring>(),
        Declared::of::<row::Heading>(),
        Declared::of::<row::Row>(),
        Declared::of::<scroll::ScrollArea>(),
        Declared::of::<seek::Seek>(),
        Declared::of::<sheet::Sheet>(),
        Declared::of::<sheet::SheetCard>(),
        Declared::of::<slider::Pair>(),
        Declared::of::<slider::Slider>(),
        Declared::of::<status::Status>(),
        Declared::of::<stepper::Stepper>(),
        Declared::of::<switch::Switch>(),
        Declared::of::<tabs::Tabs>(),
        Declared::of::<text_field::TextField>(),
        Declared::of::<tiles::Tiles>(),
        Declared::of::<tip::Tip>(),
        Declared::of::<toast::Toast>(),
    ]
}

/// The files of the kit that hold no component, and what they hold instead. Every other
/// file has at least one.
pub const NO_COMPONENTS: &[(&str, &str)] = &[
    ("assets.rs", "the font and the pictures, as GPUI loads them"),
    ("buffer.rs", "the text of a text field, without a window"),
    ("chart/label.rs", "room for words on a chart"),
    ("chart/line.rs", "a line through values"),
    ("chart/mod.rs", "the names of the charts"),
    ("chart/scale.rs", "values as places"),
    ("declare.rs", "what a component says of itself"),
    ("icons.rs", "the signs and the pictures of the design"),
    ("lib.rs", "the names of the kit"),
    ("reason.rs", "why something sleeps"),
    ("seam.rs", "what the kit reports"),
    ("theme.rs", "colours and letters, as GPUI takes them"),
    ("tokens.rs", "the numbers of the design"),
];
