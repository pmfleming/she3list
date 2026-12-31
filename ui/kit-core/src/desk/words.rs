//! Facts into English, word for word as the design says them.

use crate::core::field::{Mark, Wording};
use crate::core::ids::Label;
use crate::core::say::{EnterDoes, Hint, Offer, Say, Spoken};
use crate::core::text::{Letter, Text};
use crate::core::view::Chord;

/// A string as the engine keeps it.
pub fn letters(s: &str) -> Text {
    s.chars().map(Letter::from).collect()
}

/// A text of the engine as a string. A number that is no character becomes
/// the sign for an unknown one.
pub fn string(text: &[Letter]) -> String {
    text.iter().map(|c| shown(*c)).collect()
}

/// One character of the engine.
fn shown(c: Letter) -> char {
    char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// Where the panel's own texts come from.
pub trait Texts {
    /// The text behind a label.
    fn text(&self, label: Label) -> String;

    /// The panel's own way of writing a number, by [`Wording::format`].
    /// `None` for the plain way.
    fn number(&self, format: u32, value: i64) -> Option<String> {
        let _ = (format, value);
        None
    }

    /// What the panel is called in "The log opens, showing …".
    fn title(&self) -> String;
}

/// A number with its unit.
fn number<T: Texts>(texts: &T, value: i64, wording: Wording) -> String {
    if let Some(own) = texts.number(wording.format, value) {
        return own;
    }
    match wording.zero {
        Some(zero) if value == 0 => texts.text(zero),
        _ => format!("{value}{}", texts.text(wording.unit)),
    }
}

/// The value of a field.
pub fn value<T: Texts>(texts: &T, spoken: &Spoken) -> String {
    match spoken {
        Spoken::Nothing => String::new(),
        Spoken::Switch(true) => "on".into(),
        Spoken::Switch(false) => "off".into(),
        Spoken::Named(name) => texts.text(*name),
        Spoken::Number(n, wording) => number(texts, *n, *wording),
        Spoken::Pair(a, b, wording) => {
            format!(
                "{} to {}",
                number(texts, *a, *wording),
                number(texts, *b, *wording)
            )
        }
        Spoken::Address(parts) => {
            let mut out = String::new();
            for (i, part) in parts.iter().enumerate() {
                out.push_str(match i {
                    0 => "",
                    4 => "/",
                    _ => ".",
                });
                if let Some(n) = part {
                    out.push_str(&n.to_string());
                }
            }
            out
        }
        Spoken::Words(text) => string(text),
    }
}

/// The name of a key: "Alt X", "Ctrl S", "F5".
pub fn key(chord: Chord) -> String {
    match chord {
        Chord::Alt(c) => format!("Alt {}", shown(c).to_uppercase()),
        Chord::Ctrl(c) => format!("Ctrl {}", shown(c).to_uppercase()),
        Chord::F(n) => format!("F{n}"),
        Chord::Del => "Del".into(),
        Chord::Enter => "Enter".into(),
        Chord::Esc => "Esc".into(),
        Chord::AltEnter => "Alt Enter".into(),
        Chord::None => String::new(),
    }
}

/// One sentence of the status bar.
pub fn sentence<T: Texts>(texts: &T, say: &Say) -> String {
    let name = |label: &Label| texts.text(*label);
    let after = |left: &Option<Label>| match left {
        Some(l) => format!("{} unchanged. ", texts.text(*l)),
        None => String::new(),
    };
    match say {
        Say::Own(l) => name(l),
        Say::Unchanged(l) => format!("{} unchanged", name(l)),
        Say::NotValid(l) => format!("{} is not valid", name(l)),
        Say::NotSaved(l) => format!("{} not saved", name(l)),
        Say::NotAvailable(l) => format!("{} is not available", name(l)),
        Say::Saving(l) => format!("Saving {}", name(l)),
        Say::Saved {
            after: left,
            name: l,
        } => format!("{}{} saved", after(left), name(l)),
        Say::Became {
            after: left,
            name: l,
            value: v,
        } => {
            let said = format!("{} {}", name(l), value(texts, v));
            format!("{}{}", after(left), said.trim())
        }
        Say::Choosing { name: l, value: v } => format!("{}: {}", name(l), value(texts, v)),
        Say::Flips { name: l, value: v } => {
            format!("{} {}. Space flips it", name(l), value(texts, v))
        }
        Say::HeldMark {
            mark,
            value,
            wording,
        } => {
            let which = match mark {
                Mark::Lower => "Lower",
                Mark::Upper => "Upper",
            };
            let v = number(texts, *value, *wording);
            format!("{which} mark {v}. ↑ ↓ takes the other")
        }
        Say::CommandKey { name: l, key: k } => format!("{}: {}", name(l), key(*k)),
        Say::OpenThePage => "Open the page first: →".into(),
        Say::NothingToChange => "Nothing to change here".into(),
        Say::Copied => "Copied".into(),
        Say::UpToDate => "Up to date".into(),
        Say::LookedAgain => "Looked again, nothing changed".into(),
        Say::StillLooking => "Still looking".into(),
        Say::TheirsKept => "Theirs kept".into(),
        Say::LogOpens => format!("The log opens, showing {}", texts.title()),
    }
}

/// A key at the right end of the bar, and what it does.
pub fn hint<T: Texts>(texts: &T, hint: Hint) -> (&'static str, String) {
    match hint {
        Hint::UpDown => ("↑ ↓", String::new()),
        Hint::LeftRight => ("← →", String::new()),
        Hint::Enter(EnterDoes::Edits) => ("Enter", "edit".into()),
        Hint::Enter(EnterDoes::Flips) => ("Enter", "flip".into()),
        Hint::Enter(EnterDoes::Saves) => ("Enter", "save".into()),
        Hint::Enter(EnterDoes::Own(l)) => ("Enter", texts.text(l)),
        Hint::SpaceFlips => ("Space", "flip".into()),
        Hint::EscDrops => ("Esc", "drop".into()),
        Hint::TabNext => ("Tab", "next".into()),
    }
}

/// The two ways out of a failed save: the panel's own letter, then Alt Z.
pub fn offer(offer: Offer) -> (&'static str, &'static str) {
    match offer {
        Offer::RetryOrDrop => ("retry", "drop"),
        Offer::YoursOrTheirs => ("yours", "theirs"),
    }
}
