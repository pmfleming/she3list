//! What a component says of itself, in one place.
//!
//! Every component implements [`Component`]. Its `describe` turns the plain data that it
//! draws into a [`Described`]: what kind of thing it is, its name, how it stands, why it
//! sleeps, what it reports, and the parts of it that are told of or answer to the hand. It is
//! a pure function, so it can be asked without a window.
//!
//! All that is known of a component from outside is read from there. Role, name and state
//! for assistive technology and all that it reports come from [`Described::put_on`], the
//! only place in the kit that attaches them. What it puts on, the tests read from
//! [`crate::drawn`].

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "this is the one place, see ui/clippy.toml"
)]

mod attach;

use gpui::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Role,
    SharedString, Size, Stateful, StatefulInteractiveElement as _, Styled as _, Toggled, div,
};

use crate::behind::is_behind;
use crate::buffer::DOT;
use crate::drawn;
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::status::Tone;
use crate::switch::Position;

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
    fn said(data: &Self::Data) -> Described {
        let mut said = Self::describe(data);
        said.belongs_to(type_name(std::any::type_name::<Self>()), false);
        said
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
    /// A press on this field, and the hand and the pointer as on its picture, but only on a
    /// piece of it: the picture has other fields on it too. Places are counted from the
    /// corner of the whole picture.
    Piece {
        /// The field.
        id: Id,
        /// Where the piece begins on the picture.
        at: Point<Pixels>,
        /// How large the picture is.
        whole: Size<Pixels>,
    },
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
        words: Option<SharedString>,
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

impl State {
    /// How it is told in words. `None` for what nobody has to be told: where the marker is,
    /// what takes the keys, and that something removes what its name says it removes.
    pub fn told(self) -> Option<&'static str> {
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
            Self::Quiet => "Out of reach",
            Self::Blocked => "Not allowed",
            Self::Gone => "Gone",
            Self::Locked => "Only to read",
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

impl Described {
    /// Something of this kind that can be used and reports nothing.
    pub fn new(kind: Kind) -> Self {
        Self {
            component: "",
            part: false,
            kind,
            asleep: None,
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

    /// `state` is true of it, if `so`.
    #[must_use]
    pub fn is(mut self, state: State, so: bool) -> Self {
        if so {
            self.states.push(state);
        }
        self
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
    /// and last why it sleeps. GPUI cannot say by itself that something sleeps, that it is at
    /// work or that it is wrong.
    pub fn description(&self) -> Option<SharedString> {
        let position = match self.kind {
            // Both stand in the middle.
            Kind::Switch { position, .. } => match position {
                Position::Mixed => Some("On for some"),
                Position::Unknown => Some("Not known"),
                Position::On | Position::Off => None,
            },
            _ => None,
        };
        let states = self.states.iter().filter_map(|state| state.told());
        let why = self.asleep.as_ref().map(|why| why.text().as_ref());
        let all: Vec<&str> = position.into_iter().chain(states).chain(why).collect();
        (!all.is_empty()).then(|| all.join(" · ").into())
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

    /// What lies over its line or its picture, where the hand takes hold of it. It fills
    /// what it stands in.
    pub fn track(&self, reporter: &Reporter) -> impl IntoElement + use<> {
        let track = self.part(|it| it.kind == Kind::Track);
        track.put_on(div().id("track").absolute().inset_0(), Some(reporter))
    }

    /// For a thing that is not told of and reports nothing. It changes nothing about
    /// `element`; the tests learn that it was drawn.
    pub fn put_plain<E>(&self, element: E) -> E {
        debug_assert!(
            self.kind.role().is_none() && self.reports == Reports::Nothing,
            "{self:?} goes on an element with `put_on`"
        );
        drawn::keep(self, None, true, false);
        element
    }

    /// Makes `element` what this says: its role, its name and its state for assistive
    /// technology, and all that it reports to `reporter`. Components that report nothing
    /// have no reporter.
    pub fn put_on(&self, mut element: Stateful<Div>, reporter: Option<&Reporter>) -> Stateful<Div> {
        debug_assert!(
            self.reports == Reports::Nothing || reporter.is_some(),
            "{self:?} has nobody to report to"
        );
        // What lies behind a question reports nothing either: the question is in the way.
        let role = self.kind.role().filter(|_| !is_behind());
        if drawn::is_watched() {
            let id = element.interactivity().element_id.clone();
            drawn::keep(self, id.as_ref(), true, role.is_some());
        }
        let toggled = |on| if on { Toggled::True } else { Toggled::False };
        let element = match role {
            Some(role) => element.role(role),
            None => element,
        };
        let element = match self.kind.name() {
            Some(name) => element.aria_label(name),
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
            }
            | Kind::Field {
                words: Some(value), ..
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
        let element = match self.description() {
            Some(words) => element.aria_description(words),
            None => element,
        };
        let Some(reporter) = reporter else {
            return element;
        };
        match self.reports {
            Reports::Nothing => element,
            Reports::Press(part) => attach::press(reporter, element, part),
            Reports::Line(id) => element.child(attach::track(reporter, id, false)),
            Reports::Picture(id) => element.child(attach::track(reporter, id, true)),
            Reports::Piece { id, at, whole } => {
                let part = Part::Field(id, Spot::Whole);
                let piece = attach::piece(reporter, id, at, whole);
                attach::press(reporter, element, part).child(piece)
            }
        }
    }

    /// The same for a text that is typed. It hears the mouse by itself, because it has to
    /// know between which letters that is, and tells its owner. So what assistive technology
    /// presses goes to it too.
    pub(crate) fn put_on_text(
        &self,
        element: Stateful<Div>,
        pressed: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        attach::told_press(self.put_on(element, None), move |_, cx| pressed(cx))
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
    fn of<C: Component>() -> Self {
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
        Declared::of::<lane::Lane>(),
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
        Declared::of::<vessel::Grips>(),
        Declared::of::<vessel::Vessel>(),
    ]
}

/// The files of the kit that hold no component, and what they hold instead. Every other
/// file has at least one.
pub const NO_COMPONENTS: &[(&str, &str)] = &[
    ("assets.rs", "the font and the pictures, as GPUI loads them"),
    ("behind.rs", "what lies behind a question"),
    ("buffer.rs", "the text of a text field, without a window"),
    (
        "chart/ahead.rs",
        "what comes after the last value of a chart",
    ),
    ("chart/bars.rs", "a second measure on a chart"),
    ("chart/label.rs", "room for words on a chart, and around it"),
    ("chart/line.rs", "a line through values"),
    ("chart/mod.rs", "the names of the charts"),
    ("chart/scale.rs", "values as places"),
    ("declare.rs", "what a component says of itself"),
    (
        "declare/attach.rs",
        "how the hand reaches what reports something",
    ),
    ("drawn.rs", "what was drawn, for tests"),
    (
        "icons.rs",
        "the signs and the pictures of the design, and the small battery",
    ),
    ("letters.rs", "letters as they are seen"),
    ("lib.rs", "the names of the kit"),
    ("reason.rs", "why something sleeps"),
    ("seam.rs", "what the kit reports"),
    ("theme.rs", "colours and letters, as GPUI takes them"),
    ("tokens.rs", "the numbers of the design"),
];
