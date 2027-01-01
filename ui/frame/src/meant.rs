//! What the next key is meant for.
//!
//! Whoever types looks at one thing: the field, the question or the row with the marker.
//! When something else than the owner takes that away, the engine puts the marker
//! elsewhere, and a key that was on its way already would do something else than it was
//! meant to. An Enter for a number would then press the large button of a row. The same holds
//! for a question that is rewritten and for a switch that turns: they are still there, but the
//! key would ask for something else, see [`Looks::asks`](crate::Looks::asks).
//!
//! So a guard holds from then on. While it does, no key leads to anything, whatever key it
//! is, but one that names its own target: an F key, and a letter with Alt or Ctrl. A panel in
//! which that matters says why, see [`Looks::lost`](crate::Looks::lost).
//!
//! The guard ends
//!
//! * when what was gone is there again, before anybody can have looked at the other thing;
//! * when the hand presses or pulls something, or a key that names its target puts the
//!   marker elsewhere, or the panel is opened;
//! * [`STILL_MS`] after the last key that was kept, if that or one before it was Enter,
//!   Space or Escape: whoever pressed it has read the line by then;
//! * before any of these was pressed, with a key that moves the marker, but not within
//!   [`STILL_MS`] of the loss or of the last key that was kept.
//!
//! A key that was kept does not end it, and neither does one that has moved nothing.

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::ids::{CommandId, FieldId, RowId, StateId};
use kit_core::core::input::{Act, Input, Key, Press};

/// So long after it is gone, or after the last such key, every key is still meant for it. And
/// so long somebody has to have had something in view to mean it. In milliseconds.
pub(crate) const STILL_MS: u64 = 2_000;

/// What has the marker, or is under the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Meant {
    /// Nothing.
    #[default]
    Nothing,
    /// The chosen row, also while a word is looked for.
    Row(RowId),
    /// A field, open or not.
    Field(FieldId),
    /// The question of this state.
    Question(StateId),
    /// The button of this command, which is pressed. It never has the marker.
    Button(CommandId),
}

impl Meant {
    /// What has the marker now.
    pub fn of(engine: &Engine) -> Self {
        if engine.view().question.is_some() {
            return Self::Question(engine.state());
        }
        if engine.focus() == Focus::Field {
            return engine.field_id().map_or(Self::Nothing, Self::Field);
        }
        engine.selected().map_or(Self::Nothing, Self::Row)
    }
}

/// What has the marker, and what acting on it would ask for, as
/// [`Looks::asks`](crate::Looks::asks) says it. If news changes the latter, the former is as
/// good as gone: a key would do something else than it was meant to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Marked {
    pub meant: Meant,
    pub asks: String,
}

impl Marked {
    /// Would a key go to something else now, or do something else? Where a row was and none
    /// is, no key does anything to one.
    fn is_gone(&self, now: &Self) -> bool {
        let row = matches!(self.meant, Meant::Row(_) | Meant::Nothing);
        self != now && !(row && now.meant == Meant::Nothing)
    }
}

/// What the owner saw last, and since when it is gone.
#[derive(Default)]
pub(crate) struct Aim {
    /// What the next key is meant for. Nothing is known before there was anything.
    meant: Option<Marked>,
    /// What has the marker, and since when.
    last: Marked,
    since: u64,
    /// Something else has the marker than what is meant, since then.
    lost: Option<u64>,
    /// A key was kept then.
    kept: Option<u64>,
    /// What was gone when the guard began to hold.
    gone: Meant,
}

/// What becomes of a key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Late {
    /// It is meant for what there is.
    No,
    /// It was meant for this, and more of them may follow.
    More(Meant),
    /// The same, and whoever pressed it reads the line now.
    Last(Meant),
}

impl Aim {
    /// Something came in, and this is there now.
    pub fn after(&mut self, by: By, now: u64, is: Marked) {
        let moved = is != self.last;
        match by {
            By::Opening => {
                *self = Self {
                    since: now,
                    ..Self::default()
                };
                return;
            }
            By::Hand => self.sees(&is),
            By::Name | By::Key if !self.holds(now) => self.sees(&is),
            // The owner has put the marker there. A command that only changes what a key
            // would ask for does not.
            By::Name if is.meant != self.last.meant => self.sees(&is),
            By::Key if moved && !self.is_soon(now) => self.sees(&is),
            By::Name | By::Key => {
                if self.lost.is_none() {
                    self.meant = Some(is.clone());
                }
            }
            By::Others => self.compares(moved, now, &is),
        }
        if moved {
            (self.last, self.since) = (is, now);
        }
    }

    /// The owner knows what is there. Nothing else is meant any more.
    fn sees(&mut self, is: &Marked) {
        self.meant = Some(is.clone());
        (self.lost, self.kept) = (None, None);
    }

    /// Something else than the owner may have changed it.
    fn compares(&mut self, moved: bool, now: u64, is: &Marked) {
        let read = now >= self.since.saturating_add(STILL_MS);
        if moved && read {
            // What was there for so long has been seen.
            self.meant = Some(self.last.clone());
        }
        let Some(meant) = &self.meant else {
            self.meant = Some(is.clone()).filter(|it| it.meant != Meant::Nothing);
            return;
        };
        if meant == is {
            self.lost = None;
        } else if !meant.is_gone(is) {
            // Nothing is there by now. If something was lost before that, it still is.
        } else if moved || self.lost.is_none() {
            self.lost = Some(now);
            self.gone = meant.meant;
        }
    }

    /// Is a key still meant for what is gone, whatever it does?
    fn is_soon(&self, now: u64) -> bool {
        let last = self.lost.max(self.kept);
        last.is_some_and(|last| now < last.saturating_add(STILL_MS))
    }

    /// Does the guard hold?
    fn holds(&self, now: u64) -> bool {
        self.lost.is_some() || self.is_soon(now)
    }

    /// Was this key meant for something that is gone?
    pub fn is_late(&self, now: u64, press: Press, engine: &Engine) -> Late {
        if !self.holds(now) || names(press) || matches!(press.key, Key::PageUp | Key::PageDown) {
            return Late::No;
        }
        let (there, search) = (Meant::of(engine), engine.focus() == Focus::Search);
        let row = matches!(self.gone, Meant::Row(_) | Meant::Nothing);
        let same = self.gone == there;
        let space = press.key == Key::Char(u32::from(' '));
        let ends = match press.key {
            Key::Enter => true,
            // It leaves what is still there, and closes the panel from any row.
            Key::Escape if same || row => return Late::No,
            Key::Escape => true,
            // In the search it is a letter.
            _ => space && !(row && search),
        };
        if ends {
            return Late::Last(self.gone);
        }
        let types = matches!(press.key, Key::Char(_) | Key::Backspace | Key::Delete);
        let moves = matches!(
            press.key,
            Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End
        );
        // A search asks for nothing, and neither does what an open field takes.
        let is_open = same && engine.edit().is_some();
        if !self.is_soon(now) || row && types || is_open && (types || moves) {
            return Late::No;
        }
        Late::More(self.gone)
    }

    /// Such a key was kept.
    pub fn kept(&mut self, late: Late, now: u64) {
        if late == Late::No {
            return;
        }
        self.kept = Some(now);
        if matches!(late, Late::Last(_)) {
            self.lost = None;
            self.meant = Some(self.last.clone());
        }
    }
}

/// Does this key say itself what it does, wherever the marker is? An F key does, and
/// whatever is pressed with Alt, and a letter with Ctrl. Ctrl+Enter does not: it answers a
/// question, and saves a field.
fn names(press: Press) -> bool {
    match press.key {
        Key::F(_) => true,
        Key::Char(_) if press.ctrl => true,
        _ => press.alt && !press.ctrl,
    }
}

/// Where something comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    /// The panel is opened. What there was the last time is not meant any more.
    Opening,
    /// The owner's hand. A pointer that only passes over things does not count, nor does Alt
    /// by itself.
    Hand,
    /// A key that says itself what it is for.
    Name,
    /// Any other key, and a letter that it has typed.
    Key,
    /// The panel, or time.
    Others,
}

impl By {
    /// Who sends this?
    pub fn of(input: &Input) -> Self {
        match input {
            Input::Act(Act::Reset) => Self::Opening,
            Input::Key(press) if names(*press) => Self::Name,
            Input::Key(_) | Input::Search { .. } | Input::Typed { .. } => Self::Key,
            Input::Press(_)
            | Input::IntoSearch
            | Input::DragStart(..)
            | Input::DragMove(_)
            | Input::DragEnd => Self::Hand,
            _ => Self::Others,
        }
    }
}
