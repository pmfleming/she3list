-- Generated from the contracts in the Rust source. Do not edit.
-- Every `sorry` stands for a proof that Proof.lean must supply.
import FocusSample.Model
open Aeneas
namespace focus_sample

/-- FOCUS-NEXT-1: from a valid position, focus lands on the following item, or on the first item after the last one, and always inside the list. -/
theorem focus_next_moves_forward (cur len : Std.Usize) (h : cur.val < len.val) :
    ∃ r, focus_next cur len = .ok r ∧ r.val < len.val ∧
      r.val = (cur.val + 1) % len.val :=
  sorry

/-- FOCUS-NEXT-2: it never panics, whatever it is given, and never points outside a non-empty list, even when `cur` is stale. -/
theorem focus_next_total (cur len : Std.Usize) :
    ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) :=
  sorry

/-- FOCUS-PREV-1: from a valid position, focus lands on the preceding item, or on the last item before the first one, and always inside the list. -/
theorem focus_prev_moves_backward (cur len : Std.Usize) (h : cur.val < len.val) :
    ∃ r, focus_prev cur len = .ok r ∧ r.val < len.val ∧
      r.val = (cur.val + len.val - 1) % len.val :=
  sorry

/-- FOCUS-PREV-2: moving forward and then backward returns to the starting item. -/
theorem focus_prev_undoes_next (cur len : Std.Usize) (h : cur.val < len.val) :
    ∃ n, focus_next cur len = .ok n ∧ focus_prev n len = .ok cur :=
  sorry

/-- FOCUS-CLAMP-1: a selection that still exists is kept; one past the end moves to the last item; an empty list, or no selection, gives no selection. -/
theorem clamp_selection_repairs (sel : Option Std.Usize) (len : Std.Usize) :
    ∃ r, clamp_selection sel len = .ok r ∧
      (r = none ↔ sel = none ∨ len.val = 0) ∧
      ∀ i j, sel = some i → r = some j → j.val = min i.val (len.val - 1) :=
  sorry

end focus_sample
