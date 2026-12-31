//! What the next key is meant for.
//!
//! Whoever types looks at one thing: the field, the question or the row with the marker.
//! When something else than the owner takes that away, the engine puts the marker
//! elsewhere, and a key that was on its way already would do something else than it was
//! meant to. An Enter for a number would then press the large button of a row. A panel in
//! which that matters is asked first, see [`Looks::lost`](crate::Looks::lost).

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::ids::{FieldId, RowId, StateId};
use kit_core::core::input::{Act, Input, Key, Press};

/// So long after it is gone, or after the last such key, keys that move or type are still
/// meant for it. In milliseconds.
const STILL_MS: u64 = 2_000;

/// What has the marker.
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
}

impl Meant {
    /// As it is now.
    pub fn of(engine: &Engine) -> Self {
        if engine.view().question.is_some() {
            return Self::Question(engine.state());
        }
        if engine.focus() == Focus::Field {
            return engine.field_id().map_or(Self::Nothing, Self::Field);
        }
        engine.selected().map_or(Self::Nothing, Self::Row)
    }

    /// Would a key go to something else now? Where a row was and none is, no key does
    /// anything to one.
    fn is_gone(self, now: Self) -> bool {
        self != now
            && self != Self::Nothing
            && !(matches!(self, Self::Row(_)) && now == Self::Nothing)
    }
}

/// What the owner saw last, and since when it is gone.
#[derive(Default)]
pub(crate) struct Aim {
    meant: Meant,
    gone: Option<u64>,
}

/// What becomes of a key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Late {
    /// It is meant for what there is.
    No,
    /// It was meant for this. More of them may follow.
    More(Meant),
    /// The same, and it is the last one: whoever pressed it reads the line now.
    Last(Meant),
}

impl Aim {
    /// Something came in. What the owner does is done with the panel in view.
    pub fn after(&mut self, by: By, now: u64, engine: &Engine) {
        if by == By::Opening {
            *self = Self::default();
            return;
        }
        let is = Meant::of(engine);
        if by == By::Owner || self.meant == Meant::Nothing {
            self.meant = is;
        }
        self.gone = match self.gone {
            _ if !self.meant.is_gone(is) => None,
            None => Some(now),
            since => since,
        };
    }

    /// Was this key meant for something that is gone?
    pub fn is_late(&self, now: u64, press: Press, focus: Focus) -> Late {
        let Some(gone) = self.gone else {
            return Late::No;
        };
        if press.alt || press.ctrl || press.meta {
            // These say themselves what they do, wherever the marker is.
            return Late::No;
        }
        let row = matches!(self.meant, Meant::Row(_));
        let ends = match press.key {
            Key::Enter => true,
            // In the search it is a letter.
            Key::Char(letter) if letter == u32::from(' ') => !row || focus != Focus::Search,
            Key::Escape => !row,
            _ => false,
        };
        if ends {
            return Late::Last(self.meant);
        }
        let goes_on = matches!(
            press.key,
            Key::Char(_)
                | Key::Backspace
                | Key::Delete
                | Key::Up
                | Key::Down
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
        );
        if goes_on && !row && now < gone.saturating_add(STILL_MS) {
            return Late::More(self.meant);
        }
        Late::No
    }

    /// Such a key was kept.
    pub fn kept(&mut self, late: Late, now: u64, engine: &Engine) {
        match late {
            Late::No => {}
            Late::More(_) => self.gone = Some(now),
            Late::Last(_) => self.after(By::Owner, now, engine),
        }
    }
}

/// Where something comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    /// The panel is opened. What there was the last time is not meant any more.
    Opening,
    /// The owner. A pointer that only passes over things does not count, nor does Alt by
    /// itself.
    Owner,
    /// The panel, or time.
    Others,
}

impl By {
    /// Who sends this?
    pub fn of(input: &Input) -> Self {
        match input {
            Input::Act(Act::Reset) => Self::Opening,
            Input::Key(_)
            | Input::Press(_)
            | Input::Search { .. }
            | Input::Typed { .. }
            | Input::IntoSearch
            | Input::DragStart(..)
            | Input::DragMove(_)
            | Input::DragEnd => Self::Owner,
            _ => Self::Others,
        }
    }
}
