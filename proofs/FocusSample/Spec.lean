-- Generated from the contracts in the Rust source. Do not edit.
-- Every `sorry` stands for a proof that Proof.lean must supply.
import FocusSample.Model
open Aeneas Aeneas.Std Result ControlFlow Error
namespace focus_sample

/-- focus.clamp.repairs: A selection that still exists is kept; one past the end moves to the last item; an empty list, or no selection, gives no selection. -/
theorem contract_focus_clamp_repairs :
    ∀ (sel : Option Std.Usize) (len : Std.Usize),
          ∃ r, clamp_selection sel len = .ok r ∧
            (r = none ↔ sel = none ∨ len.val = 0) ∧
            ∀ i j, sel = some i → r = some j → j.val = min i.val (len.val - 1) :=
  sorry

/-- focus.next.forward: From a valid position, focus lands on the following item, or on the first item after the last one, and always inside the list. -/
theorem contract_focus_next_forward :
    ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ r, focus_next cur len = .ok r ∧ r.val < len.val ∧
            r.val = (cur.val + 1) % len.val :=
  sorry

/-- focus.next.total: It never panics, whatever it is given, and never points outside a non-empty list, even when `cur` is stale. -/
theorem contract_focus_next_total :
    ∀ (cur len : Std.Usize),
          ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) :=
  sorry

/-- focus.prev.backward: From a valid position, focus lands on the preceding item, or on the last item before the first one, and always inside the list. -/
theorem contract_focus_prev_backward :
    ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ r, focus_prev cur len = .ok r ∧ r.val < len.val ∧
            r.val = (cur.val + len.val - 1) % len.val :=
  sorry

/-- focus.prev.undoes_next: Moving forward and then backward returns to the starting item. -/
theorem contract_focus_prev_undoes_next :
    ∀ (cur len : Std.Usize), cur.val < len.val →
          ∃ n, focus_next cur len = .ok n ∧ focus_prev n len = .ok cur :=
  sorry

end focus_sample
