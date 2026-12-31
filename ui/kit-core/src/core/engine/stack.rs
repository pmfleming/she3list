//! What is left to do, as a stack: the last entry comes first.
//!
//! It is a list with a count of its own, so that taking the last entry never
//! shortens the list. Lean has no model for `Vec::pop`.

use super::Then;

/// The stack. Entries from `count` on are empty.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub(super) struct Todo {
    slots: Vec<Then>,
    count: usize,
}

impl Todo {
    /// Nothing to do.
    pub(super) fn new() -> Todo {
        Todo {
            slots: Vec::new(),
            count: 0,
        }
    }

    /// Is there nothing to do?
    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// This is done before the rest.
    pub(super) fn push(&mut self, then: Then) {
        let at = self.count;
        if at < self.slots.len() {
            if let Some(slot) = self.slots.get_mut(at) {
                *slot = then;
            }
        } else {
            self.slots.push(then);
        }
        self.count = at.saturating_add(1);
    }

    /// What comes next.
    pub(super) fn next(&self) -> Option<&Then> {
        if self.count == 0 {
            None
        } else {
            self.slots.get(self.count.saturating_sub(1))
        }
    }

    /// Takes what comes next.
    pub(super) fn pop(&mut self) -> Option<Then> {
        if self.count == 0 {
            return None;
        }
        self.count = self.count.saturating_sub(1);
        match self.slots.get_mut(self.count) {
            Some(slot) => Some(core::mem::replace(slot, Then::Nothing)),
            None => None,
        }
    }
}
