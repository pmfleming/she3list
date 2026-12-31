//! What the status bar says, as facts. Turning a fact into words is the
//! caller's work, so no old sentence is ever kept.

use super::field::{Address, Field, Mark, Value, Wording};
use super::ids::{FieldId, Label, OptionId};
use super::text::{Text, copy};

use super::view::Chord;

/// The colour of a sentence.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Tone {
    /// Plain.
    Plain,
    /// It worked.
    Ok,
    /// It waits, or is old.
    Warn,
    /// It failed.
    Err,
    /// It is being done.
    Busy,
    /// Why something was refused. Drawn plain, but it goes before the rest.
    Why,
}

/// The value of a field, ready to be put into words.
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Spoken {
    /// Nothing to say.
    Nothing,
    /// "on" or "off".
    Switch(bool),
    /// The name of an option, or a phrase of the panel.
    Named(Label),
    /// A number.
    Number(i64, Wording),
    /// Two numbers.
    Pair(i64, i64, Wording),
    /// An address.
    Address(Address),
    /// Words as they stand.
    Words(Text),
}

impl Clone for Spoken {
    fn clone(&self) -> Spoken {
        match self {
            Spoken::Nothing => Spoken::Nothing,
            Spoken::Switch(on) => Spoken::Switch(*on),
            Spoken::Named(l) => Spoken::Named(*l),
            Spoken::Number(n, w) => Spoken::Number(*n, *w),
            Spoken::Pair(a, b, w) => Spoken::Pair(*a, *b, *w),
            Spoken::Address(parts) => Spoken::Address(*parts),
            Spoken::Words(text) => Spoken::Words(copy(text)),
        }
    }
}

/// One sentence.
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Say {
    /// A sentence or a name of the panel.
    Own(Label),
    /// "Name unchanged"
    Unchanged(Label),
    /// "Name is not valid"
    NotValid(Label),
    /// "Name not saved"
    NotSaved(Label),
    /// "Name is not available"
    NotAvailable(Label),
    /// "Saving Name"
    Saving(Label),
    /// "Name saved", for a value that is not said.
    Saved {
        /// This field was left unchanged just before.
        after: Option<Label>,
        /// The field.
        name: Label,
    },
    /// "Volume 60%"
    Became {
        /// This field was left unchanged just before.
        after: Option<Label>,
        /// The field.
        name: Label,
        /// Its value.
        value: Spoken,
    },
    /// "Mode: Fast", while choosing.
    Choosing {
        /// The field.
        name: Label,
        /// Its value.
        value: Spoken,
    },
    /// "Trusted on. Space flips it"
    Flips {
        /// The field.
        name: Label,
        /// Its value.
        value: Spoken,
    },
    /// "Upper mark 80%. ↑ ↓ takes the other"
    HeldMark {
        /// Which mark.
        mark: Mark,
        /// Its value.
        value: i64,
        /// How it is written.
        wording: Wording,
    },
    /// "Pick several: Alt X"
    CommandKey {
        /// The command.
        name: Label,
        /// Its key.
        key: Chord,
    },
    /// "Open the page first: →"
    OpenThePage,
    /// "Nothing to change here"
    NothingToChange,
    /// "Copied"
    Copied,
    /// "Up to date"
    UpToDate,
    /// "Looked again, nothing changed"
    LookedAgain,
    /// "Still looking"
    StillLooking,
    /// "Theirs kept"
    TheirsKept,
    /// The log opens on this panel.
    LogOpens,
}

// Written out, as for values: the translator has no model for the clone of
// an `Option`.
impl Clone for Say {
    fn clone(&self) -> Say {
        match self {
            Say::Own(l) => Say::Own(*l),
            Say::Unchanged(l) => Say::Unchanged(*l),
            Say::NotValid(l) => Say::NotValid(*l),
            Say::NotSaved(l) => Say::NotSaved(*l),
            Say::NotAvailable(l) => Say::NotAvailable(*l),
            Say::Saving(l) => Say::Saving(*l),
            Say::Saved { after, name } => Say::Saved {
                after: *after,
                name: *name,
            },
            Say::Became { after, name, value } => Say::Became {
                after: *after,
                name: *name,
                value: value.clone(),
            },
            Say::Choosing { name, value } => Say::Choosing {
                name: *name,
                value: value.clone(),
            },
            Say::Flips { name, value } => Say::Flips {
                name: *name,
                value: value.clone(),
            },
            Say::HeldMark {
                mark,
                value,
                wording,
            } => Say::HeldMark {
                mark: *mark,
                value: *value,
                wording: *wording,
            },
            Say::CommandKey { name, key } => Say::CommandKey {
                name: *name,
                key: *key,
            },
            Say::OpenThePage => Say::OpenThePage,
            Say::NothingToChange => Say::NothingToChange,
            Say::Copied => Say::Copied,
            Say::UpToDate => Say::UpToDate,
            Say::LookedAgain => Say::LookedAgain,
            Say::StillLooking => Say::StillLooking,
            Say::TheirsKept => Say::TheirsKept,
            Say::LogOpens => Say::LogOpens,
        }
    }
}

/// A field that was left unchanged although it had been changed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Left {
    /// The field.
    pub field: FieldId,
    /// Its name.
    pub name: Label,
}

/// A sentence that stands for a while.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Word {
    /// What is said.
    pub say: Say,
    /// Its colour.
    pub tone: Tone,
    /// It tells that this field was left unchanged, and must not be lost to
    /// the next message.
    pub left: Option<Left>,
    /// When it goes, in milliseconds.
    pub until: u64,
}

/// What Enter does on a field.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum EnterDoes {
    /// Opens it.
    Edits,
    /// Flips it.
    Flips,
    /// Saves it.
    Saves,
    /// Something of the panel's own.
    Own(Label),
}

/// A key shown at the right end of the bar.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Hint {
    /// ↑ ↓
    UpDown,
    /// ← →
    LeftRight,
    /// Enter
    Enter(EnterDoes),
    /// Space
    SpaceFlips,
    /// Esc
    EscDrops,
    /// Tab
    TabNext,
}

/// The way out of a failed save.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Offer {
    /// Try again, or drop it.
    RetryOrDrop,
    /// Put yours over theirs, or keep theirs.
    YoursOrTheirs,
}

/// Where a sentence comes from. The order is the order of the rule "the bar
/// speaks in this order".
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Source {
    /// Why something was refused.
    Refusal,
    /// The value being typed is wrong.
    Wrong,
    /// A save failed.
    Failure,
    /// A save is on its way.
    Saving,
    /// Something that just happened.
    News,
    /// What the pointer is on.
    Pointed,
    /// The field the marker is on.
    Field,
    /// The question's own sentence.
    Question,
    /// The sentence at rest.
    Rest,
}

/// The whole status bar at one moment.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Line {
    /// Where the sentence comes from.
    pub source: Source,
    /// The sentence.
    pub say: Say,
    /// Its colour.
    pub tone: Tone,
    /// The sign of a service message stands at the left.
    pub service: bool,
    /// Retry and drop, at the right.
    pub offer: Option<Offer>,
    /// The keys that work now, at the right.
    pub hints: Vec<Hint>,
}

/// The value of a field as the bar tells it.
pub fn spoken(field: &Field) -> Spoken {
    if let super::field::Control::Own { said, .. } = &field.control {
        return match said {
            Some(l) => Spoken::Named(*l),
            None => Spoken::Nothing,
        };
    }
    match field.control.value() {
        Value::Switch(on) => Spoken::Switch(on),
        Value::Pick(Some(id)) => match option_name(field, id) {
            Some(l) => Spoken::Named(l),
            None => Spoken::Nothing,
        },
        Value::Amount(n) => Spoken::Number(n, field.wording),
        Value::Number(Some(n)) => Spoken::Number(n, field.wording),
        Value::Pair(a, b) => Spoken::Pair(a, b, field.wording),
        Value::Address(a) => Spoken::Address(a),
        Value::Words(t) if !field.secret => Spoken::Words(t),
        _ => Spoken::Nothing,
    }
}

/// The name of an option.
fn option_name(field: &Field, id: OptionId) -> Option<Label> {
    match &field.control {
        super::field::Control::Pick { options, .. } => name_in(options, id),
        _ => None,
    }
}

/// The name of an option in a list.
fn name_in(options: &[super::field::Choice], id: OptionId) -> Option<Label> {
    let mut i = 0;
    while i < options.len() {
        if let Some(o) = options.get(i) {
            if o.id == id {
                return Some(o.name);
            }
        }
        i = i.saturating_add(1);
    }
    None
}
