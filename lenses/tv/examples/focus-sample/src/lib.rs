//! Focus arithmetic of the kind the keyboard engine needs.
//!
//! Every contract below has an identifier, a promise in plain language and a formal
//! statement. The statement is Lean, over the model that Charon and Aeneas extract
//! from this file. `tv` reads these attributes and writes the specification that
//! the proofs must meet, so this file is the only place a statement can be
//! changed. The proofs live in a separate repository.
//!
//! Reading the statements: `f x = .ok r` means "`f x` returns `r` without
//! panicking or overflowing", and `.val` is the mathematical value of a `usize`.

use tv_contract::contract;

/// Moves focus one item forward in a list of `len` items, wrapping at the end.
///
/// An empty list yields 0. A stale `cur` past the end wraps to the first item.
#[contract(
    id = "focus.next.forward",
    promise = "From a valid position, focus lands on the following item, or on the first item after the last one, and always inside the list.",
    statement = r#"
        ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ r, focus_next cur len = .ok r ∧ r.val < len.val ∧
            r.val = (cur.val + 1) % len.val
    "#,
    tier = T4,
)]
#[contract(
    id = "focus.next.total",
    promise = "It never panics, whatever it is given, and never points outside a non-empty list, even when `cur` is stale.",
    statement = r#"
        ∀ (cur len : Std.Usize),
          ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val)
    "#,
    tier = T4,
)]
pub fn focus_next(cur: usize, len: usize) -> usize {
    if cur < len && cur + 1 < len {
        cur + 1
    } else {
        0
    }
}

/// Moves focus one item backward in a list of `len` items, wrapping at the start.
///
/// An empty list yields 0. A stale `cur` past the end lands on the last item.
#[contract(
    id = "focus.prev.backward",
    promise = "From a valid position, focus lands on the preceding item, or on the last item before the first one, and always inside the list.",
    statement = r#"
        ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ r, focus_prev cur len = .ok r ∧ r.val < len.val ∧
            r.val = (cur.val + len.val - 1) % len.val
    "#,
    tier = T4,
)]
#[contract(
    id = "focus.prev.undoes_next",
    promise = "Moving forward and then backward returns to the starting item.",
    statement = r#"
        ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ n, focus_next cur len = .ok n ∧ focus_prev n len = .ok cur
    "#,
    tier = T4,
)]
pub fn focus_prev(cur: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else if cur == 0 || cur > len {
        len - 1
    } else {
        cur - 1
    }
}

/// Repairs a selection after items were removed, leaving `len` items.
#[contract(
    id = "focus.clamp.repairs",
    promise = "A selection that still exists is kept; one past the end moves to the last item; an empty list, or no selection, gives no selection.",
    statement = r#"
        ∀ (sel : Option Std.Usize) (len : Std.Usize),
          ∃ r, clamp_selection sel len = .ok r ∧
            (r = none ↔ sel = none ∨ len.val = 0) ∧
            ∀ i j, sel = some i → r = some j → j.val = min i.val (len.val - 1)
    "#,
    tier = T4,
)]
pub fn clamp_selection(sel: Option<usize>, len: usize) -> Option<usize> {
    match sel {
        Some(_) if len == 0 => None,
        Some(i) if i >= len => Some(len - 1),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples() {
        assert_eq!(focus_next(0, 3), 1);
        assert_eq!(focus_next(2, 3), 0);
        assert_eq!(focus_next(9, 3), 0);
        assert_eq!(focus_next(usize::MAX, usize::MAX), 0);
        assert_eq!(focus_prev(0, 3), 2);
        assert_eq!(focus_prev(2, 3), 1);
        assert_eq!(focus_prev(5, 0), 0);
        assert_eq!(clamp_selection(Some(4), 3), Some(2));
        assert_eq!(clamp_selection(Some(1), 3), Some(1));
        assert_eq!(clamp_selection(Some(1), 0), None);
        assert_eq!(clamp_selection(None, 3), None);
    }
}
