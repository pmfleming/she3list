//! What is left to do, as a stack: the last entry comes first.
//!
//! It is a list with a count of its own, so that taking the last entry never
//! shortens the list. Lean has no model for `Vec::pop`.

use super::Then;
use tv_contract::contract;

/// The stack. Entries from `count` on are empty.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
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
    #[contract(
        id = "kit.stack.lifo",
        promise = "The list of things to do is a stack: what was put on it last comes off first, and nothing else changes.",
        statement = r#"
            (∃ t, core.engine.stack.Todo.new = ok t ∧ t.count.val ≤ t.slots.val.length ∧
                t.slots.val.take t.count.val = []) ∧
              ∀ t : core.engine.stack.Todo, t.count.val ≤ t.slots.val.length →
                (∀ x t', core.engine.stack.Todo.push t x = ok t' →
                  t'.count.val ≤ t'.slots.val.length ∧
                  t'.slots.val.take t'.count.val = t.slots.val.take t.count.val ++ [x]) ∧
                (∃ r t', core.engine.stack.Todo.pop t = ok (r, t') ∧
                  t'.count.val ≤ t'.slots.val.length ∧
                  r = (t.slots.val.take t.count.val).getLast? ∧
                  t'.slots.val.take t'.count.val = (t.slots.val.take t.count.val).dropLast) ∧
                core.engine.stack.Todo.next t = ok (t.slots.val.take t.count.val).getLast?
        "#,
        tier = T4,
    )]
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
