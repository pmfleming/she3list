-- Generated from the contracts in the Rust source. Do not edit.
-- Every `sorry` stands for a proof that Proof.lean must supply.
import UndoSample.Model
import UndoSample.Definitions.m_specs_undo_lean
open Aeneas Aeneas.Std Result ControlFlow Error
namespace undo_sample

/-- undo.newest_first: Undo returns the newest revision and removes only that one. -/
theorem contract_undo_newest_first :
    ∀ (stack : alloc.vec.Vec Std.U32) (current : Std.U32),
          ∃ rest, step_back stack current = .ok (newest_or stack current, rest) ∧
            rest.val = without_newest stack :=
  sorry

end undo_sample
