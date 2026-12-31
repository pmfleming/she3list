import FocusSample.Model
open Aeneas Aeneas.Std Result

/-! Proofs of the contracts in `focus-sample`. The statements are copied from
`Spec.lean`; the checker rejects this file if any of them differs. -/

namespace focus_sample

/-- Aeneas's tactics prove statements of the form `f x ⦃ r => P r ⦄`: `f x`
succeeds with a result satisfying `P`. This is what that means, spelled out. -/
theorem ok_of_spec {α : Type} {m : Result α} {P : α → Prop} (h : WP.spec m P) :
    ∃ r, m = .ok r ∧ P r := by
  cases m <;> simp_all

theorem contract_focus_next_forward : ∀ (cur len : Std.Usize), cur.val < len.val →
    ∃ r, focus_next cur len = .ok r ∧ r.val < len.val ∧
      r.val = (cur.val + 1) % len.val := by
  intro cur len h
  apply ok_of_spec
  unfold focus_next
  step*
  · rw [Nat.mod_eq_of_lt (by scalar_tac)]; scalar_tac
  · have : cur.val + 1 = len.val := by scalar_tac
    simp [this]; scalar_tac

theorem contract_focus_next_total : ∀ (cur len : Std.Usize),
    ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) := by
  intro cur len
  apply ok_of_spec
  unfold focus_next
  step*

theorem contract_focus_prev_backward : ∀ (cur len : Std.Usize), cur.val < len.val →
    ∃ r, focus_prev cur len = .ok r ∧ r.val < len.val ∧
      r.val = (cur.val + len.val - 1) % len.val := by
  intro cur len h
  apply ok_of_spec
  unfold focus_prev
  step*
  · have : cur.val = 0 := by scalar_tac
    rw [Nat.mod_eq_of_lt (by scalar_tac)]; scalar_tac
  · have : cur.val + len.val - 1 = (cur.val - 1) + len.val := by scalar_tac
    rw [this, Nat.add_mod_right, Nat.mod_eq_of_lt (by scalar_tac)]; scalar_tac

theorem contract_focus_prev_undoes_next : ∀ (cur len : Std.Usize), cur.val < len.val →
    ∃ n, focus_next cur len = .ok n ∧ focus_prev n len = .ok cur := by
  intro cur len h
  obtain ⟨n, hn, hlt, hval⟩ := contract_focus_next_forward cur len h
  obtain ⟨p, hp, -, hpval⟩ := contract_focus_prev_backward n len hlt
  refine ⟨n, hn, ?_⟩
  have : p = cur := by
    apply UScalar.eq_of_val_eq
    rw [hpval, hval]
    by_cases hlast : cur.val + 1 = len.val
    · rw [hlast, Nat.mod_self, Nat.mod_eq_of_lt (by scalar_tac)]; scalar_tac
    · rw [Nat.mod_eq_of_lt (a := cur.val + 1) (by scalar_tac)]
      have : cur.val + 1 + len.val - 1 = cur.val + len.val := by scalar_tac
      rw [this, Nat.add_mod_right, Nat.mod_eq_of_lt h]
  rw [hp, this]

theorem contract_focus_clamp_repairs : ∀ (sel : Option Std.Usize) (len : Std.Usize),
    ∃ r, clamp_selection sel len = .ok r ∧
      (r = none ↔ sel = none ∨ len.val = 0) ∧
      ∀ i j, sel = some i → r = some j → j.val = min i.val (len.val - 1) := by
  intro sel len
  apply ok_of_spec
  unfold clamp_selection
  step*
  all_goals
    refine ⟨by simp; scalar_tac, ?_⟩
    intro a b ha hb
    simp only [Option.some.injEq] at ha hb
    subst ha hb
    scalar_tac

end focus_sample
