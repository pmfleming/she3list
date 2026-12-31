import UndoSample.Model
import UndoSample.Definitions.m_specs_undo_lean
open Aeneas Aeneas.Std Result

/-! Proof of the contract in `undo-sample`. It rests on the hand-written model of
`Vec::pop`, which the model of the crate calls. -/

namespace undo_sample

theorem contract_undo_newest_first :
    ∀ (stack : alloc.vec.Vec Std.U32) (current : Std.U32),
      ∃ rest, step_back stack current = .ok (newest_or stack current, rest) ∧
        rest.val = without_newest stack := by
  intro stack current
  unfold step_back alloc.vec.Vec.pop hand_model.alloc.vec.Vec.pop newest_or without_newest
  cases h : stack.val.getLast? <;> simp

end undo_sample
