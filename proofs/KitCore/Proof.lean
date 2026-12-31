import KitCore.Model
import KitCore.Definitions.m_specs_engine_lean

/-!
# Proofs of kit-core's contracts

The parts follow each other as they need each other: results and lists first,
then the small modules, then the engine. `contract_…` is a contract from the
Rust source; everything else is a step towards one.
-/

open Aeneas Aeneas.Std Result ControlFlow Error
set_option linter.all false
set_option maxHeartbeats 4000000

namespace kit_core

/-! ## Base -/

/-! ### Results -/

@[simp] theorem lift_eq {α : Type _} (x : α) : lift x = ok x := rfl
@[simp] theorem bind_ok' {α β : Type _} (x : α) (k : α → Result β) :
    Std.bind (ok x) k = k x := by simp

theorem ok_of_spec {α : Type _} {m : Result α} {P : α → Prop} (h : WP.spec m P) :
    ∃ r, m = ok r ∧ P r := by
  cases m <;> simp_all

theorem spec_of_ok {α : Type _} {m : Result α} {P : α → Prop} (h : ∃ r, m = ok r ∧ P r) :
    WP.spec m P := by
  obtain ⟨r, h, hp⟩ := h; simp [h, hp]

/-- A loop that ends, by a number that gets smaller. -/
theorem loop_ok {α : Type _} {β : Type _} (measure : α → Nat) (inv : α → Prop) (post : β → Prop)
    {body : α → Result (ControlFlow α β)} {x : α}
    (hBody : ∀ x, inv x → (∃ y, body x = ok (done y) ∧ post y) ∨
      (∃ x', body x = ok (cont x') ∧ inv x' ∧ measure x' < measure x))
    (hInv : inv x) : ∃ r, loop body x = ok r ∧ post r := by
  apply ok_of_spec
  apply loop.spec_decr_nat measure inv post body x _ hInv
  intro x hx
  rcases hBody x hx with ⟨y, h, hp⟩ | ⟨x', h, hp⟩ <;> simp [h, hp]

/-! ### Numbers that stop at their ends -/

theorem usat_add_val {ty : UScalarTy} (x y : UScalar ty) :
    (UScalar.saturating_add x y).val = min (UScalar.max ty) (x.val + y.val) := by
  unfold UScalar.saturating_add UScalar.val
  simp only [BitVec.toNat_ofNat]
  apply Nat.mod_eq_of_lt
  have : UScalar.max ty < 2 ^ ty.numBits := by
    unfold UScalar.max; have := Nat.two_pow_pos ty.numBits; omega
  omega

theorem usat_sub_val {ty : UScalarTy} (x y : UScalar ty) :
    (UScalar.saturating_sub x y).val = x.val - y.val := by
  unfold UScalar.saturating_sub UScalar.val
  simp only [BitVec.toNat_ofNat]
  have h := x.bv.isLt
  rw [Nat.mod_eq_of_lt] <;> omega

theorem isat_val {ty : IScalarTy} (n : Int) :
    (BitVec.ofInt ty.numBits (max (IScalar.min ty) (min (IScalar.max ty) n))).toInt
      = max (IScalar.min ty) (min (IScalar.max ty) n) := by
  have hp : 0 < ty.numBits := by cases ty <;> simp [IScalarTy.numBits]
  rw [BitVec.toInt_ofInt]
  have h2 : (2 : Int) ^ ty.numBits = 2 * 2 ^ (ty.numBits - 1) := by
    conv => lhs; rw [show ty.numBits = (ty.numBits - 1) + 1 by omega, pow_succ]
    ring
  have h3 : ((2 ^ ty.numBits : Nat) : Int) = 2 * 2 ^ (ty.numBits - 1) := by push_cast; exact h2
  have hpos : (0 : Int) < 2 ^ (ty.numBits - 1) := by positivity
  have hmin : IScalar.min ty = - 2 ^ (ty.numBits - 1) := by unfold IScalar.min; rfl
  have hmax : IScalar.max ty = 2 ^ (ty.numBits - 1) - 1 := by unfold IScalar.max; rfl
  apply Int.bmod_eq_of_le_mul_two <;> omega

theorem isat_add_val {ty : IScalarTy} (x y : IScalar ty) :
    (IScalar.saturating_add x y).val
      = max (IScalar.min ty) (min (IScalar.max ty) (x.val + y.val)) := by
  unfold IScalar.saturating_add IScalar.val
  exact isat_val _

theorem isat_sub_val {ty : IScalarTy} (x y : IScalar ty) :
    (IScalar.saturating_sub x y).val
      = max (IScalar.min ty) (min (IScalar.max ty) (x.val - y.val)) := by
  unfold IScalar.saturating_sub IScalar.val
  exact isat_val _

@[simp, scalar_tac_simps] theorem usize_sadd (x y : Std.Usize) :
    (core.num.Usize.saturating_add x y).val = min Usize.max (x.val + y.val) := by
  have := usat_add_val x y; unfold core.num.Usize.saturating_add; scalar_tac
@[simp, scalar_tac_simps] theorem usize_ssub (x y : Std.Usize) :
    (core.num.Usize.saturating_sub x y).val = x.val - y.val := by
  have := usat_sub_val x y; unfold core.num.Usize.saturating_sub; scalar_tac
@[simp, scalar_tac_simps] theorem u32_sadd (x y : Std.U32) :
    (core.num.U32.saturating_add x y).val = min U32.max (x.val + y.val) := by
  have := usat_add_val x y; unfold core.num.U32.saturating_add; scalar_tac
@[simp, scalar_tac_simps] theorem u32_ssub (x y : Std.U32) :
    (core.num.U32.saturating_sub x y).val = x.val - y.val := by
  have := usat_sub_val x y; unfold core.num.U32.saturating_sub; scalar_tac
@[simp, scalar_tac_simps] theorem u64_sadd (x y : Std.U64) :
    (core.num.U64.saturating_add x y).val = min U64.max (x.val + y.val) := by
  have := usat_add_val x y; unfold core.num.U64.saturating_add; scalar_tac
@[simp, scalar_tac_simps] theorem u64_ssub (x y : Std.U64) :
    (core.num.U64.saturating_sub x y).val = x.val - y.val := by
  have := usat_sub_val x y; unfold core.num.U64.saturating_sub; scalar_tac
@[simp, scalar_tac_simps] theorem i64_sadd (x y : Std.I64) :
    (core.num.I64.saturating_add x y).val = max I64.min (min I64.max (x.val + y.val)) := by
  have := isat_add_val x y; unfold core.num.I64.saturating_add; scalar_tac
@[simp, scalar_tac_simps] theorem i64_ssub (x y : Std.I64) :
    (core.num.I64.saturating_sub x y).val = max I64.min (min I64.max (x.val - y.val)) := by
  have := isat_sub_val x y; unfold core.num.I64.saturating_sub; scalar_tac
@[simp, scalar_tac_simps] theorem i128_sadd (x y : Std.I128) :
    (core.num.I128.saturating_add x y).val = max I128.min (min I128.max (x.val + y.val)) := by
  have := isat_add_val x y; unfold core.num.I128.saturating_add; scalar_tac
@[simp, scalar_tac_simps] theorem i128_ssub (x y : Std.I128) :
    (core.num.I128.saturating_sub x y).val = max I128.min (min I128.max (x.val - y.val)) := by
  have := isat_sub_val x y; unfold core.num.I128.saturating_sub; scalar_tac

/-- One further, in a list. -/
theorem next_place {i : Std.Usize} {n : Nat} (h : i.val < n) (hn : n ≤ Usize.max) :
    (core.num.Usize.saturating_add i 1#usize).val = i.val + 1 := by
  simp; omega

/-! ### Lists -/

@[simp] theorem list_set_none {T : Type _} (l : List T) (i : Nat) : l.set_opt i none = l := by
  induction l generalizing i with
  | nil => simp
  | cons a l ih => cases i <;> simp [ih]
@[simp] theorem list_set_some {T : Type _} (l : List T) (i : Nat) (x : T) :
    l.set_opt i (some x) = l.set i x := by
  induction l generalizing i with
  | nil => simp
  | cons a l ih => cases i <;> simp [ih]

@[simp] theorem slice_get {T : Type _} (s : Slice T) (i : Std.Usize) :
    core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice T) s i = ok (s.val[i.val]?) := rfl
@[simp] theorem slice_get_mut {T : Type _} (s : Slice T) (i : Std.Usize) :
    core.slice.Slice.get_mut (core.slice.index.SliceIndexUsizeSlice T) s i
      = ok (s.val[i.val]?, s.set_opt i) := rfl
@[simp] theorem vec_deref {T : Type _} (v : alloc.vec.Vec T) :
    alloc.vec.Vec.deref v = v.slice := by
  apply Slice.ext; simp [alloc.vec.Vec.deref, alloc.vec.Vec.val]
@[simp] theorem vec_deref_mut {T : Type _} (v : alloc.vec.Vec T) :
    alloc.vec.Vec.deref_mut v = (v.slice, fun s => ⟨s⟩) := rfl
@[simp] theorem vec_slice_val {T : Type _} (v : alloc.vec.Vec T) : v.slice.val = v.val := rfl
@[simp] theorem vec_mk_val {T : Type _} (s : Slice T) : (alloc.vec.Vec.mk s).val = s.val := rfl
@[simp] theorem vec_mk_slice {T : Type _} (v : alloc.vec.Vec T) : alloc.vec.Vec.mk v.slice = v := rfl
@[simp] theorem slice_set_none {T : Type _} (s : Slice T) (i : Std.Usize) :
    s.set_opt i none = s := by
  apply Slice.ext; rw [Slice.set_opt_val_eq]; simp
@[simp] theorem slice_set_some {T : Type _} (s : Slice T) (i : Std.Usize) (x : T) :
    (s.set_opt i (some x)).val = s.val.set i.val x := by
  rw [Slice.set_opt_val_eq]; simp
theorem slice_set_same {T : Type _} (s : Slice T) (i : Std.Usize) {x : T}
    (h : s.val[i.val]? = some x) : s.set_opt i (some x) = s := by
  apply Slice.ext
  rw [slice_set_some]
  apply List.ext_getElem?
  intro n
  rw [List.getElem?_set]
  split
  · subst_vars; rw [h]; simp; exact (List.getElem?_eq_some_iff.1 h).1
  · rfl
theorem slice_set_get {T : Type _} (s : Slice T) (i : Std.Usize) :
    s.set_opt i (s.val[i.val]?) = s := by
  cases h : s.val[i.val]? with
  | none => simp
  | some x => exact slice_set_same s i h

@[simp] theorem slice_len_val {T : Type _} (s : Slice T) : (Slice.len s).val = s.val.length := by simp
theorem lt_len {T : Type _} (i : Std.Usize) (s : Slice T) : i < Slice.len s ↔ i.val < s.val.length := by
  scalar_tac
theorem lt_vlen {T : Type _} (i : Std.Usize) (s : alloc.vec.Vec T) :
    i < alloc.vec.Vec.len s ↔ i.val < s.val.length := by
  scalar_tac

@[simp] theorem at_eq {T : Type _} (c : core.marker.Copy T) (l : Slice T) (p : Std.Usize) :
    core.plain.at c l p = ok (l.val[p.val]?) := by
  unfold core.plain.at
  simp only [slice_get]
  cases l.val[p.val]? <;> simp

theorem push_ok {T : Type _} (v : alloc.vec.Vec T) (x : T) (h : v.val.length < Usize.max) :
    ∃ w, alloc.vec.Vec.push v x = ok w ∧ w.val = v.val ++ [x] :=
  ok_of_spec (alloc.vec.Vec.push_spec v x h)

theorem push_cases {T : Type _} (v : alloc.vec.Vec T) (x : T) :
    alloc.vec.Vec.push v x = fail maximumSizeExceeded ∨
      ∃ w, alloc.vec.Vec.push v x = ok w ∧ w.val = v.val ++ [x] := by
  by_cases h : v.val.length < Usize.max
  · right; exact push_ok v x h
  · left
    have h1 : v.val.length = Usize.max := by have := v.property; omega
    have h2 : U32.max ≤ Usize.max := by scalar_tac
    unfold alloc.vec.Vec.push
    simp [h1]; omega

/-! ## Walk -/

/-- `m` ends well with a result in `P`. If `b` holds, it may instead stop
because a list would need more entries than there are numbers for places. -/
def T {α : Type _} (b : Prop) (m : Result α) (P : α → Prop) : Prop :=
  (∃ v, m = ok v ∧ P v) ∨ (b ∧ m = fail maximumSizeExceeded)

theorem T.ok {α : Type _} {b : Prop} {x : α} {P : α → Prop} (h : P x) : T b (ok x) P :=
  Or.inl ⟨x, rfl, h⟩
@[simp] theorem T_ok {α : Type _} {b : Prop} {x : α} {P : α → Prop} : T b (ok x) P ↔ P x := by
  constructor
  · rintro (⟨v, h1, h2⟩ | ⟨_, h⟩)
    · simp only [Result.ok.injEq] at h1; rw [h1]; exact h2
    · simp at h
  · exact T.ok
theorem T.bind {α β : Type _} {b : Prop} {m : Result α} {k : α → Result β} {Q : α → Prop}
    {P : β → Prop} (h : T b m Q) (hk : ∀ v, m = Result.ok v → Q v → T b (k v) P) :
    T b (Std.bind m k) P := by
  rcases h with ⟨v, h1, h2⟩ | ⟨hb, h1⟩
  · rw [h1, bind_ok']; exact hk v h1 h2
  · right; refine ⟨hb, ?_⟩; rw [h1]; simp
theorem T.mono {α : Type _} {b : Prop} {m : Result α} {Q P : α → Prop} (h : T b m Q)
    (hk : ∀ v, m = Result.ok v → Q v → P v) : T b m P := by
  rcases h with ⟨v, h1, h2⟩ | h
  · exact Or.inl ⟨v, h1, hk v h1 h2⟩
  · exact Or.inr h
theorem T.of {α : Type _} {b : Prop} {m : Result α} {P : α → Prop} (h : T False m P) : T b m P := by
  rcases h with h | h
  · exact Or.inl h
  · exact h.1.elim
theorem T.any {α : Type _} {b c : Prop} {m : Result α} {P : α → Prop} (h : T b m P) (hb : b → c) :
    T c m P := by
  rcases h with h | h
  · exact Or.inl h
  · exact Or.inr ⟨hb h.1, h.2⟩
theorem T.out {α : Type _} {m : Result α} {P : α → Prop} (h : T False m P) : ∃ v, m = Result.ok v ∧ P v := by
  rcases h with h | h
  · exact h
  · exact h.1.elim
theorem T.get {α : Type _} {b : Prop} {m : Result α} {P : α → Prop} (h : T b m P) {v : α}
    (hv : m = Result.ok v) : P v := by
  rcases h with ⟨w, h1, h2⟩ | h
  · rw [hv] at h1; simp only [Result.ok.injEq] at h1; subst h1; exact h2
  · rw [hv] at h; simp at h

/-- What the body of a loop must bring about. -/
def Going {α β : Type _} (inv : α → Prop) (measure : α → Nat) (post : β → Prop) (x : α) :
    ControlFlow α β → Prop
  | done y => post y
  | cont x' => inv x' ∧ measure x' < measure x
@[simp] theorem going_done {α β : Type _} (inv : α → Prop) (measure : α → Nat) (post : β → Prop)
    (x : α) (y : β) : Going inv measure post x (done y) = post y := rfl
@[simp] theorem going_cont {α β : Type _} (inv : α → Prop) (measure : α → Nat) (post : β → Prop)
    (x x' : α) : Going (β := β) inv measure post x (cont x') = (inv x' ∧ measure x' < measure x) := rfl

theorem T.loop {α β : Type _} {b : Prop} (measure : α → Nat) (inv : α → Prop) (post : β → Prop)
    {body : α → Result (ControlFlow α β)} {x : α} (hInv : inv x)
    (hBody : ∀ x, inv x → T b (body x) (Going inv measure post x)) :
    T b (Aeneas.Std.loop body x) post := by
  suffices ∀ n x, measure x = n → inv x → T b (Aeneas.Std.loop body x) post from this _ x rfl hInv
  intro n
  induction n using Nat.strong_induction_on with
  | _ n ih =>
    intro x hm hi
    unfold Aeneas.Std.loop
    refine T.bind (hBody x hi) ?_
    intro r _ hr
    cases r with
    | done y => exact T.ok hr
    | cont x' => exact ih _ (hm ▸ hr.2) x' rfl hr.1

theorem push_sp {α : Type _} (v : alloc.vec.Vec α) (x : α) :
    T True (alloc.vec.Vec.push v x) (fun w => w.val = v.val ++ [x]) := by
  rcases push_cases v x with h | h
  · exact Or.inr ⟨trivial, h⟩
  · exact Or.inl h
theorem push_room {α : Type _} (v : alloc.vec.Vec α) (x : α) (h : v.val.length < Usize.max) :
    T False (alloc.vec.Vec.push v x) (fun w => w.val = v.val ++ [x]) :=
  Or.inl (push_ok v x h)

@[simp] theorem uncurry_pair {α β γ : Type _} (f : α → β → γ) (a : α) (b : β) :
    Aeneas.Std.uncurry f (a, b) = f a b := rfl
theorem uncurry_any {α β γ : Type _} (f : α → β → γ) (p : α × β) :
    Aeneas.Std.uncurry f p = f p.1 p.2 := rfl

open Lean Elab Tactic Meta in
/-- One call in a translated function: applies the lemma `<function>.sp`. -/
elab "sp_call" : tactic => withMainContext do
  let t := (← instantiateMVars (← (← getMainGoal).getType)).consumeMData
  unless t.isAppOfArity ``T 4 do throwError "the goal is not about a result"
  let m := (t.getArg! 2).consumeMData.headBeta
  let bound := m.isAppOf ``Aeneas.Std.bind
  let call := if bound then (m.getArg! 2).consumeMData.headBeta else m
  let .const f _ := call.getAppFn | throwError "not a call: {call}"
  let lname := if f == ``alloc.vec.Vec.push then ``push_sp
    else f.replacePrefix `Aeneas.Std `kit_core ++ `sp
  unless (← getEnv).contains lname do throwError "there is no lemma {lname}"
  let lemm := mkIdent lname
  let goal ← getMainGoal
  let others := (← getGoals).tail
  -- The predicate `Q` is found by the lemma.
  let steps ← goal.apply (← mkConstWithFreshMVarLevels (if bound then ``T.bind else ``T.mono))
  let some g ← steps.findM? fun g => do
      return (← instantiateMVars (← g.getType)).consumeMData.isAppOf ``T | throwError "no goal"
  let gs : List MVarId ← (do
      let ts : List MVarId ← g.apply (← mkConstWithFreshMVarLevels ``T.of)
      let some (g' : MVarId) := ts.head? | throwError "no goal"
      g'.apply (← mkConstWithFreshMVarLevels lname)) <|>
    (do g.apply (← mkConstWithFreshMVarLevels lname))
  let open' ← (steps ++ gs).filterM fun (h : MVarId) => do return !(← h.isAssigned)
  setGoals (open' ++ others)

theorem bind_bind {α β γ : Type _} (m : Result α) (f : α → Result β) (g : β → Result γ) :
    Std.bind (Std.bind m f) g = Std.bind m (fun x => Std.bind (f x) g) := by
  cases m <;> simp

/-- Tidies the function up. -/
macro "sp_simp" : tactic => `(tactic| simp only [lift_eq, bind_ok', bind_bind, uncurry_pair, vec_deref,
  vec_deref_mut, slice_get, slice_get_mut, at_eq, vec_slice_val, core.mem.replace, core.mem.swap,
  slice_set_none])

/-- One step through a translated function. -/
macro "sp_one" : tactic => `(tactic| first
  | (refine T.ok ?_)
  | sp_simp
  | (sp_call; intro _ _ _)
  | split)

macro "sp" : tactic => `(tactic| repeat (any_goals sp_one))

/-! ### Checked numbers -/

@[simp, scalar_tac_simps] theorem i64_max_val : core.num.I64.MAX.val = I64.max := by
  first | rfl | (simp [core.num.I64.MAX]; rfl) | (simp [core.num.I64.MAX]; simp [I64.rMax, I64.rMin, I64.max, I64.min, I64.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem i64_min_val : core.num.I64.MIN.val = I64.min := by
  first | rfl | (simp [core.num.I64.MIN]; rfl) | (simp [core.num.I64.MIN]; simp [I64.rMax, I64.rMin, I64.max, I64.min, I64.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem i128_max_val : core.num.I128.MAX.val = I128.max := by
  first | rfl | (simp [core.num.I128.MAX]; rfl) | (simp [core.num.I128.MAX]; simp [I128.rMax, I128.rMin, I128.max, I128.min, I128.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem i128_min_val : core.num.I128.MIN.val = I128.min := by
  first | rfl | (simp [core.num.I128.MIN]; rfl) | (simp [core.num.I128.MIN]; simp [I128.rMax, I128.rMin, I128.max, I128.min, I128.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem u64_max_val : core.num.U64.MAX.val = U64.max := by
  first | rfl | (simp [core.num.U64.MAX]; rfl) | (simp [core.num.U64.MAX]; simp [U64.rMax, U64.max, U64.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem usize_max_val : core.num.Usize.MAX.val = Usize.max := by
  first | rfl | (simp [core.num.Usize.MAX]; rfl) | (simp [core.num.Usize.MAX]; simp [Usize.rMax, Usize.max, Usize.numBits, UScalarTy.numBits, IScalarTy.numBits])
@[simp, scalar_tac_simps] theorem u32_max_val : core.num.U32.MAX.val = U32.max := by
  first | rfl | (simp [core.num.U32.MAX]; rfl) | (simp [core.num.U32.MAX]; simp [U32.rMax, U32.max, U32.numBits, UScalarTy.numBits, IScalarTy.numBits])


theorem i64_cmul (a b : Std.I64) : (∀ z, I64.checked_mul a b = some z → z.val = a.val * b.val ∧ I64.min ≤ a.val * b.val ∧ a.val * b.val ≤ I64.max) ∧
    (I64.checked_mul a b = none → ¬(I64.min ≤ a.val * b.val ∧ a.val * b.val ≤ I64.max)) := by
  have h := I64.checked_mul_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> unfold I64.checked_mul at hz <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | (obtain ⟨_, _, _, _⟩ := h; simp_all)
theorem i128_cmul (a b : Std.I128) : (∀ z, I128.checked_mul a b = some z → z.val = a.val * b.val ∧ I128.min ≤ a.val * b.val ∧ a.val * b.val ≤ I128.max) ∧
    (I128.checked_mul a b = none → ¬(I128.min ≤ a.val * b.val ∧ a.val * b.val ≤ I128.max)) := by
  have h := I128.checked_mul_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> unfold I128.checked_mul at hz <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | (obtain ⟨_, _, _, _⟩ := h; simp_all)
theorem i64_cadd (a b : Std.I64) : (∀ z, I64.checked_add a b = some z → z.val = a.val + b.val) ∧
    (I64.checked_add a b = none → ¬(I64.min ≤ a.val + b.val ∧ a.val + b.val ≤ I64.max)) := by
  have h := I64.checked_add_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> unfold I64.checked_add at hz <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | (obtain ⟨_, _, _, _⟩ := h; simp_all)
theorem i64_cdiv (a b : Std.I64) : (∀ z, I64.checked_div a b = some z → b.val ≠ 0 ∧ z.val = a.val.tdiv b.val) ∧
    (I64.checked_div a b = none → b.val = 0 ∨ (a.val = I64.min ∧ b.val = -1)) := by
  have h := I64.checked_div_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> unfold I64.checked_div at hz <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | (obtain ⟨_, _, _, _⟩ := h; simp_all)
theorem i128_cdiv (a b : Std.I128) : (∀ z, I128.checked_div a b = some z → b.val ≠ 0 ∧ z.val = a.val.tdiv b.val) ∧
    (I128.checked_div a b = none → b.val = 0 ∨ (a.val = I128.min ∧ b.val = -1)) := by
  have h := I128.checked_div_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> unfold I128.checked_div at hz <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | (obtain ⟨_, _, _, _⟩ := h; simp_all)
theorem u64_cmul (a b : Std.U64) : (∀ z, U64.checked_mul a b = some z → z.val = a.val * b.val) ∧
    (U64.checked_mul a b = none → U64.max < a.val * b.val) := by
  have h := U64.checked_mul_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)
theorem u64_cdiv (a b : Std.U64) : (∀ z, U64.checked_div a b = some z → b.val ≠ 0 ∧ z.val = a.val / b.val) ∧
    (U64.checked_div a b = none → b.val = 0) := by
  have h := U64.checked_div_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)
theorem u32_cdiv (a b : Std.U32) : (∀ z, U32.checked_div a b = some z → b.val ≠ 0 ∧ z.val = a.val / b.val) ∧
    (U32.checked_div a b = none → b.val = 0) := by
  have h := U32.checked_div_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)
theorem usize_cadd (a b : Std.Usize) : (∀ z, Usize.checked_add a b = some z → z.val = a.val + b.val) ∧
    (Usize.checked_add a b = none → Usize.max < a.val + b.val) := by
  have h := Usize.checked_add_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)
theorem usize_csub (a b : Std.Usize) : (∀ z, Usize.checked_sub a b = some z → b.val ≤ a.val ∧ z.val = a.val - b.val) ∧
    (Usize.checked_sub a b = none → a.val < b.val) := by
  have h := Usize.checked_sub_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)
theorem u64_cadd (a b : Std.U64) : (∀ z, U64.checked_add a b = some z → z.val = a.val + b.val) ∧
    (U64.checked_add a b = none → U64.max < a.val + b.val) := by
  have h := U64.checked_add_bv_spec a b
  refine ⟨fun z hz => ?_, fun hz => ?_⟩ <;> rw [hz] at h <;>
    simp only at h <;> first | exact h | omega | (obtain ⟨_, _, _⟩ := h; simp_all) | (obtain ⟨_, _, _⟩ := h; omega)

/-! ## Lists -/

/-- A loop that counts up to `n`. -/
theorem count_ok {β : Type _} {n : Nat} (inv : Nat → Prop) (post : β → Prop)
    {body : Std.Usize → Result (ControlFlow Std.Usize β)} {x : Std.Usize}
    (hn : x.val ≤ n) (hInv : inv x.val)
    (hBody : ∀ i : Std.Usize, i.val ≤ n → inv i.val →
      (∃ y, body i = ok (done y) ∧ post y) ∨
      (i.val < n ∧ ∃ j, body i = ok (cont j) ∧ j.val = i.val + 1 ∧ inv (i.val + 1))) :
    ∃ r, loop body x = ok r ∧ post r := by
  apply loop_ok (fun i => n - i.val) (fun i => i.val ≤ n ∧ inv i.val) post
  · rintro i ⟨h1, h2⟩
    rcases hBody i h1 h2 with h | ⟨h3, j, h4, h5, h6⟩
    · exact Or.inl h
    · right; refine ⟨j, h4, ?_, ?_⟩
      · rw [h5]; exact ⟨h3, h6⟩
      · omega
  · exact ⟨hn, hInv⟩

theorem vec_len_le {T : Type _} (v : alloc.vec.Vec T) : v.val.length ≤ Usize.max := v.property
theorem slice_len_le {T : Type _} (v : Slice T) : v.val.length ≤ Usize.max := v.property

/-! ### Texts -/

theorem prefix_drop {α : Type _} (a b : List α) (n : Nat) :
    a <+: b.drop n ↔ ∀ k, k < a.length → b[n + k]? = a[k]? := by
  rw [List.prefix_iff_getElem?]
  constructor
  · intro h k hk; have := h k hk; rw [List.getElem?_drop] at this; rw [this]; simp [hk]
  · intro h k hk; rw [List.getElem?_drop, h k hk]; simp [hk]

theorem stands_at_eq (hay needle : Slice Std.U32) (p : Std.Usize) :
    core.text.stands_at hay needle p = ok (decide (needle.val <+: hay.val.drop p.val)) := by
  suffices h : ∃ r, core.text.stands_at hay needle p = ok r ∧
      (r = true ↔ needle.val <+: hay.val.drop p.val) by
    obtain ⟨r, h1, h2⟩ := h
    rw [h1]; congr 1; cases r <;> simp_all
  unfold core.text.stands_at core.text.stands_at_loop
  apply count_ok (n := needle.val.length)
    (inv := fun i => ∀ k, k < i → hay.val[p.val + k]? = needle.val[k]?) (hn := by simp)
  · simp
  · intro i h1 h2
    unfold core.text.stands_at_loop.body
    by_cases h : i.val < needle.val.length
    · rw [if_pos ((lt_len _ _).2 h)]
      simp only [lift_eq, bind_ok', slice_get]
      have hn : needle.val[i.val]? = some needle.val[i.val] := by simp [h]
      have hadd := Usize.checked_add_bv_spec p i
      cases hc : Usize.checked_add p i with
      | none =>
        rw [hc] at hadd
        left; refine ⟨false, rfl, ?_⟩
        rw [prefix_drop]
        simp only [Bool.false_eq_true, false_iff, not_forall]
        refine ⟨i.val, h, ?_⟩
        rw [hn, List.getElem?_eq_none]; simp
        have := slice_len_le hay; simp at hadd; omega
      | some q =>
        rw [hc] at hadd
        simp only at hadd
        have hq : q.val = p.val + i.val := hadd.2.1
        simp only [hn]
        rw [show hay.val[q.val]? = hay.val[p.val + i.val]? by rw [hq]]
        cases ha : hay.val[p.val + i.val]? with
        | none =>
          left; refine ⟨false, rfl, ?_⟩
          rw [prefix_drop]
          simp only [Bool.false_eq_true, false_iff, not_forall]
          exact ⟨i.val, h, by rw [hn, ha]; simp⟩
        | some a =>
          simp only
          by_cases hab : a = needle.val[i.val]
          · rw [if_pos hab]
            right; refine ⟨h, _, rfl, next_place h (slice_len_le _), ?_⟩
            intro k hk
            rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
            · exact h2 k hk
            · subst hk; rw [ha, hn, hab]
          · rw [if_neg hab]
            left; refine ⟨false, rfl, ?_⟩
            rw [prefix_drop]
            simp only [Bool.false_eq_true, false_iff, not_forall]
            exact ⟨i.val, h, by rw [hn, ha]; simpa using hab⟩
    · rw [if_neg (by rw [lt_len]; exact h)]
      left; refine ⟨true, rfl, ?_⟩
      rw [prefix_drop]
      simp only [true_iff]
      intro k hk; exact h2 k (by omega)

theorem same_eq (a b : Slice Std.U32) : core.text.same a b = ok (decide (a = b)) := by
  unfold core.text.same
  simp only [stands_at_eq]
  split
  · rename_i h
    have h : a.val.length = b.val.length := by scalar_tac
    congr 1
    rw [decide_eq_decide, Slice.eq_iff]
    rw [show (0#usize : Std.Usize).val = 0 from rfl, List.drop_zero]
    constructor
    · intro hp; exact (hp.eq_of_length h.symm).symm
    · intro he; rw [he]
  · rename_i h
    congr 1; symm; simp only [decide_eq_false_iff_not]
    rintro rfl; exact h rfl

theorem part_ok (text : Slice Std.U32) (i j : Std.Usize) :
    ∃ v, core.text.part text i j = ok v ∧ v.val = text.val.extract i.val j.val := by
  unfold core.text.part core.text.part_loop
  have := loop_ok (body := fun (x : alloc.vec.Vec Std.U32 × Std.Usize) =>
      core.text.part_loop.body text j x.1 x.2)
    (x := (alloc.vec.Vec.new Std.U32, i))
    (fun x => text.val.length - x.2.val)
    (fun x => i.val ≤ x.2.val ∧ (i.val = x.2.val ∨ x.2.val ≤ j.val ∧ x.2.val ≤ text.val.length) ∧
      x.1.val = text.val.extract i.val x.2.val)
    (fun v => v.val = text.val.extract i.val j.val) ?_ ?_
  · exact this
  · rintro ⟨out, k⟩ ⟨h1, h2, h3⟩
    simp only at h1 h2 h3 ⊢
    unfold core.text.part_loop.body
    have hl := slice_len_le text
    by_cases hj : k < j
    · have hj' : k.val < j.val := by scalar_tac
      rw [if_pos hj]
      by_cases ht : k.val < text.val.length
      · rw [if_pos ((lt_len _ _).2 ht)]
        simp only [lift_eq, bind_ok', slice_get, List.getElem?_eq_getElem ht]
        have hlen : out.val.length = k.val - i.val := by rw [h3]; simp; omega
        obtain ⟨w, hw, hw'⟩ := push_ok out (text.val[k.val]) (by omega)
        rw [hw]; simp only [bind_ok']
        right; refine ⟨_, rfl, ?_, ?_⟩
        · simp only [next_place ht hl]
          refine ⟨by omega, Or.inr ⟨by omega, by omega⟩, ?_⟩
          rw [hw', h3]
          simp only [List.extract_eq_take_drop]
          rw [show k.val + 1 - i.val = (k.val - i.val) + 1 by omega, List.take_succ]
          congr 1
          rw [List.getElem?_drop, show i.val + (k.val - i.val) = k.val by omega]
          simp [ht]
        · simp only [next_place ht hl]; omega
      · rw [if_neg (by rw [lt_len]; exact ht)]
        left; refine ⟨out, rfl, ?_⟩
        rw [h3]; simp only [List.extract_eq_take_drop]
        rw [List.take_of_length_le, List.take_of_length_le] <;> simp <;> omega
    · rw [if_neg hj]
      left; refine ⟨out, rfl, ?_⟩
      rw [h3]; simp only [List.extract_eq_take_drop]
      have hj' : j.val ≤ k.val := by scalar_tac
      rcases h2 with h2 | h2
      · rw [show k.val - i.val = 0 by omega, show j.val - i.val = 0 by omega]
      · rw [show k.val = j.val by omega]
  · simp

theorem copy_eq (a : alloc.vec.Vec Std.U32) : core.text.copy a.slice = ok a := by
  unfold core.text.copy
  obtain ⟨v, h1, h2⟩ := part_ok a.slice 0#usize (Slice.len a.slice)
  simp only
  rw [h1]; congr 1
  apply alloc.vec.Vec.ext
  rw [h2]; simp

theorem contract_kit_text_same :
    (∀ (a b : Slice Std.U32), core.text.same a b = ok (decide (a = b))) ∧
    (∀ (a : Slice Std.U32), ∃ v, core.text.copy a = ok v ∧ v.val = a.val) ∧
    (∀ (a : Slice Std.U32) (i j : Std.Usize),
      ∃ v, core.text.part a i j = ok v ∧ v.val = a.val.extract i.val j.val) := by
  refine ⟨same_eq, fun a => ⟨⟨a⟩, copy_eq ⟨a⟩, rfl⟩, part_ok⟩

theorem index_of_ok (hay needle : Slice Std.U32) :
    ∃ r, core.text.index_of hay needle = ok r ∧
      (r = none ↔ ¬ needle.val <:+: hay.val) := by
  unfold core.text.index_of core.text.index_of_loop
  apply count_ok (n := hay.val.length)
    (inv := fun i => ∀ k, k < i → ¬ needle.val <+: hay.val.drop k) (hn := by simp)
  · simp
  · intro i hi h1
    unfold core.text.index_of_loop.body
    have hl := slice_len_le hay
    simp only [stands_at_eq, bind_ok', lift_eq, decide_eq_true_eq]
    split
    · rename_i hp
      left; refine ⟨_, rfl, ?_⟩
      simp only [reduceCtorEq, false_iff, not_not]
      exact hp.isInfix.trans (List.drop_suffix _ _).isInfix
    · rename_i hp
      split
      · left; refine ⟨_, rfl, ?_⟩
        simp only [true_iff]
        rintro ⟨s, t, hst⟩
        have hlen : hay.val.length = s.length + needle.val.length + t.length := by
          rw [← hst]; simp; omega
        have hb : needle.val <+: hay.val.drop s.length := by rw [← hst]; simp
        have hi' : hay.val.length ≤ i.val := by scalar_tac
        by_cases hs : s.length < i.val
        · exact h1 _ hs hb
        · rw [show s.length = i.val by omega] at hb; exact hp hb
      · have hs : i.val < hay.val.length := by scalar_tac
        right; refine ⟨hs, _, rfl, next_place hs hl, ?_⟩
        intro k hk
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk
        · subst hk; exact hp

/-! ## Find -/

@[simp] theorem rowid_eq (a b : core.ids.RowId) :
    core.ids.RowId.Insts.CoreCmpPartialEqRowId.eq a b = ok (decide (a = b)) := rfl
@[simp] theorem kindid_eq (a b : core.ids.KindId) :
    core.ids.KindId.Insts.CoreCmpPartialEqKindId.eq a b = ok (decide (a = b)) := rfl

/-- `plain::is` and `plain::alike`, for a type whose `==` is equality. -/
theorem is_eq {T : Type _} [DecidableEq T] (e : core.cmp.PartialEq T T) (c : core.marker.Copy T)
    (he : ∀ x y, e.eq x y = ok (decide (x = y))) (a : Option T) (t : T) :
    core.plain.is e c a t = ok (decide (a = some t)) := by
  unfold core.plain.is
  cases a <;> simp [he]
theorem alike_eq {T : Type _} [DecidableEq T] (e : core.cmp.PartialEq T T) (c : core.marker.Copy T)
    (he : ∀ x y, e.eq x y = ok (decide (x = y))) (a b : Option T) :
    core.plain.alike e c a b = ok (decide (a = b)) := by
  unfold core.plain.alike
  cases a <;> cases b <;> simp [he]

/-- A loop that looks for the first entry with a property and answers yes or no. -/
theorem any_ok {T : Type _} {l : List T} (p : T → Prop) (yes : Bool)
    (hl : l.length ≤ Usize.max)
    {body : Std.Usize → Result (ControlFlow Std.Usize Bool)} {x : Std.Usize} (hx : x.val = 0)
    (hBody : ∀ i : Std.Usize,
      (∀ a, l[i.val]? = some a →
        (p a ∧ body i = ok (done yes)) ∨
        (¬ p a ∧ body i = ok (cont (core.num.Usize.saturating_add i 1#usize)))) ∧
      (l[i.val]? = none → body i = ok (done (!yes)))) :
    ∃ r, loop body x = ok r ∧ (r = yes ↔ ∃ a ∈ l, p a) := by
  apply count_ok (n := l.length) (inv := fun i => ∀ k, k < i → ∀ a, l[k]? = some a → ¬ p a)
    (hn := by omega)
  · rw [hx]; simp
  · intro i hi h1
    cases h : l[i.val]? with
    | none =>
      left; refine ⟨_, (hBody i).2 h, ?_⟩
      have : (!yes) = yes ↔ False := by cases yes <;> simp
      rw [this]
      simp only [false_iff, not_exists, not_and]
      intro a ha
      obtain ⟨k, hk, hk'⟩ := List.getElem_of_mem ha
      have := List.getElem?_eq_none_iff.1 h
      exact h1 k (by omega) a (by simp [hk, hk'])
    | some a =>
      have hlt := (List.getElem?_eq_some_iff.1 h).1
      rcases (hBody i).1 a h with ⟨hp, hb⟩ | ⟨hp, hb⟩
      · left; refine ⟨_, hb, ?_⟩
        simp only [true_iff]
        exact ⟨a, List.mem_of_getElem? h, hp⟩
      · right; refine ⟨hlt, _, hb, next_place hlt hl, ?_⟩
        intro k hk b hb
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk b hb
        · subst hk; rw [h] at hb; cases hb; exact hp

theorem word_finds_ok (row : core.find.Row) (word : Slice Std.U32) :
    ∃ b, core.find.word_finds row word = ok b ∧
      (b = true ↔ word.val <:+: row.text.val ∨ ∃ x ∈ row.words.val, word.val <+: x.val) := by
  unfold core.find.word_finds
  obtain ⟨r, h1, h2⟩ := index_of_ok row.text.slice word
  simp only [vec_deref, h1, bind_ok', lift_eq]
  cases r with
  | some k =>
    refine ⟨true, by simp, ?_⟩
    simp only [true_iff]
    left
    by_contra hc
    exact absurd (h2.2 hc) (by simp)
  | none =>
    have h3 := h2.1 rfl
    simp only [core.option.Option.is_some, Option.isSome, Bool.false_eq_true, ite_false]
    unfold core.find.word_finds_loop
    obtain ⟨b, h4, h5⟩ := any_ok (l := row.words.val) (fun x => word.val <+: x.val) true
      (vec_len_le _) (body := fun i => core.find.word_finds_loop.body row.words word i)
      (x := 0#usize) rfl (by
        intro i
        unfold core.find.word_finds_loop.body
        constructor
        · intro a ha
          have hlt := (List.getElem?_eq_some_iff.1 ha).1
          simp only [vec_deref, slice_get, vec_slice_val, ha, bind_ok', lift_eq, stands_at_eq]
          rw [ite_eq_left ((lt_vlen _ _).2 hlt)]
          by_cases hp : word.val <+: a.val
          · left; exact ⟨hp, by simp [hp]⟩
          · right; exact ⟨hp, by simp [hp]⟩
        · intro hn
          have hge := List.getElem?_eq_none_iff.1 hn
          rw [ite_eq_right (by rw [lt_vlen]; omega)]; rfl)
    refine ⟨b, h4, ?_⟩
    rw [h5]
    constructor
    · exact Or.inr
    · rintro (h | h)
      · exact absurd h h3
      · exact h

theorem all_find_ok (row : core.find.Row) (words : Slice (alloc.vec.Vec Std.U32)) :
    ∃ b, core.find.all_find row words = ok b ∧
      (b = true ↔ ∀ w ∈ words.val, w.val <:+: row.text.val ∨ ∃ x ∈ row.words.val, w.val <+: x.val) := by
  unfold core.find.all_find core.find.all_find_loop
  obtain ⟨b, h4, h5⟩ := any_ok (l := words.val)
    (fun w => ¬ (w.val <:+: row.text.val ∨ ∃ x ∈ row.words.val, w.val <+: x.val)) false
    (slice_len_le _) (body := fun i => core.find.all_find_loop.body row words i)
    (x := 0#usize) rfl (by
      intro i
      unfold core.find.all_find_loop.body
      constructor
      · intro a ha
        have hlt := (List.getElem?_eq_some_iff.1 ha).1
        simp only [vec_deref, slice_get, vec_slice_val, ha, bind_ok', lift_eq]
        rw [ite_eq_left ((lt_len _ _).2 hlt)]
        obtain ⟨b, h1, h2⟩ := word_finds_ok row a.slice
        rw [h1]; simp only [bind_ok']
        cases b
        · left; exact ⟨fun h => by simpa using h2.2 h, by simp⟩
        · right; exact ⟨fun h => h (h2.1 rfl), by simp⟩
      · intro hn
        have hge := List.getElem?_eq_none_iff.1 hn
        rw [ite_eq_right (by rw [lt_len]; omega)]; rfl)
  refine ⟨b, h4, ?_⟩
  cases b
  · obtain ⟨w, hw, hn⟩ := h5.1 rfl
    simp only [Bool.false_eq_true, false_iff]
    intro h; exact hn (h w hw)
  · simp only [true_iff]
    intro w hw
    by_contra hc
    exact absurd (h5.2 ⟨w, hw, hc⟩) (by simp)

theorem is_of_ok (row : core.find.Row) (k : core.ids.KindId) :
    ∃ b, core.find.is_of row k = ok b ∧ (b = true ↔ k ∈ row.kinds.val) := by
  unfold core.find.is_of core.find.is_of_loop
  obtain ⟨b, h4, h5⟩ := any_ok (l := row.kinds.val) (fun x => x = k) true
    (vec_len_le _) (body := fun i => core.find.is_of_loop.body row k i)
    (x := 0#usize) rfl (by
      intro i
      unfold core.find.is_of_loop.body
      constructor
      · intro a ha
        have hlt := (List.getElem?_eq_some_iff.1 ha).1
        simp only [vec_deref, slice_get, vec_slice_val, ha, bind_ok', lift_eq, kindid_eq]
        rw [ite_eq_left ((lt_vlen _ _).2 hlt)]
        by_cases hp : a = k
        · left; exact ⟨hp, by simp [hp]⟩
        · right; exact ⟨hp, by simp [hp]⟩
      · intro hn
        have hge := List.getElem?_eq_none_iff.1 hn
        rw [ite_eq_right (by rw [lt_vlen]; omega)]; rfl)
  refine ⟨b, h4, ?_⟩
  rw [h5]; simp

/-- What `find::is_shown` answers. -/
def shows (r : core.find.Row) (a : core.find.Ask) : Prop :=
  a.keep = some r.id ∨ ((∀ k, a.only = some k → k ∈ r.kinds.val) ∧ r.allowed = true ∧
    ∀ w ∈ a.words.val, w.val <:+: r.text.val ∨ ∃ x ∈ r.words.val, w.val <+: x.val)

theorem is_shown_ok (r : core.find.Row) (a : core.find.Ask) :
    ∃ b, core.find.is_shown r a = ok b ∧ (b = true ↔ shows r a) := by
  unfold core.find.is_shown shows
  have he := is_eq (T := Std.U32) core.ids.RowId.Insts.CoreCmpPartialEqRowId
    core.ids.RowId.Insts.CoreMarkerCopy (fun _ _ => rfl) a.keep r.id
  change core.plain.is core.ids.RowId.Insts.CoreCmpPartialEqRowId _ a.keep r.id = _ at he
  rw [he]; simp only [bind_ok']
  by_cases hk : a.keep = some r.id
  · refine ⟨true, by simp [hk], by simp [hk]⟩
  · have hk' : decide (a.keep = some r.id) = false := by simpa using hk
    obtain ⟨c, h3, h4⟩ := all_find_ok r a.words
    rw [h3, ite_eq_right (by simpa using hk), ← h4]
    cases ho : a.only with
    | none =>
      refine ⟨r.allowed && c, ?_, ?_⟩
      · simp only [bind_ok']; cases r.allowed <;> cases c <;> simp
      · simp [hk]
    | some k =>
      obtain ⟨b, h1, h2⟩ := is_of_ok r k
      refine ⟨b && (r.allowed && c), ?_, ?_⟩
      · simp only [h1, bind_ok']; cases b <;> cases r.allowed <;> cases c <;> simp
      · simp [hk, h2]

theorem contract_kit_find_shown : ∀ (r : core.find.Row) (a : core.find.Ask),
    ∃ b, core.find.is_shown r a = ok b ∧
      (b = true ↔ a.keep = some r.id ∨
        ((∀ k, a.only = some k → k ∈ r.kinds.val) ∧ r.allowed = true ∧
          ∀ w ∈ a.words.val, w.val <:+: r.text.val ∨ ∃ x ∈ r.words.val, w.val <+: x.val)) :=
  is_shown_ok

/-- The row after `find::sift`. -/
noncomputable def sifted (a : core.find.Ask) (r : core.find.Row) : core.find.Row :=
  { r with hidden := @decide (¬ shows r a) (Classical.propDecidable _) }

theorem sift_ok (rows : Slice core.find.Row) (a : core.find.Ask) :
    ∃ n rows', core.find.sift rows a = ok (n, rows') ∧
      rows'.val = rows.val.map (sifted a) ∧
      n.val = (rows.val.map (sifted a)).countP (fun r => !r.hidden) := by
  unfold core.find.sift core.find.sift_loop
  have hl := slice_len_le rows
  have := loop_ok (body := fun (x : Slice core.find.Row × Std.Usize × Std.Usize) =>
      core.find.sift_loop.body a.words a.only a.keep x.1 x.2.1 x.2.2)
    (x := (rows, 0#usize, 0#usize))
    (fun x => rows.val.length - x.2.2.val)
    (fun x => x.2.2.val ≤ rows.val.length ∧
      x.1.val = (rows.val.take x.2.2.val).map (sifted a) ++ rows.val.drop x.2.2.val ∧
      x.2.1.val = ((rows.val.take x.2.2.val).map (sifted a)).countP (fun r => !r.hidden))
    (fun y => y.2.val = rows.val.map (sifted a) ∧
      y.1.val = (rows.val.map (sifted a)).countP (fun r => !r.hidden)) ?_ ?_
  · obtain ⟨⟨n, rows'⟩, h1, h2, h3⟩ := this
    exact ⟨n, rows', h1, h2, h3⟩
  · rintro ⟨rs, shown, i⟩ ⟨h1, h2, h3⟩
    simp only at h1 h2 h3 ⊢
    unfold core.find.sift_loop.body
    have hlen : rs.val.length = rows.val.length := by rw [h2]; simp; omega
    by_cases h : i.val < rows.val.length
    · rw [ite_eq_left (by rw [lt_len, hlen]; exact h)]
      have hget : rs.val[i.val]? = some rows.val[i.val] := by
        rw [h2, List.getElem?_append_right (by simp)]
        simp [h, Nat.min_eq_left (le_of_lt h)]
      obtain ⟨b, h4, h5⟩ := is_shown_ok rows.val[i.val] a
      simp only [slice_get_mut, hget, lift_eq, bind_ok', uncurry_pair]
      have h4' : core.find.is_shown rows.val[i.val] { words := a.words, «only» := a.only, keep := a.keep } = ok b := h4
      rw [h4']; simp only [bind_ok', uncurry_pair]
      have hset : (rs.set_opt i (some { rows.val[i.val] with hidden := decide (¬ b = true) })).val =
          (rows.val.take (i.val + 1)).map (sifted a) ++ rows.val.drop (i.val + 1) := by
        rw [slice_set_some, h2]
        have hs : sifted a rows.val[i.val] = { rows.val[i.val] with hidden := decide (¬ b = true) } := by
          have h6 : @decide (¬ shows rows.val[i.val] a) (Classical.propDecidable _)
              = decide (¬ b = true) := by cases b <;> simp_all
          unfold sifted; rw [h6]
        rw [List.take_succ_eq_append_getElem h, List.map_append, List.drop_eq_getElem_cons h]
        rw [List.set_append_right _ _ (by simp)]
        simp only [List.length_map, List.length_take, Nat.min_eq_left (le_of_lt h), Nat.sub_self,
          List.set_cons_zero, List.map_cons, List.map_nil, hs, List.append_assoc,
          List.singleton_append]
      have hcount : ((rows.val.take (i.val + 1)).map (sifted a)).countP (fun r => !r.hidden)
          = shown.val + (if b = true then 1 else 0) := by
        rw [List.take_succ_eq_append_getElem h, List.map_append, List.countP_append, ← h3]
        simp only [List.map_cons, List.map_nil, List.countP_cons, List.countP_nil, sifted, h5]
        cases b <;> simp_all
      have hsl : shown.val ≤ i.val := by
        rw [h3]; refine le_trans List.countP_le_length ?_; simp
      cases b
      · rw [ite_eq_right (by simp)]
        simp only [bind_ok', uncurry_pair]
        right; refine ⟨_, rfl, ?_, ?_⟩
        · rw [next_place h hl]
          exact ⟨h, hset, by rw [hcount]; simp⟩
        · rw [next_place h hl]; omega
      · rw [ite_eq_left rfl]
        simp only [bind_ok', uncurry_pair]
        right; refine ⟨_, rfl, ?_, ?_⟩
        · rw [next_place h hl]
          refine ⟨h, hset, ?_⟩
          rw [hcount]; simp; omega
        · rw [next_place h hl]; omega
    · rw [ite_eq_right (by rw [lt_len, hlen]; exact h)]
      left; refine ⟨_, rfl, ?_⟩
      have hi : rows.val.length ≤ i.val := by omega
      rw [List.take_of_length_le hi] at h2 h3
      rw [List.drop_eq_nil_of_le hi, List.append_nil] at h2
      exact ⟨h2, h3⟩
  · simp

theorem contract_kit_find_sift : ∀ (rows : Slice core.find.Row) (a : core.find.Ask),
    ∃ n rows', core.find.sift rows a = ok (n, rows') ∧
      rows'.val.length = rows.val.length ∧
      (∀ (k : Nat) (r : core.find.Row), rows.val[k]? = some r → ∃ b, core.find.is_shown r a = ok b ∧
        rows'.val[k]? = some (core.find.Row.mk r.id r.«name» r.text r.words r.kinds r.quiet r.helper
          r.allowed r.leads_to r.enter r.heading r.place (!b))) ∧
      n.val = rows'.val.countP (fun r => !r.hidden) := by
  intro rows a
  obtain ⟨n, rows', h1, h2, h3⟩ := sift_ok rows a
  refine ⟨n, rows', h1, by rw [h2]; simp, ?_, by rw [h3, h2]⟩
  intro k r hr
  obtain ⟨b, h4, h5⟩ := is_shown_ok r a
  refine ⟨b, h4, ?_⟩
  rw [h2, List.getElem?_map, hr]
  simp only [Option.map_some, sifted, ← h5]
  cases b <;> simp

/-! ## Memory -/

/-! ### Equality, written by hand -/

theorem contract_kit_plain_alike :
    ∀ (T : Type) (d : DecidableEq T) (e : core.cmp.PartialEq T T) (c : core.marker.Copy T),
      (∀ x y, e.eq x y = ok (decide (x = y))) →
      (∀ a b, core.plain.alike e c a b = ok (decide (a = b))) ∧
      (∀ a t, core.plain.is e c a t = ok (decide (a = some t))) :=
  fun T d e c he => ⟨alike_eq e c he, is_eq e c he⟩

noncomputable instance : DecidableEq core.memory.Owner := fun _ _ => Classical.propDecidable _
noncomputable instance : DecidableEq core.field.Value := fun _ _ => Classical.propDecidable _

theorem owner_eq (a b : core.memory.Owner) :
    core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq a b = ok (decide (a = b)) := by
  unfold core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq
  cases a <;> cases b <;> simp
  · simp [core.ids.StateId.Insts.CoreCmpPartialEqStateId.eq]
  · rename_i x y
    exact alike_eq (T := Std.U32) core.ids.RowId.Insts.CoreCmpPartialEqRowId
      core.ids.RowId.Insts.CoreMarkerCopy (fun _ _ => rfl) x y

theorem address_ext (a b : Array (Option Std.U32) 5#usize)
    (h : ∀ i, i < 5 → a.val[i]? = b.val[i]?) : a = b := by
  apply (Array.eq_iff a b).2
  apply List.ext_getElem?
  intro i
  by_cases hi : i < 5
  · exact h i hi
  · have ha : a.val.length = 5 := by have := a.property; simpa using this
    have hb : b.val.length = 5 := by have := b.property; simpa using this
    rw [List.getElem?_eq_none (by omega), List.getElem?_eq_none (by omega)]

theorem part_at_eq (a : Array (Option Std.U32) 5#usize) (i : Std.Usize) :
    core.field.part_at a i = ok (a.val[i.val]?.join) := by
  unfold core.field.part_at
  simp only [lift_eq, bind_ok', slice_get]
  have : (Array.to_slice a).val = a.val := by simp [Array.to_slice]
  rw [this]
  cases a.val[i.val]? <;> simp

theorem same_address_eq (a b : Array (Option Std.U32) 5#usize) :
    core.field.same_address a b = ok (decide (a = b)) := by
  have ha : a.val.length = 5 := by have := a.property; simpa using this
  have hb : b.val.length = 5 := by have := b.property; simpa using this
  suffices h : ∃ r, core.field.same_address a b = ok r ∧ (r = true ↔ a = b) by
    obtain ⟨r, h1, h2⟩ := h
    rw [h1]; congr 1; cases r <;> simp_all
  unfold core.field.same_address core.field.same_address_loop
  apply count_ok (n := 5) (inv := fun i => ∀ k, k < i → a.val[k]? = b.val[k]?) (hn := by simp)
  · simp
  · intro i hi h1
    unfold core.field.same_address_loop.body
    simp only [part_at_eq, lift_eq, bind_ok',
      alike_eq core.cmp.PartialEqU32 core.marker.CopyU32 (fun _ _ => rfl)]
    by_cases h : i.val < 5
    · rw [ite_eq_left (by scalar_tac)]
      have e1 : a.val[i.val]?.join = b.val[i.val]?.join ↔ a.val[i.val]? = b.val[i.val]? := by
        rw [List.getElem?_eq_getElem (by omega), List.getElem?_eq_getElem (by omega)]; simp
      simp only [e1, decide_eq_true_eq]
      split
      · rename_i he
        right; refine ⟨h, _, rfl, next_place h (by scalar_tac), ?_⟩
        intro k hk
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk
        · subst hk; exact he
      · rename_i he
        left; refine ⟨_, rfl, ?_⟩
        simp only [Bool.false_eq_true, false_iff]
        rintro rfl; exact he rfl
    · rw [ite_eq_right (by scalar_tac)]
      left; refine ⟨_, rfl, ?_⟩
      simp only [true_iff]
      exact address_ext a b (fun k hk => h1 k (by omega))

theorem value_eq (a b : core.field.Value) :
    ∃ r, core.field.Value.Insts.CoreCmpPartialEqValue.eq a b = ok r ∧ (r = true ↔ a = b) := by
  unfold core.field.Value.Insts.CoreCmpPartialEqValue.eq
  cases a <;> cases b <;>
    simp only [Result.ok.injEq, exists_eq_left', reduceCtorEq, iff_self, exists_eq_left,
      Bool.false_eq_true, decide_eq_true_eq, core.field.Value.Switch.injEq,
      core.field.Value.Amount.injEq, core.field.Value.Pair.injEq, core.field.Value.Pick.injEq,
      core.field.Value.Number.injEq, core.field.Value.Address.injEq, core.field.Value.Words.injEq,
      core.field.Value.Own.injEq, same_address_eq, vec_deref, same_eq, lift_eq, bind_ok']
  · rename_i x y
    have := alike_eq (T := Std.U32) core.ids.OptionId.Insts.CoreCmpPartialEqOptionId
      core.ids.OptionId.Insts.CoreMarkerCopy (fun _ _ => rfl) x y
    exact ⟨_, this, by simp⟩
  · rename_i x y
    have := alike_eq (T := Std.I64) core.cmp.PartialEqI64 core.marker.CopyI64 (fun _ _ => rfl) x y
    exact ⟨_, this, by simp⟩
  · split <;> simp_all
  · rename_i x y; cases x; cases y; simp
  · rename_i x y; cases x; cases y; simp

theorem value_clone (a : core.field.Value) : core.field.Value.Insts.CoreCloneClone.clone a = ok a := by
  unfold core.field.Value.Insts.CoreCloneClone.clone
  cases a <;> simp [copy_eq]

theorem contract_kit_value_eq :
    (∀ a b : core.field.Value, ∃ r,
      core.field.Value.Insts.CoreCmpPartialEqValue.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
    (∀ a b : core.memory.Owner, ∃ r,
      core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq a b = ok r ∧ (r = true ↔ a = b)) ∧
    (∀ a : core.field.Value, core.field.Value.Insts.CoreCloneClone.clone a = ok a) :=
  ⟨value_eq, fun a b => ⟨_, owner_eq a b, by simp⟩, value_clone⟩

/-! ### What is kept -/

@[simp] theorem fieldid_eq (a b : core.ids.FieldId) :
    core.ids.FieldId.Insts.CoreCmpPartialEqFieldId.eq a b = ok (decide (a = b)) := rfl

/-- The first value kept for this field of this thing. -/
noncomputable def kept (l : List core.memory.Kept) (o : core.memory.Owner) (f : core.ids.FieldId) :
    Option core.field.Value :=
  (l.find? (fun k => decide (k.owner = o ∧ k.field = f))).map (·.value)

theorem find_none_take {α : Type _} (p : α → Bool) (l : List α) (n : Nat)
    (h : ∀ k, k < n → ∀ a, l[k]? = some a → p a = false) : l.find? p = (l.drop n).find? p := by
  conv => lhs; rw [← List.take_append_drop n l, List.find?_append]
  have : (l.take n).find? p = none := by
    rw [List.find?_eq_none]
    intro x hx
    obtain ⟨k, hk, hk'⟩ := List.getElem_of_mem hx
    have h1 : k < n := by simp at hk; omega
    have h2 : k < l.length := by simp at hk; omega
    rw [h k h1 x (by rw [List.getElem?_eq_getElem h2, ← hk']; simp)]; simp
  rw [this]; simp

theorem memory_value_ok (m : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId) :
    core.memory.Memory.value m o f = ok (kept m.values.val o f) := by
  suffices h : ∃ r, core.memory.Memory.value m o f = ok r ∧ r = kept m.values.val o f by
    obtain ⟨r, h1, h2⟩ := h; rw [h1, h2]
  unfold core.memory.Memory.value core.memory.Memory.value_loop
  apply count_ok (n := m.values.val.length)
    (inv := fun i => ∀ k, k < i → ∀ a, m.values.val[k]? = some a →
      decide (a.owner = o ∧ a.field = f) = false) (hn := by simp)
  · simp
  · intro i hi h1
    unfold core.memory.Memory.value_loop.body
    have hl := vec_len_le m.values
    have hd := find_none_take (fun k : core.memory.Kept => decide (k.owner = o ∧ k.field = f))
      m.values.val i.val h1
    by_cases h : i.val < m.values.val.length
    · rw [ite_eq_left ((lt_vlen _ _).2 h)]
      have hg : m.values.val[i.val]? = some m.values.val[i.val] := by simp [h]
      rw [List.drop_eq_getElem_cons h] at hd
      simp only [vec_deref, slice_get, vec_slice_val, hg, bind_ok', lift_eq, owner_eq, fieldid_eq,
        value_clone, decide_eq_true_eq]
      by_cases ho : m.values.val[i.val].owner = o
      · by_cases hf : m.values.val[i.val].field = f
        · left; refine ⟨some m.values.val[i.val].value, by simp [ho, hf], ?_⟩
          unfold kept; rw [hd, List.find?_cons_of_pos (by simp [ho, hf])]; rfl
        · right; refine ⟨h, core.num.Usize.saturating_add i 1#usize, by simp [ho, hf], next_place h hl, ?_⟩
          intro k hk a ha
          rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
          · exact h1 k hk a ha
          · subst hk; rw [hg] at ha; cases ha; simp [hf]
      · right; refine ⟨h, core.num.Usize.saturating_add i 1#usize, by simp [ho], next_place h hl, ?_⟩
        intro k hk a ha
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk a ha
        · subst hk; rw [hg] at ha; cases ha; simp [ho]
    · rw [ite_eq_right (by rw [lt_vlen]; exact h)]
      left; refine ⟨_, rfl, ?_⟩
      unfold kept; rw [hd, List.drop_eq_nil_of_le (by omega)]; simp

theorem kept_set_other (l : List core.memory.Kept) (i : Nat) (k : core.memory.Kept)
    (h : l[i]? = some k) (o' : core.memory.Owner) (f' : core.ids.FieldId)
    (hne : ¬ (k.owner = o' ∧ k.field = f')) (v : core.field.Value) :
    kept (l.set i { k with value := v }) o' f' = kept l o' f' := by
  unfold kept
  induction l generalizing i with
  | nil => simp
  | cons a l ih =>
    cases i with
    | zero =>
      simp at h; subst h
      rw [List.set_cons_zero, List.find?_cons_of_neg (by simpa using hne),
        List.find?_cons_of_neg (by simpa using hne)]
    | succ i =>
      rw [List.set_cons_succ, List.find?_cons, List.find?_cons]
      split
      · rfl
      · exact ih i (by simpa using h)

theorem kept_set_self (l : List core.memory.Kept) (i : Nat) (k : core.memory.Kept)
    (h : l[i]? = some k) (hb : ∀ j, j < i → ∀ a, l[j]? = some a →
      decide (a.owner = k.owner ∧ a.field = k.field) = false) (v : core.field.Value) :
    kept (l.set i { k with value := v }) k.owner k.field = some v := by
  unfold kept
  induction l generalizing i with
  | nil => simp at h
  | cons a l ih =>
    cases i with
    | zero => rw [List.set_cons_zero, List.find?_cons_of_pos (by simp)]; rfl
    | succ i =>
      rw [List.set_cons_succ, List.find?_cons_of_neg
        (by simpa using hb 0 (by omega) a (by simp))]
      exact ih i (by simpa using h) (fun j hj b hbj => hb (j + 1) (by omega) b (by simpa using hbj))

theorem memory_keep_ok (m : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId)
    (v : core.field.Value) :
    T True (core.memory.Memory.keep m o f v) (fun m' => ∃ vs : alloc.vec.Vec core.memory.Kept, m' = { m with values := vs } ∧
      kept vs.val o f = some v ∧
      ∀ o' f', (o', f') ≠ (o, f) → kept vs.val o' f' = kept m.values.val o' f') := by
  unfold core.memory.Memory.keep core.memory.Memory.keep_loop
  refine T.bind (Q := fun r => ∃ vs : alloc.vec.Vec core.memory.Kept, r = (vs, m.pressed, m.tabs, m.shut, m.query, m.folded, m.only,
      m.busy, m.free_at, m.saves, m.row, m.rest, m.stays, m.service, m.settings, m.log) ∧
      kept vs.val o f = some v ∧
      ∀ o' f', (o', f') ≠ (o, f) → kept vs.val o' f' = kept m.values.val o' f') ?_ ?_
  · refine T.loop (fun x => m.values.val.length - x.2.val)
      (fun x => x.1 = m ∧ x.2.val ≤ m.values.val.length ∧
        ∀ k, k < x.2.val → ∀ a, m.values.val[k]? = some a →
          decide (a.owner = o ∧ a.field = f) = false) _ (by simp) ?_
    rintro ⟨m', i⟩ ⟨rfl, hi, h1⟩
    simp only at hi h1 ⊢
    unfold core.memory.Memory.keep_loop.body
    have hl := vec_len_le m'.values
    by_cases h : i.val < m'.values.val.length
    · rw [ite_eq_left ((lt_vlen _ _).2 h)]
      have hg : m'.values.val[i.val]? = some m'.values.val[i.val] := by simp [h]
      have hsame : m'.values.slice.set_opt i (some m'.values.val[i.val]) = m'.values.slice :=
        slice_set_same _ _ hg
      have hnext : ∀ (P : Prop), P → (P → ¬ (m'.values.val[i.val].owner = o ∧ m'.values.val[i.val].field = f)) →
          Going (fun x => x.1 = m' ∧ x.2.val ≤ m'.values.val.length ∧
            ∀ k, k < x.2.val → ∀ a, m'.values.val[k]? = some a →
              decide (a.owner = o ∧ a.field = f) = false) (fun x => m'.values.val.length - x.2.val)
            (fun r => ∃ vs : alloc.vec.Vec core.memory.Kept, r = (vs, m'.pressed, m'.tabs, m'.shut, m'.query, m'.folded, m'.only,
              m'.busy, m'.free_at, m'.saves, m'.row, m'.rest, m'.stays, m'.service, m'.settings,
              m'.log) ∧ kept vs.val o f = some v ∧
              ∀ o' f', (o', f') ≠ (o, f) → kept vs.val o' f' = kept m'.values.val o' f') (m', i)
            (cont (m', core.num.Usize.saturating_add i 1#usize)) := by
        intro P hp hn
        simp only [going_cont, next_place h hl]
        refine ⟨⟨trivial, h, ?_⟩, by omega⟩
        intro k hk a ha
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk a ha
        · subst hk; rw [hg] at ha; cases ha; simpa using hn hp
      simp only [vec_deref_mut, slice_get_mut, vec_slice_val, hg, bind_ok', lift_eq, uncurry_pair,
        owner_eq, fieldid_eq, decide_eq_true_eq, hsame, vec_mk_slice]
      split
      · split
        · rename_i ho hf
          refine T.ok ?_
          simp only [going_done]
          refine ⟨_, rfl, ?_, ?_⟩
          · simp only [vec_mk_val, slice_set_some, vec_slice_val]
            subst ho hf
            exact kept_set_self _ _ _ hg h1 v
          · intro o' f' hne
            simp only [vec_mk_val, slice_set_some, vec_slice_val]
            refine kept_set_other _ _ _ hg o' f' ?_ v
            rintro ⟨h2, h3⟩
            exact hne (by rw [← h2, ← h3, ho, hf])
        · rename_i ho hf
          exact T.ok (hnext _ hf (fun hf => by simp [hf]))
      · rename_i ho
        exact T.ok (hnext _ ho (fun ho => by simp [ho]))
    · rw [ite_eq_right (by rw [lt_vlen]; exact h)]
      refine T.bind (push_sp _ _) ?_
      intro w _ hw
      refine T.ok ?_
      simp only [going_done]
      refine ⟨w, rfl, ?_, ?_⟩
      · unfold kept; rw [hw, List.find?_append]
        have : m'.values.val.find? (fun k => decide (k.owner = o ∧ k.field = f)) = none := by
          rw [find_none_take _ _ i.val h1, List.drop_eq_nil_of_le (by omega)]; rfl
        rw [this]; simp
      · intro o' f' hne
        unfold kept; rw [hw, List.find?_append]
        have : decide (o = o' ∧ f = f') = false := by
          simp only [decide_eq_false_iff_not]; rintro ⟨rfl, rfl⟩; exact hne rfl
        rw [List.find?_cons_of_neg (by simpa using this)]; simp
  · rintro r - ⟨vs, rfl, h1, h2⟩
    exact T.ok ⟨vs, rfl, h1, h2⟩

theorem contract_kit_draft_owner :
    ∀ (m m' : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId)
      (v : core.field.Value), core.memory.Memory.keep m o f v = ok m' →
      core.memory.Memory.value m' o f = ok (some v) ∧
      ∀ o' f', (o', f') ≠ (o, f) →
        core.memory.Memory.value m' o' f' = core.memory.Memory.value m o' f' := by
  intro m m' o f v h
  obtain ⟨vs, rfl, h1, h2⟩ := (memory_keep_ok m o f v).get h
  refine ⟨by rw [memory_value_ok]; exact congrArg _ h1, fun o' f' hn => ?_⟩
  rw [memory_value_ok, memory_value_ok]; exact congrArg _ (h2 o' f' hn)

/-! ## Enums -/

/-! ### The `==` that Rust derives -/

theorem core.ids.TabId.Insts.CoreCmpPartialEqTabId.eq.sp (a b : core.ids.TabId) :
    T False (core.ids.TabId.Insts.CoreCmpPartialEqTabId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.TabId.Insts.CoreCmpPartialEqTabId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.ids.CommandId.Insts.CoreCmpPartialEqCommandId.eq.sp (a b : core.ids.CommandId) :
    T False (core.ids.CommandId.Insts.CoreCmpPartialEqCommandId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.CommandId.Insts.CoreCmpPartialEqCommandId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.ids.FieldId.Insts.CoreCmpPartialEqFieldId.eq.sp (a b : core.ids.FieldId) :
    T False (core.ids.FieldId.Insts.CoreCmpPartialEqFieldId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.FieldId.Insts.CoreCmpPartialEqFieldId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.field.Zone.Insts.CoreCmpPartialEqZone.eq.sp (a b : core.field.Zone) :
    T False (core.field.Zone.Insts.CoreCmpPartialEqZone.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.field.Zone.Insts.CoreCmpPartialEqZone.eq
  cases a <;> cases b <;>
    simp only [core.field.Zone.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.ids.RowId.Insts.CoreCmpPartialEqRowId.eq.sp (a b : core.ids.RowId) :
    T False (core.ids.RowId.Insts.CoreCmpPartialEqRowId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.RowId.Insts.CoreCmpPartialEqRowId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.ids.StateId.Insts.CoreCmpPartialEqStateId.eq.sp (a b : core.ids.StateId) :
    T False (core.ids.StateId.Insts.CoreCmpPartialEqStateId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.StateId.Insts.CoreCmpPartialEqStateId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.ids.OptionId.Insts.CoreCmpPartialEqOptionId.eq.sp (a b : core.ids.OptionId) :
    T False (core.ids.OptionId.Insts.CoreCmpPartialEqOptionId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.OptionId.Insts.CoreCmpPartialEqOptionId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.view.Role.Insts.CoreCmpPartialEqRole.eq.sp (a b : core.view.Role) :
    T False (core.view.Role.Insts.CoreCmpPartialEqRole.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.view.Role.Insts.CoreCmpPartialEqRole.eq
  cases a <;> cases b <;>
    simp only [core.view.Role.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp (a b : core.engine.Focus) :
    T False (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq
  cases a <;> cases b <;>
    simp only [core.engine.Focus.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.say.Tone.Insts.CoreCmpPartialEqTone.eq.sp (a b : core.say.Tone) :
    T False (core.say.Tone.Insts.CoreCmpPartialEqTone.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.say.Tone.Insts.CoreCmpPartialEqTone.eq
  cases a <;> cases b <;>
    simp only [core.say.Tone.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.ids.KindId.Insts.CoreCmpPartialEqKindId.eq.sp (a b : core.ids.KindId) :
    T False (core.ids.KindId.Insts.CoreCmpPartialEqKindId.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.KindId.Insts.CoreCmpPartialEqKindId.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.view.Shape.Insts.CoreCmpPartialEqShape.eq.sp (a b : core.view.Shape) :
    T False (core.view.Shape.Insts.CoreCmpPartialEqShape.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.view.Shape.Insts.CoreCmpPartialEqShape.eq
  cases a <;> cases b <;>
    simp only [core.view.Shape.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.engine.clock.Due.Insts.CoreCmpPartialEqDue.eq.sp (a b : core.engine.clock.Due) :
    T False (core.engine.clock.Due.Insts.CoreCmpPartialEqDue.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.engine.clock.Due.Insts.CoreCmpPartialEqDue.eq
  cases a <;> cases b <;>
    simp only [core.engine.clock.Due.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.engine.command.Hit.Insts.CoreCmpPartialEqHit.eq.sp (a b : core.engine.command.Hit) :
    T False (core.engine.command.Hit.Insts.CoreCmpPartialEqHit.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.engine.command.Hit.Insts.CoreCmpPartialEqHit.eq
  cases a <;> cases b <;>
    simp only [core.engine.command.Hit.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp (a b : core.view.Chord) :
    T False (core.view.Chord.Insts.CoreCmpPartialEqChord.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.view.Chord.Insts.CoreCmpPartialEqChord.eq
  cases a <;> cases b <;>
    simp only [core.view.Chord.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.view.Place.Insts.CoreCmpPartialEqPlace.eq.sp (a b : core.view.Place) :
    T False (core.view.Place.Insts.CoreCmpPartialEqPlace.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.view.Place.Insts.CoreCmpPartialEqPlace.eq
  cases a <;> cases b <;>
    simp only [core.view.Place.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.field.FieldKey.Insts.CoreCmpPartialEqFieldKey.eq.sp (a b : core.field.FieldKey) :
    T False (core.field.FieldKey.Insts.CoreCmpPartialEqFieldKey.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.field.FieldKey.Insts.CoreCmpPartialEqFieldKey.eq
  cases a <;> cases b <;>
    simp only [core.field.FieldKey.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.input.Handled.Insts.CoreCmpPartialEqHandled.eq.sp (a b : core.input.Handled) :
    T False (core.input.Handled.Insts.CoreCmpPartialEqHandled.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.input.Handled.Insts.CoreCmpPartialEqHandled.eq
  cases a <;> cases b <;>
    simp only [core.input.Handled.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.say.Source.Insts.CoreCmpPartialEqSource.eq.sp (a b : core.say.Source) :
    T False (core.say.Source.Insts.CoreCmpPartialEqSource.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.say.Source.Insts.CoreCmpPartialEqSource.eq
  cases a <;> cases b <;>
    simp only [core.say.Source.read_discriminant] <;>
    (try sp) <;> simp_all [core.cmp.impls.PartialEqU32.eq, core.cmp.impls.PartialEqUsize.eq]

theorem core.ids.Label.Insts.CoreCmpPartialEqLabel.eq.sp (a b : core.ids.Label) :
    T False (core.ids.Label.Insts.CoreCmpPartialEqLabel.eq a b) (fun r => r = true ↔ a = b) := by
  unfold core.ids.Label.Insts.CoreCmpPartialEqLabel.eq
  first
    | exact T.ok (by simp)
    | (cases a; cases b; sp <;> simp_all)

theorem core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq.sp (a b : core.memory.Owner) :
    T False (core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq a b) (fun r => r = true ↔ a = b) := by
  rw [owner_eq]; exact T.ok (by simp)

theorem core.field.Value.Insts.CoreCmpPartialEqValue.eq.sp (a b : core.field.Value) :
    T False (core.field.Value.Insts.CoreCmpPartialEqValue.eq a b) (fun r => r = true ↔ a = b) :=
  Or.inl (value_eq a b)

theorem core.field.Value.Insts.CoreCloneClone.clone.sp (a : core.field.Value) :
    T False (core.field.Value.Insts.CoreCloneClone.clone a) (fun r => r = a) := by
  rw [value_clone]; exact T.ok rfl

/-! ## Field -/

/-! ### Numbers -/

theorem core.ruler.clamp.sp (v low high : Std.I64) :
    T False (core.ruler.clamp v low high) (fun r => r.val = max low.val (min v.val high.val)) := by
  unfold core.ruler.clamp; sp <;> scalar_tac

theorem same_side {a b : Int} (h : (a < 0) = (b < 0)) : 0 ≤ a * b := by
  by_cases ha : a < 0
  · have hb : b < 0 := by rw [← h]; exact ha
    exact le_of_lt (mul_pos_of_neg_of_neg ha hb)
  · have hb : ¬ b < 0 := by rw [← h]; exact ha
    exact mul_nonneg (by omega) (by omega)
theorem other_side {a b : Int} (h : ¬ (a < 0) = (b < 0)) : a * b ≤ 0 := by
  by_cases ha : a < 0
  · have hb : ¬ b < 0 := by intro hb; exact h (by simp [ha, hb])
    exact mul_nonpos_of_nonpos_of_nonneg (by omega) (by omega)
  · have hb : b < 0 := by by_contra hb; exact h (by simp [ha, hb])
    exact mul_nonpos_of_nonneg_of_nonpos (by omega) (by omega)

theorem core.plain.times.sp (a b : Std.I64) :
    T False (core.plain.times a b) (fun r => r.val = max I64.min (min I64.max (a.val * b.val))) := by
  unfold core.plain.times
  obtain ⟨hs, hn⟩ := i64_cmul a b
  have hr : I64.min ≤ 0 ∧ 0 ≤ I64.max := by simp [I64.min, I64.max, I64.numBits, IScalarTy.numBits]
  sp
  · rename_i h1 h2
    have h3 := same_side (a := a.val) (b := b.val) (by simpa [IScalar.lt_equiv] using h2)
    have := hn h1
    simp only [i64_max_val, i64_min_val, i128_max_val, i128_min_val]; omega
  · rename_i h1 h2
    have h3 := other_side (a := a.val) (b := b.val) (by simpa [IScalar.lt_equiv] using h2)
    have := hn h1
    simp only [i64_max_val, i64_min_val, i128_max_val, i128_min_val]; omega
  · rename_i h1; have := hs _ h1; omega

theorem core.plain.times_wide.sp (a b : Std.I128) :
    T False (core.plain.times_wide a b)
      (fun r => r.val = max I128.min (min I128.max (a.val * b.val))) := by
  unfold core.plain.times_wide
  obtain ⟨hs, hn⟩ := i128_cmul a b
  have hr : I128.min ≤ 0 ∧ 0 ≤ I128.max := by simp [I128.min, I128.max, I128.numBits, IScalarTy.numBits]
  sp
  · rename_i h1 h2
    have h3 := same_side (a := a.val) (b := b.val) (by simpa [IScalar.lt_equiv] using h2)
    have := hn h1
    simp only [i64_max_val, i64_min_val, i128_max_val, i128_min_val]; omega
  · rename_i h1 h2
    have h3 := other_side (a := a.val) (b := b.val) (by simpa [IScalar.lt_equiv] using h2)
    have := hn h1
    simp only [i64_max_val, i64_min_val, i128_max_val, i128_min_val]; omega
  · rename_i h1; have := hs _ h1; omega

/-! ### Fields -/

theorem core.field.first_digits.sp (n highest : Std.I64) (h : 0 ≤ highest.val) (hn : 0 ≤ n.val) :
    T False (core.field.first_digits n highest) (fun r => 0 ≤ r.val ∧ r.val ≤ highest.val) := by
  unfold core.field.first_digits core.field.first_digits_loop
  refine T.loop (fun n => n.val.toNat) (fun n => 0 ≤ n.val) _ hn ?_
  intro x hx
  unfold core.field.first_digits_loop.body
  obtain ⟨hs, hn⟩ := i64_cdiv x 10#i64
  sp <;> rename_i h1
  · cases ho : I64.checked_div x 10#i64 with
    | none => have := hn ho; scalar_tac
    | some z =>
      simp only [core.option.Option.unwrap_or, Option.getD, going_cont]
      have h2 : z.val = x.val.tdiv 10 := (hs z ho).2
      rw [Int.tdiv_eq_ediv_of_nonneg hx] at h2
      have : highest.val < x.val := by scalar_tac
      omega
  · simp only [going_done]; scalar_tac

theorem contract_kit_field_typed : ∀ (old : Option Std.I64) (fresh : Bool) (digit : Std.U32),
    digit.val ≤ 9 → ∃ n, core.field.typed_number old fresh digit = ok n ∧
      -999 ≤ n.val ∧ n.val ≤ 9999 := by
  intro old fresh digit hd
  apply T.out
  unfold core.field.typed_number
  have hv : (UScalar.hcast .I64 digit).val = digit.val := by
    have := ok_of_spec (UScalar.hcast_inBounds_spec .I64 digit (by scalar_tac))
    simpa using this
  sp <;> (try simp only [i64_ssub, i64_sadd]) <;> scalar_tac

theorem contract_kit_field_pair : ∀ (a b «to» min max gap : Std.I64) (m : core.field.Mark),
    0 ≤ gap.val → min.val ≤ a.val → a.val + gap.val ≤ b.val → b.val ≤ max.val →
    -2^62 < min.val → max.val < 2^62 →
    ∃ a' b', core.field.moved_pair (a, b) m «to» (min, max) gap = ok (a', b') ∧
      min.val ≤ a'.val ∧ a'.val + gap.val ≤ b'.val ∧ b'.val ≤ max.val ∧
      (m = core.field.Mark.Lower →
        a'.val = Max.max min.val (Min.min («to»).val (max.val - gap.val)) ∧
        (b' = b ∨ (b.val < b'.val ∧ b'.val = a'.val + gap.val))) ∧
      (m = core.field.Mark.Upper →
        b'.val = Max.max (min.val + gap.val) (Min.min («to»).val max.val) ∧
        (a' = a ∨ (a'.val < a.val ∧ a'.val = b'.val - gap.val))) := by
  intro a b «to» min max gap m h1 h2 h3 h4 h5 h6
  suffices h : T False (core.field.moved_pair (a, b) m «to» (min, max) gap) (fun r =>
      min.val ≤ r.1.val ∧ r.1.val + gap.val ≤ r.2.val ∧ r.2.val ≤ max.val ∧
      (m = core.field.Mark.Lower →
        r.1.val = Max.max min.val (Min.min («to»).val (max.val - gap.val)) ∧
        (r.2 = b ∨ (b.val < r.2.val ∧ r.2.val = r.1.val + gap.val))) ∧
      (m = core.field.Mark.Upper →
        r.2.val = Max.max (min.val + gap.val) (Min.min («to»).val max.val) ∧
        (r.1 = a ∨ (r.1.val < a.val ∧ r.1.val = r.2.val - gap.val)))) by
    obtain ⟨⟨a', b'⟩, h⟩ := h.out
    exact ⟨a', b', h⟩
  unfold core.field.moved_pair
  sp <;> (simp only [reduceCtorEq, false_implies, true_implies, and_true, true_and]) <;>
    norm_num at h5 h6 <;> (try simp only [i64_ssub, i64_sadd] at *) <;> scalar_tac

/-! #### Choices -/

@[simp] theorem optionid_eq (a b : core.ids.OptionId) :
    core.ids.OptionId.Insts.CoreCmpPartialEqOptionId.eq a b = ok (decide (a = b)) := rfl

theorem core.field.has_option.sp (options : Slice core.field.Choice) (id : core.ids.OptionId) :
    T False (core.field.has_option options id) (fun b => b = true ↔ ∃ x ∈ options.val, x.id = id) := by
  unfold core.field.has_option core.field.has_option_loop
  left
  exact any_ok (l := options.val) (fun x => x.id = id) true
    (slice_len_le _) (body := fun i => core.field.has_option_loop.body options id i)
    (x := 0#usize) rfl (by
      intro i
      unfold core.field.has_option_loop.body
      constructor
      · intro a ha
        have hlt := (List.getElem?_eq_some_iff.1 ha).1
        simp only [slice_get, ha, bind_ok', lift_eq, optionid_eq]
        rw [ite_eq_left ((lt_len _ _).2 hlt)]
        by_cases hp : a.id = id
        · left; exact ⟨hp, by simp [hp]⟩
        · right; exact ⟨hp, by simp [hp]⟩
      · intro hn
        have hge := List.getElem?_eq_none_iff.1 hn
        rw [ite_eq_right (by rw [lt_len]; omega)]; rfl)

/-- Nothing, or one of the options. -/
def Offered (options : Slice core.field.Choice) (c : Option core.ids.OptionId) : Prop :=
  c = none ∨ ∃ x ∈ options.val, c = some x.id

theorem core.field.awake.sp (options : Slice core.field.Choice) :
    T False (core.field.awake options)
      (fun v => ∀ y ∈ v.val, ∃ x ∈ options.val, y = x.id) := by
  unfold core.field.awake core.field.awake_loop
  have hl := slice_len_le options
  refine T.loop (fun x => options.val.length - x.2.val)
    (fun x => x.2.val ≤ options.val.length ∧ x.1.val.length ≤ x.2.val ∧
      ∀ y ∈ x.1.val, ∃ z ∈ options.val, y = z.id) _ (by simp) ?_
  rintro ⟨out, i⟩ ⟨h1, h2, h3⟩
  simp only at h1 h2 h3 ⊢
  unfold core.field.awake_loop.body
  dsimp only
  by_cases h : i.val < options.val.length
  · rw [ite_eq_left ((lt_len _ _).2 h)]
    have hg : options.val[i.val]? = some options.val[i.val] := by simp [h]
    simp only [slice_get, hg, bind_ok', lift_eq]
    split
    · simp only [bind_ok']
      refine T.ok ?_
      simp only [going_cont, next_place h hl]
      exact ⟨⟨h, by omega, h3⟩, by omega⟩
    · refine T.bind (push_room _ _ (by omega)) ?_
      intro w _ hw
      refine T.ok ?_
      simp only [going_cont, next_place h hl]
      refine ⟨⟨h, by rw [hw]; simp; omega, ?_⟩, by omega⟩
      intro y hy
      rw [hw] at hy
      rcases List.mem_append.1 hy with hy | hy
      · exact h3 y hy
      · simp only [List.mem_singleton] at hy
        exact ⟨_, List.getElem_mem h, hy⟩
  · rw [ite_eq_right (by rw [lt_len]; exact h)]
    exact T.ok h3

theorem core.field.index_of.sp (l : Slice core.ids.OptionId) (id : core.ids.OptionId) :
    T False (core.field.index_of l id) (fun _ => True) := by
  unfold core.field.index_of core.field.index_of_loop
  left
  apply count_ok (n := l.val.length) (inv := fun _ => True) (hn := by simp) (hInv := trivial)
  intro i hi _
  unfold core.field.index_of_loop.body
  dsimp only
  by_cases h : i.val < l.val.length
  · rw [ite_eq_left ((lt_len _ _).2 h)]
    have hg : l.val[i.val]? = some l.val[i.val] := by simp [h]
    simp only [slice_get, hg, bind_ok', lift_eq, optionid_eq]
    split
    · left; exact ⟨_, rfl, trivial⟩
    · right; exact ⟨h, _, rfl, next_place h (slice_len_le _), trivial⟩
  · rw [ite_eq_right (by rw [lt_len]; exact h)]
    left; exact ⟨_, rfl, trivial⟩

theorem alloc.vec.Vec.is_empty.sp {α : Type _} (v : alloc.vec.Vec α) :
    T False (Aeneas.Std.alloc.vec.Vec.is_empty v) (fun b => b = true ↔ v.val = []) := by
  unfold Aeneas.Std.alloc.vec.Vec.is_empty
  exact T.ok (by simp)

theorem core.field.next_option.sp (options : Slice core.field.Choice)
    (chosen : Option core.ids.OptionId) (layout : core.field.Layout) (key : core.field.FieldKey) :
    T False (core.field.next_option options chosen layout key)
      (fun r => Offered options chosen → ∀ c, r = some c → Offered options c) := by
  unfold core.field.next_option
  refine T.bind (core.field.awake.sp options) ?_
  intro opn _ hopn
  have hat : ∀ i : Nat, Offered options (opn.val[i]?) := by
    intro i
    cases hg : opn.val[i]? with
    | none => exact Or.inl rfl
    | some y =>
      obtain ⟨x, hx, rfl⟩ := hopn y (List.mem_of_getElem? hg)
      exact Or.inr ⟨x, hx, rfl⟩
  sp
  all_goals intro h c hc
  all_goals first
    | (simp only [reduceCtorEq] at hc; done)
    | (simp only [Option.some.injEq] at hc; subst hc; first | exact h | exact hat _)
    | skip

/-! #### Addresses -/

@[simp] theorem to_slice_mut_eq (a : Array (Option Std.U32) 5#usize) :
    Array.to_slice_mut a = (Array.to_slice a, Array.from_slice a) := rfl
@[simp] theorem to_slice_val (a : Array (Option Std.U32) 5#usize) :
    (Array.to_slice a).val = a.val := by simp [Array.to_slice]
theorem from_slice_same (a : Array (Option Std.U32) 5#usize) :
    Array.from_slice a (Array.to_slice a) = a := by
  apply (Array.eq_iff _ _).2
  have ha : a.val.length = 5 := by have := a.length_eq; simpa using this
  simp [Array.from_slice, ha]
theorem from_slice_set (a : Array (Option Std.U32) 5#usize) (i : Std.Usize) (x : Option Std.U32) :
    (Array.from_slice a ((Array.to_slice a).set_opt i (some x))).val = a.val.set i.val x := by
  have ha : a.val.length = 5 := by have := a.length_eq; simpa using this
  simp [Array.from_slice, ha]

theorem core.field.typed_part.sp (old : Option Std.U32) (fresh : Bool) (digit : Std.U32) :
    T False (core.field.typed_part old fresh digit) (fun _ => True) := by
  unfold core.field.typed_part
  have hv : (UScalar.hcast .I64 digit).val = digit.val := by
    have := ok_of_spec (UScalar.hcast_inBounds_spec .I64 digit (by scalar_tac))
    simpa using this
  have hn : ∀ n : Std.U32, (UScalar.hcast .I64 n).val = n.val := by
    intro n
    have := ok_of_spec (UScalar.hcast_inBounds_spec .I64 n (by scalar_tac))
    simpa using this
  sp <;> first
    | trivial
    | (rename_i n _ _ v _ hv; simp only [i64_sadd]; have := hn n; have := hn digit; scalar_tac)

theorem core.field.address_key.sp (parts : Array (Option Std.U32) 5#usize) (held : Std.Usize)
    (moved_on : Bool) (key : core.field.FieldKey) (shift fresh : Bool) :
    T False (core.field.address_key parts held moved_on key shift fresh)
      (fun r => (held.val ≤ 4 → r.2.2.1.val ≤ 4) ∧
        ∀ j, j ≠ min held.val 4 → r.2.1.val[j]? = parts.val[j]?) := by
  unfold core.field.address_key
  refine T.bind (Q := fun p => p.val = min held.val 4) ?_ ?_
  · split <;> refine T.ok ?_ <;> scalar_tac
  intro p _ hp
  simp only [part_at_eq, bind_ok', core.field.part_limit]
  have hset : ∀ x, ∀ j, j ≠ min held.val 4 →
      (Array.from_slice parts ((Array.to_slice parts).set_opt p (some x))).val[j]? = parts.val[j]? := by
    intro x j hj
    rw [from_slice_set, List.getElem?_set_ne (by omega)]
  simp only [to_slice_mut_eq]
  sp
  all_goals try simp only [from_slice_same]
  all_goals refine ⟨fun h => ?_, fun j hj => ?_⟩
  all_goals first
    | exact trivial
    | rfl
    | exact hset _ j hj
    | scalar_tac

/-! ## Control -/

theorem core.field.shorter_number.sp (old : Option Std.I64) :
    T False (core.field.shorter_number old) (fun _ => True) := by
  unfold core.field.shorter_number; sp <;> trivial

theorem core.field.typed_number.sp (old : Option Std.I64) (fresh : Bool) (digit : Std.U32) :
    T False (core.field.typed_number old fresh digit) (fun _ => True) := by
  unfold core.field.typed_number
  have hn : ∀ n : Std.U32, (UScalar.hcast .I64 n).val = n.val := by
    intro n
    have := ok_of_spec (UScalar.hcast_inBounds_spec .I64 n (by scalar_tac))
    simpa using this
  have hd := hn digit
  sp <;> first | trivial | (simp only [i64_sadd, i64_ssub] at *; scalar_tac)

theorem core.field.moved_pair.sp (p : Std.I64 × Std.I64) (m : core.field.Mark) (t : Std.I64)
    (q : Std.I64 × Std.I64) (gap : Std.I64) :
    T False (core.field.moved_pair p m t q gap) (fun _ => True) := by
  unfold core.field.moved_pair; obtain ⟨a, b⟩ := p; obtain ⟨c, d⟩ := q; sp <;> trivial

/-- What `put` and `key` keep of a control: what it is made of, a slider's value
inside its limits, a choice among its options. -/
def KeepsControl (c c' : core.field.Control) : Prop :=
  match c with
  | .Switch _ => ∃ on, c' = .Switch on
  | .Pick options chosen layout => ∃ x, c' = .Pick options x layout ∧
      (Offered options.slice chosen → Offered options.slice x)
  | .Slider value min max step big stops => ∃ v, c' = .Slider v min max step big stops ∧
      (min.val ≤ max.val → min.val ≤ value.val ∧ value.val ≤ max.val →
        min.val ≤ v.val ∧ v.val ≤ max.val)
  | .Number _ min max step => ∃ v, c' = .Number v min max step
  | .Pair _ _ min max gap _ stops => ∃ a b m, c' = .Pair a b min max gap m stops
  | .Address _ _ _ => ∃ p h m, c' = .Address p h m
  | .Words _ _ note => ∃ t s, c' = .Words t s note
  | .Own _ _ u l said => ∃ v h, c' = .Own v h u l said

theorem keeps_control_refl (c : core.field.Control) : KeepsControl c c := by
  cases c <;> simp only [KeepsControl] <;> simp
  intro _ h1 h2; exact ⟨h1, h2⟩

theorem core.text.same.sp (a b : Slice Std.U32) :
    T False (core.text.same a b) (fun r => r = true ↔ a = b) := by
  rw [same_eq]; exact T.ok (by simp)

theorem core.text.Selection.at.sp (n : Std.Usize) :
    T False (core.text.Selection.at n) (fun _ => True) := T.ok trivial

theorem core.field.Control.put.sp (c : core.field.Control) (v : core.field.Value) :
    T False (core.field.Control.put c v) (KeepsControl c) := by
  unfold core.field.Control.put
  cases c <;> cases v <;> dsimp only <;> first
    | exact T.ok (keeps_control_refl _)
    | skip
  all_goals sp
  all_goals simp only [KeepsControl]
  all_goals first
    | (simp; done)
    | skip
  · exact ⟨_, rfl, fun _ => Or.inl rfl⟩
  · rename_i h1 h2
    refine ⟨_, rfl, fun _ => Or.inr ?_⟩
    obtain ⟨x, hx, he⟩ := h1.1 h2
    exact ⟨x, hx, by rw [he]⟩
  · exact ⟨_, rfl, fun _ => Or.inl rfl⟩
  · exact ⟨_, rfl, fun _ _ => by omega⟩

theorem core.field.Control.key.sp (c : core.field.Control) (k : core.field.FieldKey)
    (shift fresh : Bool) :
    T False (core.field.Control.key c k shift fresh) (fun r => KeepsControl c r.2.1) := by
  unfold core.field.Control.key
  cases c <;> cases k <;> dsimp only <;> first
    | exact T.ok (keeps_control_refl _)
    | skip
  all_goals sp
  all_goals try (rename_i r _ _; obtain ⟨t, p, h, m, f⟩ := r; simp only [uncurry_pair]; refine T.ok ?_)
  all_goals simp only [KeepsControl]
  all_goals first
    | (refine ⟨_, rfl, fun h => ?_⟩; rename_i h1 _; exact h1 h _ rfl)
    | (refine ⟨_, rfl, fun _ _ => ?_⟩; omega)
    | (simp; done)
    | (rename_i h1; exact ⟨_, rfl, fun h => h1 h _ rfl⟩)

/-! ## Rulers -/

theorem contract_kit_field_slider : ∀ (value min max step big : Std.I64)
    (stops : alloc.vec.Vec core.ruler.Stop) (v : core.field.Value) (k : core.field.FieldKey)
    (shift fresh : Bool), min.val ≤ value.val → value.val ≤ max.val →
    (∃ value', core.field.Control.put (.Slider value min max step big stops) v
        = ok (.Slider value' min max step big stops) ∧
      min.val ≤ value'.val ∧ value'.val ≤ max.val) ∧
    (∃ took value' fresh', core.field.Control.key (.Slider value min max step big stops) k shift fresh
        = ok (took, .Slider value' min max step big stops, fresh') ∧
      min.val ≤ value'.val ∧ value'.val ≤ max.val) := by
  intro value min max step big stops v k shift fresh h1 h2
  obtain ⟨c, h3, v', rfl, h4⟩ := (core.field.Control.put.sp (.Slider value min max step big stops) v).out
  obtain ⟨⟨t, c, f⟩, h5, v2, h6, h7⟩ :=
    (core.field.Control.key.sp (.Slider value min max step big stops) k shift fresh).out
  dsimp only at h6; subst h6
  exact ⟨⟨v', h3, h4 (by omega) ⟨h1, h2⟩⟩, ⟨t, v2, f, h5, h7 (by omega) ⟨h1, h2⟩⟩⟩

theorem contract_kit_field_choice : ∀ (options : alloc.vec.Vec core.field.Choice)
    (chosen : Option core.ids.OptionId) (layout : core.field.Layout) (v : core.field.Value)
    (k : core.field.FieldKey) (shift fresh : Bool),
    (chosen = none ∨ ∃ x ∈ options.val, chosen = some x.id) →
    (∃ chosen', core.field.Control.put (.Pick options chosen layout) v
        = ok (.Pick options chosen' layout) ∧
      (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id)) ∧
    (∃ took chosen' fresh', core.field.Control.key (.Pick options chosen layout) k shift fresh
        = ok (took, .Pick options chosen' layout, fresh') ∧
      (chosen' = none ∨ ∃ x ∈ options.val, chosen' = some x.id)) := by
  intro options chosen layout v k shift fresh h1
  obtain ⟨c, h3, v', rfl, h4⟩ := (core.field.Control.put.sp (.Pick options chosen layout) v).out
  obtain ⟨⟨t, c, f⟩, h5, v2, h6, h7⟩ :=
    (core.field.Control.key.sp (.Pick options chosen layout) k shift fresh).out
  dsimp only at h6; subst h6
  exact ⟨⟨v', h3, h4 h1⟩, ⟨t, v2, f, h5, h7 h1⟩⟩

theorem contract_kit_field_address : ∀ (parts : Array (Option Std.U32) 5#usize)
    (held : Std.Usize) (moved_on : Bool) (k : core.field.FieldKey) (shift fresh : Bool),
    held.val ≤ 4 → ∃ took parts' held' moved_on' fresh',
      core.field.Control.key (.Address parts held moved_on) k shift fresh
        = ok (took, .Address parts' held' moved_on', fresh') ∧
      held'.val ≤ 4 ∧ ∀ j : Nat, j ≠ held.val → parts'.val[j]? = parts.val[j]? := by
  intro parts held moved_on k shift fresh h
  obtain ⟨⟨t, p, h', m, f⟩, h1, h2, h3⟩ :=
    (core.field.address_key.sp parts held moved_on k shift fresh).out
  refine ⟨t, p, h', m, f, ?_, h2 h, fun j hj => h3 j ?_⟩
  · unfold core.field.Control.key; dsimp only; rw [h1]; simp
  · rw [Nat.min_eq_left h]; exact hj

/-- A choice's own put and key never fail. -/
theorem core.field.Control.put.total (c : core.field.Control) (v : core.field.Value) :
    ∃ c', core.field.Control.put c v = ok c' :=
  let ⟨v, h, _⟩ := (core.field.Control.put.sp c v).out; ⟨v, h⟩

/-! ### Rulers -/

theorem i64_to_i128 (a : Std.I64) : (IScalar.cast .I128 a).val = a.val := by
  have := ok_of_spec (IScalar.cast_inBounds_spec .I128 a (by scalar_tac))
  simpa using this
theorem i32_to_i128 (a : Std.I32) : (IScalar.cast .I128 a).val = a.val := by
  have := ok_of_spec (IScalar.cast_inBounds_spec .I128 a (by scalar_tac))
  simpa using this
theorem i32_to_i64 (a : Std.I32) : (IScalar.cast .I64 a).val = a.val := by
  have := ok_of_spec (IScalar.cast_inBounds_spec .I64 a (by scalar_tac))
  simpa using this
theorem u32_to_i64 (a : Std.U32) : (UScalar.hcast .I64 a).val = a.val := by
  have := ok_of_spec (UScalar.hcast_inBounds_spec .I64 a (by scalar_tac))
  simpa using this
theorem u32_to_i128 (a : Std.U32) : (UScalar.hcast .I128 a).val = a.val := by
  have := ok_of_spec (UScalar.hcast_inBounds_spec .I128 a (by scalar_tac))
  simpa using this
theorem i128_to_i64 (a : Std.I128) (h1 : I64.min ≤ a.val) (h2 : a.val ≤ I64.max) :
    (IScalar.cast .I64 a).val = a.val := by
  have := ok_of_spec (IScalar.cast_inBounds_spec .I64 a (by scalar_tac))
  simpa using this

theorem i128_range : I128.min = -2^127 ∧ I128.max = 2^127 - 1 := by
  simp [I128.min, I128.max, I128.numBits, IScalarTy.numBits]
theorem i64_range : I64.min = -2^63 ∧ I64.max = 2^63 - 1 := by
  simp [I64.min, I64.max, I64.numBits, IScalarTy.numBits]
theorem i64_in (a : Std.I64) : -2^63 ≤ a.val ∧ a.val < 2^63 := by
  have := i64_range; constructor <;> scalar_tac
theorem i32_in (a : Std.I32) : -2^31 ≤ a.val ∧ a.val < 2^31 := by
  constructor <;> scalar_tac
theorem u32_in (a : Std.U32) : (0:Int) ≤ a.val ∧ (a.val : Int) < 2^32 := by
  constructor <;> scalar_tac

theorem percent_val : core.ruler.PERCENT.val = 1000000 := by simp [core.ruler.PERCENT]

/-- Where `v` stands on the line through two stops, in whole numbers without limits. -/
def onLine (a b : core.ruler.Stop) (v : Int) : Int :=
  a.percent.val * 1000000 +
    Int.tdiv ((v - a.value.val) * (b.percent.val - a.percent.val) * 1000000) (b.value.val - a.value.val)

theorem abs_mul_le {a b m n : Int} (ha : |a| ≤ m) (hb : |b| ≤ n) : |a * b| ≤ m * n := by
  rw [abs_mul]; exact mul_le_mul ha hb (abs_nonneg _) (le_trans (abs_nonneg _) ha)
theorem abs_tdiv_le (a b : Int) : |Int.tdiv a b| ≤ |a| := by
  rw [Int.abs_eq_natAbs, Int.abs_eq_natAbs, Int.natAbs_tdiv]
  exact_mod_cast Nat.div_le_self _ _

theorem onLine_bound (a b : core.ruler.Stop) (v : Std.I64) : |onLine a b v.val| ≤ 2^118 := by
  have h1 := i64_in v; have h2 := i64_in a.value
  have h3 := i32_in a.percent; have h4 := i32_in b.percent
  have e1 : |v.val - a.value.val| ≤ 2^64 := by rw [abs_le]; omega
  have e2 : |b.percent.val - a.percent.val| ≤ 2^32 := by rw [abs_le]; omega
  have e3 := abs_mul_le (abs_mul_le e1 e2) (show |(1000000:Int)| ≤ 1000000 by norm_num)
  have e4 := abs_tdiv_le ((v.val - a.value.val) * (b.percent.val - a.percent.val) * 1000000)
    (b.value.val - a.value.val)
  unfold onLine
  refine le_trans (abs_add_le _ _) ?_
  have e5 : |a.percent.val * 1000000| ≤ 2^31 * 1000000 := by rw [abs_le]; omega
  have := le_trans e4 e3
  norm_num at this e5 ⊢; linarith

theorem core.ruler.between.sp (a b : core.ruler.Stop) (v : Std.I64) :
    T False (core.ruler.between a b v) (fun r => r.val = onLine a b v.val) := by
  have h1 := i64_in v; have h2 := i64_in a.value; have h2' := i64_in b.value
  have h3 := i32_in a.percent; have h4 := i32_in b.percent
  obtain ⟨m1, m2⟩ := i128_range
  have e1 : |v.val - a.value.val| ≤ 2^64 := by rw [abs_le]; omega
  have e2 : |b.percent.val - a.percent.val| ≤ 2^32 := by rw [abs_le]; omega
  have e3 := abs_mul_le e1 e2
  have e4 := abs_mul_le e3 (show |(1000000:Int)| ≤ 1000000 by norm_num)
  have e5 := abs_tdiv_le ((v.val - a.value.val) * (b.percent.val - a.percent.val) * 1000000)
    (b.value.val - a.value.val)
  have e6 := le_trans e5 e4
  rw [abs_le] at e3 e4 e6
  unfold core.ruler.between onLine
  simp only [lift_eq, bind_ok']
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro start _ hs
  rw [i32_to_i128, percent_val, m1, m2] at hs
  have hs : start.val = a.percent.val * 1000000 := by omega
  have hsp : (core.num.I128.saturating_sub (IScalar.cast .I128 b.value) (IScalar.cast .I128 a.value)).val
      = b.value.val - a.value.val := by
    rw [i128_ssub, i64_to_i128, i64_to_i128, m1, m2]; omega
  split
  · rename_i h0
    refine T.ok ?_
    rw [h0] at hsp
    have : b.value.val - a.value.val = 0 := by rw [← hsp]; rfl
    rw [this, hs]; simp
  rename_i h0
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro p _ hp
  rw [i128_ssub, i128_ssub, i64_to_i128, i64_to_i128, i32_to_i128, i32_to_i128, m1, m2] at hp
  have hr1 : max (-2^127) (min (2^127-1) (v.val - a.value.val)) = v.val - a.value.val := by omega
  have hr2 : max (-2^127) (min (2^127-1) (b.percent.val - a.percent.val)) = b.percent.val - a.percent.val := by omega
  rw [hr1, hr2] at hp
  have hp : p.val = (v.val - a.value.val) * (b.percent.val - a.percent.val) := by norm_num at e3 hp ⊢; omega
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro q _ hq
  rw [hp, percent_val, m1, m2] at hq
  have hq : q.val = (v.val - a.value.val) * (b.percent.val - a.percent.val) * 1000000 := by
    norm_num at e4 hq ⊢; omega
  obtain ⟨d1, d2⟩ := i128_cdiv q (core.num.I128.saturating_sub (IScalar.cast .I128 b.value) (IScalar.cast .I128 a.value))
  split
  · rename_i hn
    exfalso
    rcases d2 hn with h | h
    · exact h0 (by apply IScalar.eq_of_val_eq; rw [h]; rfl)
    · rw [hq, m1] at h; norm_num at h e4; omega
  · rename_i x hx
    refine T.ok ?_
    have := (d1 x hx).2
    rw [i128_sadd, this, hsp, hq, hs, m1, m2]
    norm_num at e6 ⊢; omega

/-- The piece of the ruler that `v` is measured on. -/
def Piece (stops : List core.ruler.Stop) (v : Int) (j : Nat) (a b : core.ruler.Stop) : Prop :=
  stops[j]? = some a ∧ stops[j+1]? = some b ∧
    (∀ i s, 0 < i → i ≤ j → stops[i]? = some s → s.value.val < v) ∧
    (v ≤ b.value.val ∨ stops.length = j + 2)

theorem core.ruler.place.sp (stops : Slice core.ruler.Stop) (v : Std.I64) :
    T False (core.ruler.place stops v) (fun r =>
      (stops.val.length < 2 ∧ r.val = 0) ∨
      ∃ j a b, Piece stops.val v.val j a b ∧ r.val = onLine a b v.val) := by
  unfold core.ruler.place core.ruler.place_loop
  have hl := slice_len_le stops
  refine T.loop (fun j => stops.val.length - j.val)
    (fun j => 1 ≤ j.val ∧ (j.val ≤ stops.val.length ∨ j.val = 1) ∧ (2 ≤ stops.val.length → j.val < stops.val.length) ∧
      ∀ i s, 0 < i → i < j.val → stops.val[i]? = some s → s.value.val < v.val) _ ?_ ?_
  · refine ⟨by simp, by simp, by intro h; simp; omega, ?_⟩
    intro i s h1 h2; simp at h2; omega
  intro j ⟨h1, h2, h3, h4⟩
  unfold core.ruler.place_loop.body
  simp only [lift_eq, bind_ok', slice_get]
  split
  · rename_i hj
    rw [lt_len] at hj
    have hjm : (core.num.Usize.saturating_sub j 1#usize).val = j.val - 1 := by simp
    rw [hjm, List.getElem?_eq_getElem (show j.val - 1 < stops.val.length by omega),
      List.getElem?_eq_getElem hj]
    dsimp only
    have hn := next_place hj hl
    have piece : ∀ (h : v.val ≤ (stops.val[j.val]).value.val ∨ stops.val.length = j.val + 1),
        Piece stops.val v.val (j.val - 1) (stops.val[j.val-1]) (stops.val[j.val]) := by
      intro h
      refine ⟨List.getElem?_eq_getElem _, ?_, ?_, ?_⟩
      · rw [show j.val - 1 + 1 = j.val by omega]; exact List.getElem?_eq_getElem _
      · intro i s hi1 hi2; exact h4 i s hi1 (by omega)
      · rcases h with h | h
        · exact Or.inl h
        · right; omega
    split
    · rename_i hv
      refine T.bind (core.ruler.between.sp _ _ _) ?_
      intro r _ hr
      refine T.ok (Or.inr ⟨_, _, _, piece (Or.inl (by simpa [IScalar.le_equiv] using hv)), hr⟩)
    · rename_i hv
      split
      · rename_i hlast
        refine T.bind (core.ruler.between.sp _ _ _) ?_
        intro r _ hr
        refine T.ok (Or.inr ⟨_, _, _, piece (Or.inr ?_), hr⟩)
        have : stops.val.length ≤ j.val + 1 := by
          have := hlast; rw [ge_iff_le, UScalar.le_equiv, hn] at this; simpa using this
        omega
      · rename_i hlast
        have hlast : j.val + 1 < stops.val.length := by
          have := hlast; rw [ge_iff_le, UScalar.le_equiv, hn] at this; simpa using this
        refine T.ok ?_
        simp only [going_cont, hn]
        refine ⟨⟨by omega, by omega, by omega, ?_⟩, by omega⟩
        intro i s hi1 hi2 hs
        by_cases hij : i = j.val
        · subst hij
          rw [List.getElem?_eq_getElem hj] at hs
          simp only [Option.some.injEq] at hs; subst hs
          have := hv; rw [IScalar.le_equiv] at this; omega
        · exact h4 i s hi1 (by omega) hs
  · rename_i hj
    rw [lt_len] at hj
    refine T.ok (Or.inl ⟨by omega, rfl⟩)

theorem tdiv_mono {a b c : Int} (hc : 0 < c) (h : a ≤ b) : Int.tdiv a c ≤ Int.tdiv b c :=
  Int.tdiv_le_tdiv hc h

/-- On one piece a larger value stands no earlier. -/
theorem onLine_mono {a b : core.ruler.Stop} {v w : Int} (h1 : a.value.val < b.value.val)
    (h2 : a.percent.val ≤ b.percent.val) (h : v ≤ w) : onLine a b v ≤ onLine a b w := by
  unfold onLine
  have : (v - a.value.val) * (b.percent.val - a.percent.val) * 1000000
      ≤ (w - a.value.val) * (b.percent.val - a.percent.val) * 1000000 := by
    have := mul_le_mul_of_nonneg_right (show v - a.value.val ≤ w - a.value.val by omega)
      (show 0 ≤ b.percent.val - a.percent.val by omega)
    linarith
  have := tdiv_mono (show 0 < b.value.val - a.value.val by omega) this
  omega
theorem onLine_start (a b : core.ruler.Stop) : onLine a b a.value.val = a.percent.val * 1000000 := by
  unfold onLine; simp
theorem onLine_end {a b : core.ruler.Stop} (h : a.value.val < b.value.val) :
    onLine a b b.value.val = b.percent.val * 1000000 := by
  unfold onLine
  rw [mul_assoc, Int.mul_tdiv_cancel_left _ (by omega)]; ring

theorem contract_kit_ruler_forward : ∀ (stops : Slice core.ruler.Stop) (v w : Std.I64),
    (∀ (j : Nat) (a b : core.ruler.Stop), stops.val[j]? = some a → stops.val[j+1]? = some b →
      a.value.val < b.value.val ∧ a.percent.val ≤ b.percent.val) →
    v.val ≤ w.val → ∃ p q, core.ruler.place stops v = ok p ∧ core.ruler.place stops w = ok q ∧
      p.val ≤ q.val := by
  intro stops v w hup hvw
  obtain ⟨p, hp, hp'⟩ := (core.ruler.place.sp stops v).out
  obtain ⟨q, hq, hq'⟩ := (core.ruler.place.sp stops w).out
  refine ⟨p, q, hp, hq, ?_⟩
  rcases hp' with ⟨h1, h2⟩ | ⟨i, a, b, ⟨a1, a2, a3, a4⟩, a5⟩
  · rcases hq' with ⟨h3, h4⟩ | ⟨i, a, b, ⟨a1, a2, a3, a4⟩, a5⟩
    · omega
    · have := (List.getElem?_eq_some_iff.1 a2).1; omega
  · have la := (List.getElem?_eq_some_iff.1 a2).1
    rcases hq' with ⟨h3, h4⟩ | ⟨j, c, d, ⟨b1, b2, b3, b4⟩, b5⟩
    · omega
    have lb := (List.getElem?_eq_some_iff.1 b2).1
    have hab := hup i a b a1 a2
    have hcd := hup j c d b1 b2
    rw [a5, b5]
    rcases Nat.lt_trichotomy i j with h | h | h
    · have hb : b.value.val < w.val := b3 (i+1) b (by omega) (by omega) a2
      have hv : v.val ≤ b.value.val := by rcases a4 with h' | h' <;> omega
      -- the percents never go down from `i + 1` to `j`
      have up : ∀ (n k : Nat) (s t : core.ruler.Stop), stops.val[k]? = some s → stops.val[k+n]? = some t → s.percent.val ≤ t.percent.val := by
        intro n
        induction n with
        | zero => intro k s t h1 h2; rw [Nat.add_zero, h1] at h2; simp at h2; rw [h2]
        | succ n ih =>
          intro k s t h1 h2
          have hk := (List.getElem?_eq_some_iff.1 h2).1
          have hm := List.getElem?_eq_getElem (l := stops.val) (i := k + n) (by omega)
          have := ih k s _ h1 hm
          have := (hup (k+n) _ t hm h2).2
          omega
      have hbc : b.percent.val ≤ c.percent.val :=
        up (j - (i+1)) (i+1) b c a2 (by rw [show i + 1 + (j - (i+1)) = j by omega]; exact b1)
      have hc : c.value.val < w.val := by
        exact b3 j c (by omega) (le_refl _) b1
      have e1 := onLine_mono hab.1 hab.2 hv
      have e2 := onLine_mono hcd.1 hcd.2 (le_of_lt hc)
      rw [onLine_end hab.1] at e1
      rw [onLine_start] at e2
      omega
    · subst h
      rw [a1] at b1; rw [a2] at b2
      simp only [Option.some.injEq] at b1 b2; subst b1 b2
      exact onLine_mono hab.1 hab.2 hvw
    · exfalso
      have : d.value.val < v.val := a3 (j+1) d (by omega) (by omega) b2
      rcases b4 with h' | h' <;> omega

/-! ## Nearest -/

theorem core.ruler.Point.inside.sp (q : core.ruler.Point) :
    T False (core.ruler.Point.inside q) (fun r => 0 ≤ r.val ∧ r.val ≤ q.width.val) := by
  unfold core.ruler.Point.inside
  simp only [lift_eq, bind_ok']
  refine T.mono (core.ruler.clamp.sp _ _ _) ?_
  intro r _ hr
  have := u32_in q.width
  simp only [u32_to_i64] at hr
  have h0 : (0#i64 : Std.I64).val = 0 := rfl
  rw [h0] at hr; omega

theorem core.ruler.apart.sp (a b : Std.I128) (ha : |a.val| ≤ 2^126 - 1) (hb : |b.val| ≤ 2^126 - 1) :
    T False (core.ruler.apart a b) (fun r => r.val = |a.val - b.val|) := by
  obtain ⟨m1, m2⟩ := i128_range
  unfold core.ruler.apart
  rw [abs_le] at ha hb
  split <;> rename_i h <;> refine T.ok ?_ <;> rw [i128_ssub, m1, m2]
  · have : b.val < a.val := by simpa [IScalar.lt_equiv] using h
    rw [abs_of_pos (by omega)]; norm_num at ha hb ⊢; omega
  · have : ¬ b.val < a.val := by simpa [IScalar.lt_equiv] using h
    rw [abs_of_nonpos (by omega)]; norm_num at ha hb ⊢; omega

theorem hundred_val : core.ruler.HUNDRED.val = 100000000 := by simp [core.ruler.HUNDRED]

theorem core.ruler.Point.percent.sp (q : core.ruler.Point) :
    T False (core.ruler.Point.percent q) (fun r => |r.val| ≤ 2^118) := by
  obtain ⟨m1, m2⟩ := i128_range
  have hw := u32_in q.width
  unfold core.ruler.Point.percent
  split
  · exact T.ok (by simp)
  refine T.bind (core.ruler.Point.inside.sp q) ?_
  intro i _ hi
  simp only [lift_eq, bind_ok']
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro p _ hp
  rw [i64_to_i128, hundred_val, m1, m2] at hp
  have hp : p.val = i.val * 100000000 := by omega
  refine T.ok ?_
  obtain ⟨d1, d2⟩ := i128_cdiv p (UScalar.hcast .I128 q.width)
  cases hc : I128.checked_div p (UScalar.hcast .I128 q.width) with
  | none => simp [core.option.Option.unwrap_or]
  | some z =>
    have := (d1 z hc).2
    simp only [core.option.Option.unwrap_or]
    have h2 := abs_tdiv_le p.val (UScalar.hcast .I128 q.width).val
    have h3 : |p.val| ≤ 2^118 := by rw [abs_le]; omega
    simp only [this]
    exact le_trans h2 h3

theorem place_bound (stops : Slice core.ruler.Stop) (v : Std.I64) {r : Std.I128}
    (h : core.ruler.place stops v = ok r) : |r.val| ≤ 2^118 := by
  rcases (core.ruler.place.sp stops v).get h with ⟨_, h⟩ | ⟨j, a, b, _, h⟩
  · rw [h]; simp
  · rw [h]; exact onLine_bound a b v

/-- How far `v` stands from the point `p`. -/
def Far (stops : Slice core.ruler.Stop) (p : Int) (v : Std.I64) (far : Int) : Prop :=
  ∃ a, core.ruler.place stops v = ok a ∧ far = |a.val - p|

theorem far_is (stops : Slice core.ruler.Stop) (p : Std.I128) (hp : |p.val| ≤ 2^118) (v : Std.I64)
    {β : Type} (k : Std.I128 → Result β) (P : β → Prop)
    (h : ∀ far, Far stops p.val v far.val → T False (k far) P) :
    T False (Std.bind (core.ruler.place stops v) fun i => Std.bind (core.ruler.apart i p) k) P := by
  refine T.bind (core.ruler.place.sp stops v) ?_
  intro a ha _
  have hb := place_bound stops v ha
  refine T.bind (core.ruler.apart.sp a p (by norm_num at hb ⊢; omega) (by norm_num at hp ⊢; omega)) ?_
  intro far _ hf
  exact h far ⟨a, ha, hf⟩

theorem Far.eq {stops : Slice core.ruler.Stop} {p : Int} {v : Std.I64} {a b : Int}
    (h1 : Far stops p v a) (h2 : Far stops p v b) : a = b := by
  obtain ⟨x, h1, h3⟩ := h1; obtain ⟨y, h2, h4⟩ := h2
  rw [h1] at h2; simp only [Result.ok.injEq] at h2; subst h2; rw [h3, h4]

theorem val_eq {a b : Std.I64} (h : a.val = b.val) : a = b := IScalar.eq_of_val_eq h

theorem contract_kit_ruler_nearest : ∀ (stops : Slice core.ruler.Stop) (q : core.ruler.Point)
    (min max step : Std.I64), min.val ≤ max.val → 1 ≤ step.val →
    ∃ r p a, core.ruler.nearest stops q min max step = ok r ∧
      core.ruler.Point.percent q = ok p ∧ core.ruler.place stops r = ok a ∧
      (∃ k : Nat, r.val = min.val + k * step.val) ∧ r.val ≤ max.val ∧
      ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → v.val ≤ max.val →
        ∃ b, core.ruler.place stops v = ok b ∧ |a.val - p.val| ≤ |b.val - p.val| ∧
          (v.val < r.val → |a.val - p.val| < |b.val - p.val|) := by
  intro stops q min max step hmm hst
  obtain ⟨p, hp, hpb⟩ := (core.ruler.Point.percent.sp q).out
  obtain ⟨m1, m2⟩ := i64_range
  suffices h : T False (core.ruler.nearest stops q min max step) (fun r =>
      (∃ k : Nat, r.val = min.val + k * step.val) ∧ r.val ≤ max.val ∧ ∃ f, Far stops p.val r f ∧
      ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → v.val ≤ max.val →
        ∃ g, Far stops p.val v g ∧ f ≤ g ∧ (v.val < r.val → f < g)) by
    obtain ⟨r, h1, h2, h3, f, ⟨a, h4, h5⟩, h6⟩ := h.out
    refine ⟨r, p, a, h1, hp, h4, h2, h3, ?_⟩
    intro v k hv hv'
    obtain ⟨g, ⟨b, h7, h8⟩, h9⟩ := h6 v k hv hv'
    exact ⟨b, h7, by rw [← h5, ← h8]; exact h9⟩
  unfold core.ruler.nearest
  rw [ite_eq_right (by rw [IScalar.lt_equiv]; simp; omega)]
  simp only [bind_ok', hp]
  refine far_is stops p hpb min _ _ ?_
  intro far0 hfar0
  unfold core.ruler.nearest_loop
  -- everything up to `v` is looked at, and `best` is the best of it
  refine T.loop (fun x => (max.val - x.2.2.val).toNat)
    (fun x => (∃ n : Nat, x.2.2.val = min.val + n * step.val ∧ x.2.2.val ≤ max.val ∧
      (∃ m : Nat, m ≤ n ∧ x.1.val = min.val + m * step.val) ∧
      Far stops p.val x.1 x.2.1.val ∧
      ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → k ≤ n →
        ∃ g, Far stops p.val v g ∧ x.2.1.val ≤ g ∧ (v.val < x.1.val → x.2.1.val < g))) _ ?_ ?_
  · refine ⟨0, by simp, hmm, ⟨0, le_refl _, by simp⟩, hfar0, ?_⟩
    intro v k hv hk
    have : k = 0 := by omega
    subst this
    have : v = min := val_eq (by simpa using hv)
    subst this
    exact ⟨_, hfar0, le_refl _, fun h => absurd h (lt_irrefl _)⟩
  rintro ⟨best, bf, v⟩ ⟨n, hv, hvm, ⟨m, hmn, hb⟩, hf, hall⟩
  dsimp only at hv hvm hb hf hall ⊢
  -- when no further value fits, all are looked at
  have fin : max.val < v.val + step.val →
      Going (β := Std.I64) (fun _ : Std.I64 × Std.I128 × Std.I64 => True) (fun _ => 0) (fun r =>
      (∃ k : Nat, r.val = min.val + k * step.val) ∧ r.val ≤ max.val ∧ ∃ f, Far stops p.val r f ∧
      ∀ (v : Std.I64) (k : Nat), v.val = min.val + k * step.val → v.val ≤ max.val →
        ∃ g, Far stops p.val v g ∧ f ≤ g ∧ (v.val < r.val → f < g)) (best, bf, v) (done best) := by
    intro hlast
    refine ⟨⟨m, hb⟩, ?_, _, hf, ?_⟩
    · have : (m:Int) * step.val ≤ n * step.val :=
        mul_le_mul_of_nonneg_right (by exact_mod_cast hmn) (by omega)
      omega
    · intro w k hw hwm
      refine hall w k hw ?_
      by_contra hk
      have : ((n:Int)+1) * step.val ≤ k * step.val :=
        mul_le_mul_of_nonneg_right (by exact_mod_cast (by omega : n + 1 ≤ k)) (by omega)
      have e : ((n:Int)+1) * step.val = n * step.val + step.val := by ring
      omega
  simp only [going_done] at fin
  unfold core.ruler.nearest_loop.body
  split
  · rename_i hlt
    rw [IScalar.lt_equiv] at hlt
    simp only [lift_eq, bind_ok']
    obtain ⟨ha1, ha2⟩ := i64_cadd v step
    cases ho : I64.checked_add v step with
    | none =>
      dsimp only
      refine T.ok (fin ?_)
      have hadd := ha2 ho
      have := i64_in max; have := i64_in v
      omega
    | some next =>
      have hnx : next.val = v.val + step.val := ha1 _ ho
      dsimp only
      split
      · rename_i hle
        rw [IScalar.le_equiv] at hle
        refine far_is stops p hpb next _ _ ?_
        intro far hfar
        have hn1 : next.val = min.val + ((n+1:Nat):Int) * step.val := by
          push_cast; rw [hnx, hv]; ring
        have hmle : best.val < next.val := by
          have : (m:Int) * step.val ≤ n * step.val :=
            mul_le_mul_of_nonneg_right (by exact_mod_cast hmn) (by omega)
          omega
        split
        · rename_i hless
          rw [IScalar.lt_equiv] at hless
          refine T.ok ⟨⟨n+1, hn1, hle, ⟨n+1, le_refl _, hn1⟩, hfar, ?_⟩, ?_⟩
          · intro w k hw hk
            by_cases hk' : k ≤ n
            · obtain ⟨g, g1, g2, g3⟩ := hall w k hw hk'
              exact ⟨g, g1, by dsimp only; omega, fun _ => by dsimp only; omega⟩
            · have : k = n+1 := by omega
              subst this
              have : w = next := val_eq (by rw [hw, hn1])
              subst this
              exact ⟨_, hfar, le_refl _, fun h => absurd h (lt_irrefl _)⟩
          · dsimp only; omega
        · rename_i hless
          rw [IScalar.lt_equiv] at hless
          refine T.ok ⟨⟨n+1, hn1, hle, ⟨m, by omega, hb⟩, hf, ?_⟩, ?_⟩
          · intro w k hw hk
            by_cases hk' : k ≤ n
            · exact hall w k hw hk'
            · have : k = n+1 := by omega
              subst this
              have : w = next := val_eq (by rw [hw, hn1])
              subst this
              refine ⟨_, hfar, by dsimp only; omega, fun h => ?_⟩
              dsimp only at h; omega
          · dsimp only; omega
      · rename_i hle
        rw [IScalar.le_equiv] at hle
        exact T.ok (fin (by omega))
  · rename_i hlt
    rw [IScalar.lt_equiv] at hlt
    exact T.ok (fin (by omega))

theorem core.ruler.small.sp (n : Std.I128) (most : Std.I64) (hm : 0 ≤ most.val) :
    T False (core.ruler.small n most) (fun r => r.val = max 0 (min most.val n.val)) := by
  have hr := i64_range
  unfold core.ruler.small
  split
  · rename_i h; rw [IScalar.le_equiv] at h
    refine T.ok ?_
    have h0 : (0#i128 : Std.I128).val = 0 := rfl
    have h1 : (0#i64 : Std.I64).val = 0 := rfl
    omega
  · rename_i h; rw [IScalar.le_equiv] at h
    have h0 : (0#i128 : Std.I128).val = 0 := rfl
    simp only [lift_eq, bind_ok']
    split
    · rename_i h2; rw [ge_iff_le, IScalar.le_equiv, i64_to_i128] at h2
      refine T.ok ?_; omega
    · rename_i h2; rw [ge_iff_le, IScalar.le_equiv, i64_to_i128] at h2
      have := i64_in most
      refine T.ok ?_
      rw [i128_to_i64 n (by omega) (by omega)]; omega

theorem contract_kit_ruler_even : ∀ (q : core.ruler.Point) (min max step : Std.I64),
    min.val ≤ max.val → 1 ≤ step.val →
    -2^61 < min.val → max.val < 2^61 → step.val < 2^61 →
    ∃ r, core.ruler.even q min max step = ok r ∧ min.val ≤ r.val ∧
      2 * (r.val - max.val) ≤ step.val ∧ step.val ∣ (r.val - min.val) := by
  intro q min max step hmm hst s1 s2 s3
  obtain ⟨m1, m2⟩ := i64_range
  obtain ⟨w1, w2⟩ := i128_range
  have hw := u32_in q.width
  suffices h : T False (core.ruler.even q min max step) (fun r => min.val ≤ r.val ∧
      2 * (r.val - max.val) ≤ step.val ∧ step.val ∣ (r.val - min.val)) from h.out
  unfold core.ruler.even
  have h01 : (0#i64 : Std.I64).val = 0 := rfl
  have h02 : (2#i128 : Std.I128).val = 2 := rfl
  rw [ite_eq_right (by rw [IScalar.lt_equiv]; simp; omega)]
  simp only [bind_ok', lift_eq]
  have hspan : (core.num.I64.saturating_sub max min).val = max.val - min.val := by
    rw [i64_ssub]; omega
  split
  · refine T.ok ?_; simp; omega
  rename_i h1; rw [IScalar.le_equiv, hspan, h01] at h1
  split
  · refine T.ok ?_; simp; omega
  rename_i h2
  have hwp : (0:Int) < q.width.val := by
    have : q.width.val ≠ 0 := fun h => h2 (by apply UScalar.eq_of_val_eq; rw [h]; rfl)
    omega
  -- `d` is twice the width times the step, `u` what is divided by it
  have hdm : (q.width.val : Int) * step.val ≤ 2^32 * 2^61 :=
    mul_le_mul (by omega) (by omega) (by omega) (by norm_num)
  have hdp : (0:Int) < q.width.val * step.val := mul_pos hwp (by omega)
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro down _ hd
  rw [u32_to_i128, i64_to_i128, w1, w2] at hd
  have hd : down.val = q.width.val * step.val := by norm_num at hdm hd ⊢; omega
  refine T.bind (core.ruler.Point.inside.sp q) ?_
  intro x _ hx
  have ham : x.val * (max.val - min.val) ≤ 2^32 * 2^62 :=
    mul_le_mul (by omega) (by omega) (by omega) (by norm_num)
  have hap : 0 ≤ x.val * (max.val - min.val) := mul_nonneg hx.1 (by omega)
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro along _ ha
  rw [i64_to_i128, i64_to_i128, hspan, w1, w2] at ha
  have ha : along.val = x.val * (max.val - min.val) := by norm_num at ham ha ⊢; omega
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro tw _ ht
  rw [h02, ha, w1, w2] at ht
  have ht : tw.val = x.val * (max.val - min.val) * 2 := by norm_num at ham ht ⊢; omega
  refine T.bind (core.plain.times_wide.sp _ _) ?_
  intro d2 _ hd2
  rw [h02, hd, w1, w2] at hd2
  have hd2 : d2.val = q.width.val * step.val * 2 := by norm_num at hdm hd2 ⊢; omega
  have hu : (core.num.I128.saturating_add tw down).val
      = x.val * (max.val - min.val) * 2 + q.width.val * step.val := by
    rw [i128_sadd, ht, hd, w1, w2]; norm_num at ham hdm ⊢; omega
  obtain ⟨c1, c2⟩ := i128_cdiv (core.num.I128.saturating_add tw down) d2
  cases hc : I128.checked_div (core.num.I128.saturating_add tw down) d2 with
  | none =>
    exfalso
    rcases c2 hc with h | h
    · omega
    · omega
  | some n =>
    obtain ⟨-, hn⟩ := c1 n hc
    rw [hu, hd2, Int.tdiv_eq_ediv_of_nonneg (by omega)] at hn
    have hn0 : 0 ≤ n.val := by rw [hn]; exact Int.ediv_nonneg (by omega) (by omega)
    -- `n * step` is at most the span and half a step
    have hn1 : n.val * (q.width.val * step.val * 2)
        ≤ x.val * (max.val - min.val) * 2 + q.width.val * step.val := by
      rw [hn]; exact Int.ediv_mul_le _ (by omega)
    have hxs : x.val * (max.val - min.val) ≤ q.width.val * (max.val - min.val) :=
      mul_le_mul_of_nonneg_right hx.2 (by omega)
    have hn2 : 2 * (n.val * step.val) ≤ 2 * (max.val - min.val) + step.val := by
      have : (q.width.val : Int) * (2 * (n.val * step.val))
          ≤ q.width.val * (2 * (max.val - min.val) + step.val) := by nlinarith
      exact le_of_mul_le_mul_left this hwp
    have hn3 : n.val ≤ n.val * step.val := by nlinarith
    dsimp only
    refine T.bind (core.ruler.small.sp n _ (by rw [i64_max_val]; omega)) ?_
    intro steps _ hs
    rw [i64_max_val, m2] at hs
    have hs : steps.val = n.val := by omega
    refine T.bind (core.plain.times.sp _ _) ?_
    intro r7 _ h7
    rw [hs, m1, m2] at h7
    have hns0 : 0 ≤ n.val * step.val := mul_nonneg hn0 (by omega)
    have h7 : r7.val = n.val * step.val := by omega
    refine T.ok ?_
    have hr : (core.num.I64.saturating_add min r7).val = min.val + n.val * step.val := by
      rw [i64_sadd, h7, m1, m2]; omega
    rw [hr]
    exact ⟨by omega, by omega, ⟨n.val, by ring⟩⟩

/-! ## Rank -/

theorem core.text.joined.sp (text : alloc.vec.Vec Std.U32) (more : Slice Std.U32) :
    T True (core.text.joined text more) (fun r => r.val = text.val ++ more.val) := by
  unfold core.text.joined core.text.joined_loop
  have hl := slice_len_le more
  refine T.loop (fun x => more.val.length - x.2.val)
    (fun x => x.2.val ≤ more.val.length ∧ x.1.val = text.val ++ more.val.take x.2.val) _ (by simp) ?_
  rintro ⟨out, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  unfold core.text.joined_loop.body
  simp only [slice_get, bind_ok', lift_eq]
  split
  · rename_i hi; rw [lt_len] at hi
    rw [List.getElem?_eq_getElem hi]
    dsimp only
    refine T.bind (push_sp _ _) ?_
    intro w _ hw
    refine T.ok ?_
    simp only [going_cont, next_place hi hl]
    refine ⟨⟨by omega, ?_⟩, by omega⟩
    rw [hw, h2, List.append_assoc, List.take_append_getElem hi]
  · rename_i hi; rw [lt_len] at hi
    refine T.ok ?_
    simp only [going_done]
    rw [h2, show i.val = more.val.length by omega, List.take_length]

theorem core.find.whole_search.sp (words : Slice (alloc.vec.Vec Std.U32)) :
    T True (core.find.whole_search words) (fun _ => True) := by
  unfold core.find.whole_search core.find.whole_search_loop
  have hl := slice_len_le words
  refine T.loop (fun x => words.val.length - x.2.val) (fun x => x.2.val ≤ words.val.length) _ (by simp) ?_
  rintro ⟨out, i⟩ h1
  dsimp only at h1 ⊢
  unfold core.find.whole_search_loop.body
  simp only [slice_get, bind_ok', lift_eq]
  split
  · rename_i hi; rw [lt_len] at hi
    have hn := next_place hi hl
    sp
    all_goals (simp only [going_cont, hn]; omega)
  · exact T.ok (by trivial)

theorem core.text.index_of.sp (a b : Slice Std.U32) :
    T False (core.text.index_of a b) (fun r => r = none ↔ ¬ b.val <:+: a.val) := Or.inl (index_of_ok a b)

theorem core.plain.is_small_letter.sp (c : Std.U32) :
    T False (core.plain.is_small_letter c) (fun _ => True) := by
  unfold core.plain.is_small_letter; sp <;> trivial
theorem core.plain.digit.sp (c : Std.U32) : T False (core.plain.digit c) (fun _ => True) := by
  unfold core.plain.digit; sp <;> trivial
theorem core.find.in_word.sp (c : Std.U32) : T False (core.find.in_word c) (fun _ => True) := by
  unfold core.find.in_word; sp <;> trivial
theorem core.find.score.sp (n w v : Slice Std.U32) :
    T False (core.find.score n w v) (fun _ => True) := by
  unfold core.find.score; sp <;> trivial
theorem core.find.rank_of.sp (r : core.find.Row) (w v : Slice Std.U32) :
    T False (core.find.rank_of r w v) (fun _ => True) := by
  unfold core.find.rank_of; sp <;> trivial
theorem core.find.rank_in.sp (r : core.find.Row) (w : Slice Std.U32) (v : Slice (alloc.vec.Vec Std.U32)) :
    T False (core.find.rank_in r w v) (fun _ => True) := by
  unfold core.find.rank_in; sp <;> trivial

/-- The rank of a row and its place in the panel's order. -/
noncomputable def rankOf (whole : alloc.vec.Vec Std.U32) (words : Slice (alloc.vec.Vec Std.U32))
    (r : core.find.Row) : Std.U32 × Std.Usize :=
  ((core.find.rank_in.sp r whole.slice words).out.choose, r.place)
theorem rankOf_ok (whole : alloc.vec.Vec Std.U32) (words : Slice (alloc.vec.Vec Std.U32))
    (r : core.find.Row) : core.find.rank_in r whole.slice words = ok (rankOf whole words r).1 :=
  (core.find.rank_in.sp r whole.slice words).out.choose_spec.1

theorem core.find.ranks_of.sp (rows : Slice core.find.Row) (words : Slice (alloc.vec.Vec Std.U32)) :
    T True (core.find.ranks_of rows words) (fun rs => ∃ whole,
      core.find.whole_search words = ok whole ∧ rs.val = rows.val.map (rankOf whole words)) := by
  unfold core.find.ranks_of
  refine T.bind (core.find.whole_search.sp words) ?_
  intro whole hw _
  refine T.mono (Q := fun rs => rs.val = rows.val.map (rankOf whole words)) ?_ (fun r _ h => ⟨whole, hw, h⟩)
  unfold core.find.ranks_of_loop
  have hl := slice_len_le rows
  refine T.loop (fun x => rows.val.length - x.2.val)
    (fun x => x.2.val ≤ rows.val.length ∧ x.1.val = (rows.val.take x.2.val).map (rankOf whole words)) _ (by simp) ?_
  rintro ⟨out, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  unfold core.find.ranks_of_loop.body
  simp only [slice_get, bind_ok', lift_eq, vec_deref]
  split
  · rename_i hi; rw [lt_len] at hi
    rw [List.getElem?_eq_getElem hi]
    dsimp only
    rw [rankOf_ok, bind_ok']
    refine T.bind (push_sp _ _) ?_
    intro w _ hw
    refine T.ok ?_
    simp only [going_cont, next_place hi hl]
    refine ⟨⟨by omega, ?_⟩, by omega⟩
    rw [hw, h2, ← List.take_append_getElem hi, List.map_append]; rfl
  · rename_i hi; rw [lt_len] at hi
    refine T.ok ?_
    simp only [going_done]
    rw [h2, show i.val = rows.val.length by omega, List.take_length]

/-- `a` may stand before `b`. -/
def Before (a b : Std.U32 × Std.Usize) : Prop :=
  a.1.val < b.1.val ∨ (a.1.val = b.1.val ∧ a.2.val ≤ b.2.val)
theorem Before.trans {a b c} (h1 : Before a b) (h2 : Before b c) : Before a c := by
  unfold Before at *; omega
theorem Before.total {a b} (h1 : ¬ Before a b) : Before b a := by
  unfold Before at *; omega

theorem after_eq (a b : Std.U32 × Std.Usize) :
    T False (core.find.after a b) (fun r => r = true ↔ ¬ Before a b) := by
  obtain ⟨a1, a2⟩ := a; obtain ⟨b1, b2⟩ := b
  unfold core.find.after Before
  change T False (if a1 > b1 then ok true else if a1 = b1 then ok (decide (a2 > b2)) else ok false) _
  split
  · rename_i h; exact T.ok (by simp; scalar_tac)
  · split
    · rename_i h1 h2; subst h2; exact T.ok (by simp)
    · rename_i h1 h2
      have : a1.val ≠ b1.val := fun h => h2 (UScalar.eq_of_val_eq h)
      exact T.ok (by simp; scalar_tac)

theorem swap_ok {α : Type} (s : Slice α) (i j : Std.Usize) (x y : α)
    (hi : s.val[i.val]? = some x) (hj : s.val[j.val]? = some y) :
    ∃ s', core.slice.Slice.swap s i j = ok s' ∧ s'.val = (s.val.set i.val y).set j.val x := by
  haveI : Inhabited α := ⟨x⟩
  have li := (List.getElem?_eq_some_iff.1 hi).1
  have lj := (List.getElem?_eq_some_iff.1 hj).1
  unfold core.slice.Slice.swap
  obtain ⟨a, h1, h2⟩ := ok_of_spec (Slice.index_usize_spec s i (by scalar_tac))
  obtain ⟨b, h3, h4⟩ := ok_of_spec (Slice.index_usize_spec s j (by scalar_tac))
  obtain ⟨t, h5, h6⟩ := ok_of_spec (Slice.update_spec s i b (by scalar_tac))
  obtain ⟨u, h7, h8⟩ := ok_of_spec (Slice.update_spec t j a (by simp [h6]; scalar_tac))
  have ea : a = x := by rw [List.getElem?_eq_getElem li] at hi; simp at hi; simp_all
  have eb : b = y := by rw [List.getElem?_eq_getElem lj] at hj; simp at hj; simp_all
  subst ea eb
  refine ⟨u, ?_, ?_⟩
  · simp only [h1, h3, h5, h7, Bind.bind, bind_ok']
  · rw [h8, h6]; simp

theorem swap_perm {α : Type} (l : List α) (i j : Nat) (x y : α)
    (hi : l[i]? = some x) (hj : l[j]? = some y) : ((l.set i y).set j x).Perm l := by
  have li := (List.getElem?_eq_some_iff.1 hi).1
  have lj := (List.getElem?_eq_some_iff.1 hj).1
  have ei := (List.getElem?_eq_some_iff.1 hi).2
  have ej := (List.getElem?_eq_some_iff.1 hj).2
  rw [← ei, ← ej]
  exact List.set_set_perm li lj

/-- In order up to `n`, but for what is at `i`, which comes before all behind it. -/
def Sorted' (l : List (Std.U32 × Std.Usize)) (n i : Nat) : Prop :=
  ∀ a b x y, a < b → b < n → b ≠ i → l[a]? = some x → l[b]? = some y → Before x y
def SortedTo (l : List (Std.U32 × Std.Usize)) (n : Nat) : Prop :=
  ∀ a b x y, a < b → b < n → l[a]? = some x → l[b]? = some y → Before x y

theorem core.find.move_up.sp (rows : Slice core.find.Row) (ranks : Slice (Std.U32 × Std.Usize))
    (n : Std.Usize) (f : core.find.Row → Std.U32 × Std.Usize) (hr : ranks.val = rows.val.map f)
    (hn : n.val < rows.val.length) (hs : SortedTo ranks.val n.val) :
    T False (core.find.move_up rows ranks n) (fun r => r.2.val = r.1.val.map f ∧
      r.1.val.Perm rows.val ∧ SortedTo r.2.val (n.val + 1)) := by
  unfold core.find.move_up core.find.move_up_loop
  refine T.loop (fun x => x.2.2.val) (fun x => x.2.1.val = x.1.val.map f ∧ x.1.val.Perm rows.val ∧
    x.2.2.val ≤ n.val ∧ Sorted' x.2.1.val (n.val + 1) x.2.2.val) _ ?_ ?_
  · refine ⟨hr, List.Perm.refl _, le_refl _, ?_⟩
    intro a b x y h1 h2 h3; exact hs a b x y h1 (by dsimp only at h3; omega)
  rintro ⟨rs, ks, i⟩ ⟨h1, h2, h3, h4⟩
  dsimp only at h1 h2 h3 h4 ⊢
  have hlen : rs.val.length = rows.val.length := h2.length_eq
  have hlk : ks.val.length = rs.val.length := by rw [h1]; simp
  have fin0 : i.val = 0 → SortedTo ks.val (n.val + 1) := by
    intro hi a b x y h5 h6; exact h4 a b x y h5 h6 (by omega)
  unfold core.find.move_up_loop.body
  split
  swap
  · rename_i h; exact T.ok ⟨h1, h2, fin0 (by scalar_tac)⟩
  rename_i hi
  have hi : 0 < i.val := by scalar_tac
  rw [ite_eq_left (by rw [lt_len]; omega), ite_eq_left (by rw [lt_len]; omega)]
  have hi1 : (core.num.Usize.saturating_sub i 1#usize).val = i.val - 1 := by simp
  have ea := List.getElem?_eq_getElem (l := ks.val) (i := i.val - 1) (by omega)
  have eb := List.getElem?_eq_getElem (l := ks.val) (i := i.val) (by omega)
  have era := List.getElem?_eq_getElem (l := rs.val) (i := i.val - 1) (by omega)
  have erb := List.getElem?_eq_getElem (l := rs.val) (i := i.val) (by omega)
  generalize ks.val[i.val - 1]'(by omega) = p at ea
  generalize ks.val[i.val]'(by omega) = q at eb
  generalize rs.val[i.val - 1]'(by omega) = p' at era
  generalize rs.val[i.val]'(by omega) = q' at erb
  have hp : p = f p' := by
    rw [h1, List.getElem?_map, era] at ea; simpa using ea.symm
  have hq : q = f q' := by
    rw [h1, List.getElem?_map, erb] at eb; simpa using eb.symm
  unfold core.find.out_of_order
  simp only [lift_eq, bind_ok', at_eq, hi1, ea, eb]
  refine T.bind (after_eq p q) ?_
  intro b _ hb
  split
  · rename_i hbt
    have hpq : ¬ Before p q := hb.1 hbt
    obtain ⟨rs', e1, e2⟩ := swap_ok rs i (core.num.Usize.saturating_sub i 1#usize) q' p' erb (by rw [hi1]; exact era)
    obtain ⟨ks', e3, e4⟩ := swap_ok ks i (core.num.Usize.saturating_sub i 1#usize) q p eb (by rw [hi1]; exact ea)
    rw [e1, bind_ok', e3, bind_ok']
    rw [hi1] at e2 e4
    refine T.ok ⟨⟨?_, ?_, ?_, ?_⟩, ?_⟩
    · dsimp only; rw [e4, e2, h1, hp, hq]; simp [List.map_set]
    · dsimp only; rw [e2]; exact (swap_perm rs.val i.val (i.val-1) q' p' erb era).trans h2
    · dsimp only; rw [hi1]; omega
    · dsimp only; rw [hi1, e4]
      intro a b x y g1 g2 g3 g4 g5
      have at' : ∀ c z, ((ks.val.set i.val p).set (i.val-1) q)[c]? = some z →
          (c = i.val - 1 ∧ z = q) ∨ (c = i.val ∧ z = p) ∨ (c ≠ i.val ∧ c ≠ i.val - 1 ∧ ks.val[c]? = some z) := by
        intro c z hz
        rw [List.getElem?_set] at hz
        split at hz
        · split at hz
          · simp at hz; left; exact ⟨by omega, hz.symm⟩
          · simp at hz
        · rw [List.getElem?_set] at hz
          split at hz
          · split at hz
            · simp at hz; right; left; exact ⟨by omega, hz.symm⟩
            · simp at hz
          · right; right; exact ⟨by omega, by omega, hz⟩
      rcases at' a x g4 with ⟨u1, u2⟩ | ⟨u1, u2⟩ | ⟨u1, u2, u3⟩ <;>
      rcases at' b y g5 with ⟨v1, v2⟩ | ⟨v1, v2⟩ | ⟨v1, v2, v3⟩
      · omega
      · rw [u2, v2]; exact Before.total hpq
      · rw [u2]; exact h4 i.val b q y (by omega) g2 v1 eb v3
      · omega
      · omega
      · rw [u2]; exact h4 (i.val-1) b p y (by omega) g2 v1 ea v3
      · omega
      · rw [v2]; exact h4 a (i.val-1) x p (by omega) (by omega) (by omega) u3 ea
      · exact h4 a b x y g1 g2 v1 u3 v3
    · dsimp only; rw [hi1]; omega
  · rename_i hbt
    have hpq : Before p q := by by_contra h; exact hbt (hb.2 h)
    refine T.ok ⟨h1, h2, ?_⟩
    intro a b x y g1 g2 g4 g5
    dsimp only at g4 g5
    by_cases hbi : b = i.val
    · subst hbi
      rw [eb] at g5; simp only [Option.some.injEq] at g5; subst g5
      by_cases hai : a = i.val - 1
      · subst hai; rw [ea] at g4; simp only [Option.some.injEq] at g4; subst g4; exact hpq
      · exact (h4 a (i.val-1) x p (by omega) (by omega) (by omega) g4 ea).trans hpq
    · exact h4 a b x y g1 g2 hbi g4 g5

theorem core.find.rank.sp (rows : Slice core.find.Row) (words : Slice (alloc.vec.Vec Std.U32)) :
    T True (core.find.rank rows words) (fun r => r.val.Perm rows.val ∧ ∃ whole,
      core.find.whole_search words = ok whole ∧
      r.val.Pairwise (fun a b => Before (rankOf whole words a) (rankOf whole words b))) := by
  unfold core.find.rank
  refine T.bind (core.find.ranks_of.sp rows words) ?_
  rintro ks _ ⟨whole, hw, hk⟩
  refine T.of ?_
  unfold core.find.rank_loop
  have hl := slice_len_le rows
  refine T.loop (fun x => rows.val.length - x.2.2.val) (fun x => x.2.1.val = x.1.val.map (rankOf whole words) ∧
    x.1.val.Perm rows.val ∧ x.2.2.val ≤ rows.val.length ∧ SortedTo x.2.1.val x.2.2.val) _ ?_ ?_
  · exact ⟨hk, List.Perm.refl _, by simp, fun a b x y _ h => by simp at h⟩
  rintro ⟨rs, ks, i⟩ ⟨h1, h2, h3, h4⟩
  dsimp only at h1 h2 h3 h4 ⊢
  have hlen : rs.val.length = rows.val.length := h2.length_eq
  unfold core.find.rank_loop.body
  dsimp only
  split
  · rename_i hi; rw [lt_len] at hi
    simp only [vec_deref_mut, lift_eq, bind_ok', uncurry_pair]
    refine T.bind (core.find.move_up.sp rs ks.slice i (rankOf whole words) h1 hi h4) ?_
    rintro ⟨rs', ks'⟩ _ ⟨g1, g2, g3⟩
    simp only [uncurry_pair]
    refine T.ok ?_
    simp only [going_cont, next_place (hlen ▸ hi) hl]
    exact ⟨⟨g1, g2.trans h2, by omega, g3⟩, by omega⟩
  · rename_i hi; rw [lt_len] at hi
    refine T.ok ⟨h2, whole, hw, ?_⟩
    rw [List.pairwise_iff_getElem]
    intro a b ha hb hab
    refine h4 a b _ _ hab (by omega) ?_ ?_ <;> rw [h1, List.getElem?_map, List.getElem?_eq_getElem] <;> rfl

theorem contract_kit_find_rank : ∀ (rows : Slice core.find.Row)
    (words : Slice (alloc.vec.Vec Std.U32)),
    core.find.rank rows words = fail maximumSizeExceeded ∨
    ∃ rows' whole, core.find.rank rows words = ok rows' ∧
      core.find.whole_search words = ok whole ∧ rows'.val.Perm rows.val ∧
      rows'.val.Pairwise (fun a b => ∃ x y : Std.U32,
        core.find.rank_in a (alloc.vec.Vec.deref whole) words = ok x ∧
        core.find.rank_in b (alloc.vec.Vec.deref whole) words = ok y ∧
        (x.val < y.val ∨ (x.val = y.val ∧ a.place.val ≤ b.place.val))) := by
  intro rows words
  rcases core.find.rank.sp rows words with ⟨r, h1, h2, whole, h3, h4⟩ | ⟨_, h⟩
  · right
    refine ⟨r, whole, h1, h3, h2, h4.imp ?_⟩
    intro a b h
    exact ⟨_, _, by rw [vec_deref]; exact rankOf_ok whole words a, by rw [vec_deref]; exact rankOf_ok whole words b, h⟩
  · exact Or.inl h

/-! ## Fit -/

theorem core.text.copy.sp (a : Slice Std.U32) : T False (core.text.copy a) (fun r => r.slice = a) :=
  Or.inl ⟨⟨a⟩, copy_eq ⟨a⟩, rfl⟩
theorem core.text.part.sp (a : Slice Std.U32) (i j : Std.Usize) :
    T False (core.text.part a i j) (fun r => r.val = a.val.extract i.val j.val) := Or.inl (part_ok a i j)
theorem core.text.stands_at.sp (a b : Slice Std.U32) (i : Std.Usize) :
    T False (core.text.stands_at a b i) (fun _ => True) := by rw [stands_at_eq]; exact T.ok trivial
theorem core.text.is_space.sp (c : Std.U32) : T False (core.text.is_space c) (fun _ => True) := by
  unfold core.text.is_space; sp <;> trivial

theorem core.fit.sentence.sp (parts : Slice core.fit.Part) (count : Std.Usize) :
    T True (core.fit.sentence parts count) (fun _ => True) := by
  unfold core.fit.sentence core.fit.sentence_loop
  have hl := slice_len_le parts
  refine T.loop (fun x => parts.val.length - x.2.val) (fun x => x.2.val ≤ parts.val.length) _ (by simp) ?_
  rintro ⟨out, i⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.sentence_loop.body
  simp only [slice_get, bind_ok', lift_eq]
  split
  · split
    · rename_i hi; rw [lt_len] at hi
      have hn := next_place hi hl
      sp
      all_goals (simp only [going_cont, hn]; omega)
    · exact T.ok (by simp)
  · exact T.ok (by simp)

theorem sizes_len : (Array.to_slice core.fit.SIZES).val.length = 6 := by
  simp [core.fit.SIZES, Array.make]
theorem sizes_max : (6 : Nat) ≤ Usize.max := by scalar_tac

/-- The list keeps its first entry. -/
theorem first_kept {α : Type} {l : List α} {w x : α} (h : l[0]? = some w) : (l ++ [x])[0]? = some w := by
  cases l with
  | nil => simp at h
  | cons a l => simpa using h

theorem core.fit.in_sizes.sp (out : alloc.vec.Vec core.fit.Way) (text : alloc.vec.Vec Std.U32)
    (i : Std.Usize) (tight : Bool) :
    T True (core.fit.in_sizes out text i tight) (fun r =>
      (∀ w, out.val[0]? = some w → r.val[0]? = some w) ∧
      (out.val = [] → i.val = 0 → r.val[0]? = some { text := text, size := ⟨130#u32, 100#u32⟩, tight := tight })) := by
  unfold core.fit.in_sizes core.fit.in_sizes_loop
  refine T.loop (fun x => 6 - x.2.val) (fun x =>
      (∀ w, out.val[0]? = some w → x.1.val[0]? = some w) ∧
      (out.val = [] → i.val = 0 → (x.2.val = 0 ∧ x.1.val = []) ∨
        x.1.val[0]? = some { text := text, size := ⟨130#u32, 100#u32⟩, tight := tight })) _ ?_ ?_
  · exact ⟨fun w h => h, fun h1 h2 => Or.inl ⟨h2, h1⟩⟩
  rintro ⟨o, j⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  unfold core.fit.in_sizes_loop.body
  simp only [slice_get, bind_ok', lift_eq, vec_deref]
  split
  · rename_i hi; rw [lt_len, sizes_len] at hi
    have hn := next_place hi sizes_max
    rw [List.getElem?_eq_getElem (by rw [sizes_len]; exact hi)]
    dsimp only
    rw [copy_eq, bind_ok']
    refine T.bind (push_sp _ _) ?_
    intro w _ hw
    refine T.ok ?_
    simp only [going_cont, hn]
    refine ⟨⟨fun w' h => ?_, fun g1 g2 => Or.inr ?_⟩, by omega⟩
    · rw [hw]; exact first_kept (h1 w' h)
    · rw [hw]
      rcases h2 g1 g2 with ⟨g3, g4⟩ | g3
      · have hj : j = 0#usize := UScalar.eq_of_val_eq (by simpa using g3)
        subst hj
        rw [g4]; simp [core.fit.SIZES, Array.make]
      · exact first_kept g3
  · rename_i hi; rw [lt_len, sizes_len] at hi
    refine T.ok ⟨h1, fun g1 g2 => ?_⟩
    rcases h2 g1 g2 with ⟨g3, _⟩ | g3
    · omega
    · exact g3

theorem core.fit.trimmed.sp (text : alloc.vec.Vec Std.U32) :
    T False (core.fit.trimmed text) (fun _ => True) := by
  unfold core.fit.trimmed core.fit.trimmed_loop
  refine T.loop (fun x => x.val) (fun _ => True) _ trivial ?_
  intro n _
  unfold core.fit.trimmed_loop.body
  split
  · rename_i hn
    sp <;> simp <;> scalar_tac
  · exact T.ok (by simp)

theorem core.fit.begun.sp (text : alloc.vec.Vec Std.U32) :
    T False (core.fit.begun text) (fun _ => True) := by
  unfold core.fit.begun core.fit.begun_loop
  have hl := vec_len_le text
  refine T.loop (fun x => text.val.length - x.val) (fun _ => True) _ trivial ?_
  intro n _
  unfold core.fit.begun_loop.body
  dsimp only
  split
  · rename_i hi; rw [lt_vlen] at hi
    have hn := next_place hi hl
    sp <;> first | trivial | (refine ⟨trivial, ?_⟩; dsimp only; omega)
  · exact T.ok (by simp)

theorem core.fit.shorter_names_loop0_loop0.sp (out : alloc.vec.Vec core.fit.Way)
    (n before after : alloc.vec.Vec Std.U32) (size : core.fit.Size) (least k : Std.Usize) :
    T True (core.fit.shorter_names_loop0_loop0 out n before after size least k)
      (fun r => ∀ w, out.val[0]? = some w → r.val[0]? = some w) := by
  unfold core.fit.shorter_names_loop0_loop0
  refine T.loop (fun x => x.2.val) (fun x => ∀ w, out.val[0]? = some w → x.1.val[0]? = some w) _
    (fun _ h => h) ?_
  rintro ⟨o, j⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.shorter_names_loop0_loop0.body
  split
  · sp
    rename_i w _ hw
    simp only [going_cont]
    refine ⟨fun w' h => by rw [hw]; exact first_kept (h1 w' h), ?_⟩
    scalar_tac
  · exact T.ok h1

theorem core.fit.shorter_names.sp (out : alloc.vec.Vec core.fit.Way)
    (text n : alloc.vec.Vec Std.U32) (k : Std.Usize) :
    T True (core.fit.shorter_names out text n k)
      (fun r => ∀ w, out.val[0]? = some w → r.val[0]? = some w) := by
  unfold core.fit.shorter_names
  dsimp only
  refine T.bind (T.of (core.text.part.sp _ _ _)) ?_
  intro before _ _
  simp only [lift_eq, bind_ok']
  refine T.bind (T.of (core.text.part.sp _ _ _)) ?_
  intro after _ _
  unfold core.fit.shorter_names_loop0
  refine T.loop (fun x => 6 - x.2.val) (fun x => ∀ w, out.val[0]? = some w → x.1.val[0]? = some w) _
    (fun _ h => h) ?_
  rintro ⟨o, j⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.shorter_names_loop0.body
  simp only [slice_get, bind_ok', lift_eq]
  split
  · rename_i hi; rw [lt_len, sizes_len] at hi
    have hn := next_place hi sizes_max
    sp
    · simp only [going_cont, hn]; exact ⟨h1, by omega⟩
    · rename_i h2; simp only [going_cont, hn]; exact ⟨fun w h => h2 w (h1 w h), by omega⟩
    · rename_i h2; simp only [going_cont, hn]; exact ⟨fun w h => h2 w (h1 w h), by omega⟩
  · exact T.ok h1

theorem core.fit.percent_up.sp (a b : Std.Usize) : T False (core.fit.percent_up a b) (fun _ => True) := by
  unfold core.fit.percent_up; sp <;> trivial

theorem core.fit.cut_in_the_middle.sp (out : alloc.vec.Vec core.fit.Way) (text : alloc.vec.Vec Std.U32) :
    T True (core.fit.cut_in_the_middle out text)
      (fun r => ∀ w, out.val[0]? = some w → r.val[0]? = some w) := by
  unfold core.fit.cut_in_the_middle
  simp only [slice_get, bind_ok', lift_eq]
  split
  · exact T.ok (fun _ h => h)
  unfold core.fit.cut_in_the_middle_loop
  refine T.loop (fun x => x.2.val) (fun x => ∀ w, out.val[0]? = some w → x.1.val[0]? = some w) _
    (fun _ h => h) ?_
  rintro ⟨o, j⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.cut_in_the_middle_loop.body
  split
  · sp
    rename_i w _ hw
    simp only [going_cont]
    refine ⟨fun w' h => by rw [hw]; exact first_kept (h1 w' h), ?_⟩
    scalar_tac
  · exact T.ok h1

theorem core.fit.find.sp (text n : alloc.vec.Vec Std.U32) :
    T False (core.fit.find text n) (fun _ => True) := by
  unfold core.fit.find
  refine T.bind (alloc.vec.Vec.is_empty.sp n) ?_
  intro b _ _
  split
  · exact T.ok trivial
  unfold core.fit.find_loop
  have hl := vec_len_le text
  refine T.loop (fun x => text.val.length - x.val) (fun _ => True) _ trivial ?_
  intro j _
  unfold core.fit.find_loop.body
  dsimp only
  split
  · rename_i hi; rw [lt_vlen] at hi
    have hn := next_place hi hl
    sp <;> first | trivial | (refine ⟨trivial, ?_⟩; dsimp only; omega)
  · exact T.ok (by simp)

theorem core.fit.least_parts.sp (parts : Slice core.fit.Part) (n all : alloc.vec.Vec Std.U32) :
    T False (core.fit.least_parts parts n all) (fun _ => True) := by
  unfold core.fit.least_parts; sp <;> trivial
theorem core.fit.may_go.sp (parts : Slice core.fit.Part) (n : Std.Usize) :
    T False (core.fit.may_go parts n) (fun _ => True) := by
  unfold core.fit.may_go; sp <;> trivial
theorem core.fit.last_text.sp (ways : Slice core.fit.Way) :
    T False (core.fit.last_text ways) (fun _ => True) := by
  unfold core.fit.last_text; sp <;> trivial

theorem core.fit.ways_loop0.sp (parts : Slice core.fit.Part) (out : alloc.vec.Vec core.fit.Way)
    (count keep : Std.Usize) : T True (core.fit.ways_loop0 parts out count keep)
      (fun r => ∀ w, out.val[0]? = some w → r.1.val[0]? = some w) := by
  unfold core.fit.ways_loop0
  refine T.loop (fun x => x.2.val) (fun x => ∀ w, out.val[0]? = some w → x.1.val[0]? = some w) _
    (fun _ h => h) ?_
  rintro ⟨o, j⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.ways_loop0.body
  split
  · sp
    rename_i h2
    simp only [going_cont]
    exact ⟨fun w' h => h2.1 w' (h1 w' h), by scalar_tac⟩
  · exact T.ok h1

theorem core.fit.ways_loop1.sp (parts : Slice core.fit.Part) (n : alloc.vec.Vec Std.U32)
    (out : alloc.vec.Vec core.fit.Way) (count : Std.Usize) (again : Std.U32) :
    T True (core.fit.ways_loop1 parts n out count again)
      (fun r => ∀ w, out.val[0]? = some w → r.val[0]? = some w) := by
  unfold core.fit.ways_loop1
  refine T.loop (fun x => x.2.2.val) (fun x => ∀ w, out.val[0]? = some w → x.1.val[0]? = some w) _
    (fun _ h => h) ?_
  rintro ⟨o, c, j⟩ h1
  dsimp only at h1 ⊢
  unfold core.fit.ways_loop1.body
  split
  · rename_i hj
    have h0 : (0#u32 : Std.U32).val = 0 := rfl
    have h1' : (core.num.U32.saturating_sub j 1#u32).val < j.val := by scalar_tac
    have h2' : (0#u32 : Std.U32).val < j.val := by scalar_tac
    sp <;> simp only [going_cont]
    · exact ⟨h1, h2'⟩
    · exact ⟨h1, h2'⟩
    · rename_i h2 _ _ _ _ _ _ h3
      exact ⟨fun w h => h3.1 w (h2 w (h1 w h)), h1'⟩
    · rename_i h2 _; exact ⟨fun w h => h2 w (h1 w h), h2'⟩
  · exact T.ok h1

theorem contract_kit_fit_ways : ∀ (parts : Slice core.fit.Part) (longest : alloc.vec.Vec Std.U32),
    core.fit.ways parts longest = fail maximumSizeExceeded ∨
    ∃ ways whole, core.fit.ways parts longest = ok ways ∧
      core.fit.sentence parts (Slice.len parts) = ok whole ∧
      ways.val[0]? = some (core.fit.Way.mk whole (core.fit.Size.mk 130#u32 100#u32) false) := by
  intro parts n
  suffices h : T True (core.fit.ways parts n) (fun ways => ∃ whole,
      core.fit.sentence parts (Slice.len parts) = ok whole ∧
      ways.val[0]? = some { text := whole, size := ⟨130#u32, 100#u32⟩, tight := false }) by
    rcases h with ⟨w, h1, whole, h2, h3⟩ | ⟨_, h⟩
    · exact Or.inr ⟨w, whole, h1, h2, h3⟩
    · exact Or.inl h
  unfold core.fit.ways
  dsimp only
  refine T.bind (core.fit.sentence.sp _ _) ?_
  intro all hall _
  suffices h : ∀ (w : core.fit.Way), w = { text := all, size := ⟨130#u32, 100#u32⟩, tight := false } →
      T True _ (fun ways : alloc.vec.Vec core.fit.Way => ways.val[0]? = some w) from
    T.mono (h _ rfl) (fun r _ h => ⟨all, hall, h⟩)
  intro w hw
  refine T.bind (core.fit.in_sizes.sp _ _ _ _) ?_
  intro out _ ho
  have ho : out.val[0]? = some w := by rw [hw]; exact ho.2 (by simp) (by simp)
  refine T.bind (core.fit.in_sizes.sp _ _ _ _) ?_
  intro out1 _ ho1
  have ho := ho1.1 w ho; clear ho1
  refine T.bind (T.of (core.fit.least_parts.sp _ _ _)) ?_
  intro keep _ _
  refine T.bind (core.fit.ways_loop0.sp _ _ _ _) ?_
  rintro ⟨out2, count⟩ _ h2
  have ho := h2 w ho; clear h2
  simp only [uncurry_pair]
  refine T.bind (T.of (core.fit.may_go.sp _ _)) ?_
  intro b _ _
  refine T.bind (Q := fun r => r.1.val[0]? = some w) ?_ ?_
  · split
    · sp; rename_i h; exact h.1 w ho
    · exact T.ok ho
  rintro ⟨out3, count'⟩ _ h3
  simp only [uncurry_pair]
  refine T.bind (core.fit.ways_loop1.sp _ _ _ _ _) ?_
  intro out4 _ h4
  refine T.bind (T.of (core.fit.last_text.sp _)) ?_
  intro left _ _
  refine T.mono (core.fit.cut_in_the_middle.sp _ _) ?_
  intro r _ h5
  exact h5 w (h4 w h3)

/-! ## Stack -/

/-! ### The stack of things to do -/

/-- What is left to do, first things first. -/
def todos (t : core.engine.stack.Todo) : List core.engine.Then :=
  (t.slots.val.take t.count.val).reverse
/-- The count never points behind the list. -/
def TodoOk (t : core.engine.stack.Todo) : Prop := t.count.val ≤ t.slots.val.length

theorem todo_new : ∃ t, core.engine.stack.Todo.new = ok t ∧ TodoOk t ∧ todos t = [] :=
  ⟨_, rfl, by simp [TodoOk], by simp [todos]⟩

theorem core.engine.stack.Todo.push.sp (t : core.engine.stack.Todo) (x : core.engine.Then)
    (h : TodoOk t) :
    T True (core.engine.stack.Todo.push t x) (fun t' => TodoOk t' ∧ todos t' = x :: todos t) := by
  unfold core.engine.stack.Todo.push
  dsimp only
  unfold TodoOk at h
  have hl := vec_len_le t.slots
  by_cases hc : t.count.val < t.slots.val.length
  · rw [ite_eq_left ((lt_vlen _ _).2 hc)]
    have hg : t.slots.val[t.count.val]? = some t.slots.val[t.count.val] := by simp [hc]
    simp only [vec_deref_mut, slice_get_mut, vec_slice_val, hg, bind_ok', lift_eq, uncurry_pair]
    refine T.ok ⟨?_, ?_⟩
    · unfold TodoOk; rw [next_place hc hl]; simp; omega
    · unfold todos; rw [next_place hc hl]
      simp only [vec_mk_val, slice_set_some, vec_slice_val]
      rw [List.take_succ_eq_append_getElem (by simpa using hc), List.take_set_of_le (le_refl _)]
      simp
  · rw [ite_eq_right (by rw [lt_vlen]; exact hc)]
    refine T.bind (Q := fun w => w.val = t.slots.val ++ [x]) (push_sp _ _) ?_
    intro w hw' hw
    simp only [lift_eq, bind_ok']
    have he : t.count.val = t.slots.val.length := by omega
    have hmax : t.slots.val.length < Usize.max := by
      have := vec_len_le w; rw [hw] at this; simp at this; omega
    refine T.ok ⟨?_, ?_⟩
    · unfold TodoOk; rw [hw]; simp; omega
    · unfold todos; rw [hw]
      have : (core.num.Usize.saturating_add t.count 1#usize).val = t.slots.val.length + 1 := by
        simp; omega
      simp only [this]
      rw [List.take_of_length_le (by simp), List.take_of_length_le (by omega)]; simp

theorem core.engine.stack.Todo.pop.sp (t : core.engine.stack.Todo) (h : TodoOk t) :
    T False (core.engine.stack.Todo.pop t)
      (fun r => TodoOk r.2 ∧ r.1 = (todos t).head? ∧ todos r.2 = (todos t).tail) := by
  unfold core.engine.stack.Todo.pop
  unfold TodoOk at h
  by_cases hc : t.count.val = 0
  · rw [ite_eq_left (by scalar_tac)]
    exact T.ok ⟨h, by simp [todos, hc], by simp [todos, hc]⟩
  · rw [ite_eq_right (by scalar_tac)]
    obtain ⟨n, hn⟩ : ∃ n, t.count.val = n + 1 := ⟨t.count.val - 1, by omega⟩
    have hi : (core.num.Usize.saturating_sub t.count 1#usize).val = n := by simp; omega
    have hlt : n < t.slots.val.length := by omega
    simp only [vec_deref_mut, slice_get_mut, vec_slice_val, bind_ok', lift_eq, uncurry_pair, hi,
      List.getElem?_eq_getElem hlt, core.mem.replace]
    have ht : todos t = t.slots.val[n] :: (t.slots.val.take n).reverse := by
      unfold todos; rw [hn, List.take_succ_eq_append_getElem hlt]; simp
    refine T.ok ⟨?_, by rw [ht]; rfl, ?_⟩
    · unfold TodoOk; simp only [vec_mk_val, slice_set_some, vec_slice_val, List.length_set]; omega
    · rw [ht]; unfold todos
      simp only [vec_mk_val, slice_set_some, vec_slice_val, hi, List.tail_cons]
      rw [List.take_set_of_le (le_refl _)]

theorem todo_next (t : core.engine.stack.Todo) (h : TodoOk t) :
    core.engine.stack.Todo.next t = ok (todos t).head? := by
  unfold core.engine.stack.Todo.next
  unfold TodoOk at h
  by_cases hc : t.count.val = 0
  · rw [ite_eq_left (by scalar_tac)]; simp [todos, hc]
  · rw [ite_eq_right (by scalar_tac)]
    obtain ⟨n, hn⟩ : ∃ n, t.count.val = n + 1 := ⟨t.count.val - 1, by omega⟩
    have hi : (core.num.Usize.saturating_sub t.count 1#usize).val = n := by simp; omega
    have hlt : n < t.slots.val.length := by omega
    simp only [vec_deref, slice_get, vec_slice_val, bind_ok', lift_eq, hi,
      List.getElem?_eq_getElem hlt]
    unfold todos; rw [hn, List.take_succ_eq_append_getElem hlt, List.reverse_append]; simp

theorem todo_is_empty (t : core.engine.stack.Todo) (h : TodoOk t) :
    core.engine.stack.Todo.is_empty t = ok (decide (todos t = [])) := by
  unfold core.engine.stack.Todo.is_empty
  unfold TodoOk at h
  congr 1
  simp only [decide_eq_decide, todos, List.reverse_eq_nil_iff, List.take_eq_nil_iff]
  constructor
  · intro h; left; scalar_tac
  · rintro (h1 | h1)
    · scalar_tac
    · rw [h1] at h; simp at h; scalar_tac

theorem contract_kit_stack_lifo :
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
      core.engine.stack.Todo.next t = ok (t.slots.val.take t.count.val).getLast? := by
  refine ⟨?_, ?_⟩
  · obtain ⟨t, h1, h2, h3⟩ := todo_new
    exact ⟨t, h1, h2, by simpa [todos] using h3⟩
  · intro t h
    refine ⟨?_, ?_, ?_⟩
    · intro x t' hp
      obtain ⟨h1, h2⟩ := (core.engine.stack.Todo.push.sp t x h).get hp
      refine ⟨h1, ?_⟩
      have := congrArg List.reverse h2
      simpa [todos] using this
    · obtain ⟨⟨r, t'⟩, h1, h2, h3, h4⟩ := (core.engine.stack.Todo.pop.sp t h).out
      refine ⟨r, t', h1, h2, ?_, ?_⟩
      · simp only [todos] at h3; rw [h3, List.head?_reverse]
      · have := congrArg List.reverse h4
        simp only [todos, List.reverse_reverse, List.tail_reverse] at this
        exact this
    · rw [todo_next t h]; simp [todos, List.head?_reverse]

/-! ### Taking one save out of the queue -/

theorem take_out_ok (busy : alloc.vec.Vec core.memory.OnItsWay) (i : Std.Usize) :
    T False (core.engine.clock.take_out busy i)
      (fun r => r.1 = busy.val[i.val]? ∧ r.2.val = busy.val.eraseIdx i.val) := by
  unfold core.engine.clock.take_out core.engine.clock.take_out_loop
  simp only [core.mem.swap]
  have hl := vec_len_le busy
  refine T.loop (fun x => busy.val.length - x.2.2.2.val)
    (fun x => x.2.2.2.val ≤ busy.val.length ∧ x.2.1.val.length = busy.val.length ∧
      (∀ k, x.2.2.2.val ≤ k → x.2.1.val[k]? = busy.val[k]?) ∧
      x.1.val = (busy.val.take x.2.2.2.val).eraseIdx i.val ∧
      x.2.2.1 = (busy.val.take x.2.2.2.val)[i.val]?) _ (by simp) ?_
  rintro ⟨b, old, taken, j⟩ ⟨h1, h2, h3, h4, h5⟩
  simp only at h1 h2 h3 h4 h5 ⊢
  unfold core.engine.clock.take_out_loop.body
  dsimp only
  by_cases h : j.val < busy.val.length
  · rw [ite_eq_left ((lt_vlen _ _).2 (by omega))]
    have hg : old.val[j.val]? = some busy.val[j.val] := by rw [h3 _ (le_refl _)]; simp [h]
    simp only [vec_deref_mut, slice_get_mut, vec_slice_val, bind_ok', lift_eq, uncurry_pair, hg,
      core.mem.replace, core.memory.OnItsWay.none]
    have hrest : ∀ x : core.memory.OnItsWay, ∀ k, j.val + 1 ≤ k →
        (old.slice.set_opt j (some x)).val[k]? = busy.val[k]? := by
      intro x k hk
      simp only [slice_set_some, vec_slice_val]
      rw [List.getElem?_set_ne (by omega), h3 k (by omega)]
    have hlen : ∀ x : core.memory.OnItsWay,
        (old.slice.set_opt j (some x)).val.length = busy.val.length := by
      intro x; simp only [slice_set_some, vec_slice_val, List.length_set]; exact h2
    have htake := List.take_succ_eq_append_getElem h
    have htl : (busy.val.take j.val).length = j.val := by simp; omega
    split
    · rename_i hji
      have hji : j.val = i.val := by rw [hji]
      simp only [bind_ok', uncurry_pair]
      refine T.ok ?_
      simp only [going_cont, next_place h hl, vec_mk_val]
      refine ⟨⟨by omega, hlen _, hrest _, ?_, ?_⟩, by omega⟩
      · rw [h4, htake, ← hji, List.eraseIdx_append_of_length_le (by omega), htl, Nat.sub_self,
          List.eraseIdx_of_length_le (by omega)]; simp
      · rw [← hji]; simp [h]
    · rename_i hji
      have hji : j.val ≠ i.val := by intro h; exact hji (by scalar_tac)
      have hb : b.val.length < Usize.max := by
        rw [h4]; have := List.length_eraseIdx_le (busy.val.take j.val) i.val
        omega
      refine T.bind (Q := fun r => r.1.val = b.val ++ [busy.val[j.val]] ∧
          (∃ x, r.2.1.slice = old.slice.set_opt j (some x)) ∧ r.2.2 = taken)
        (T.bind (push_room _ _ hb) (fun w _ hw => T.ok ⟨hw, ⟨_, rfl⟩, rfl⟩)) ?_
      rintro ⟨b', old', taken'⟩ - ⟨h6, ⟨x, h7⟩, h8⟩
      simp only at h6 h7 h8
      have h7 : old'.val = (old.slice.set_opt j (some x)).val := by rw [← h7]; rfl
      simp only [uncurry_pair, bind_ok']
      refine T.ok ?_
      simp only [going_cont, next_place h hl]
      refine ⟨⟨by omega, by rw [h7]; exact hlen x, by rw [h7]; exact hrest x, ?_, ?_⟩, by omega⟩
      · rw [h6, h4, htake]
        by_cases hij : i.val < j.val
        · rw [List.eraseIdx_append_of_lt_length (by omega)]
        · rw [List.eraseIdx_of_length_le (by omega), List.eraseIdx_of_length_le (by simp; omega)]
      · rw [h8, h5, htake]
        by_cases hij : i.val < j.val
        · rw [List.getElem?_append_left (by omega)]
        · rw [List.getElem?_eq_none (by omega), List.getElem?_eq_none (by simp; omega)]
  · rw [ite_eq_right (by rw [lt_vlen]; omega)]
    refine T.ok ?_
    simp only [going_done]
    rw [List.take_of_length_le (by omega)] at h4 h5
    exact ⟨h5, h4⟩

theorem contract_kit_clock_take_out : ∀ (busy : alloc.vec.Vec core.memory.OnItsWay) (i : Std.Usize),
    ∃ r busy', core.engine.clock.take_out busy i = ok (r, busy') ∧
      r = busy.val[i.val]? ∧ busy'.val = busy.val.eraseIdx i.val := by
  intro busy i
  obtain ⟨⟨r, b⟩, h1, h2, h3⟩ := (take_out_ok busy i).out
  exact ⟨r, b, h1, h2, h3⟩

theorem contract_kit_plain_place_in : ∀ (l : Slice Std.Usize) (w : Std.Usize),
    ∃ r, core.plain.place_in l w = ok r ∧ (r = none ↔ w ∉ l.val) ∧
      ∀ k, r = some k → l.val[k.val]? = some w ∧ ∀ j, j < k.val → l.val[j]? ≠ some w := by
  intro l w
  unfold core.plain.place_in core.plain.place_in_loop
  apply count_ok (n := l.val.length) (inv := fun i => ∀ j, j < i → l.val[j]? ≠ some w)
    (hn := by simp)
  · simp
  · intro i hi h1
    unfold core.plain.place_in_loop.body
    have hl := slice_len_le l
    dsimp only
    have he : ∀ o, core.plain.is core.cmp.PartialEqUsize core.marker.CopyUsize o w
        = ok (decide (o = some w)) := by
      intro o; unfold core.plain.is; cases o with
      | none => simp
      | some x => simp
    by_cases h : i.val < l.val.length
    · rw [ite_eq_left ((lt_len _ _).2 h)]
      simp only [at_eq, lift_eq, bind_ok', he, decide_eq_true_eq]
      split
      · rename_i hw
        left; refine ⟨_, rfl, ?_, ?_⟩
        · simp only [reduceCtorEq, false_iff, not_not]; exact List.mem_of_getElem? hw
        · rintro k ⟨⟩; exact ⟨hw, h1⟩
      · rename_i hw
        right; refine ⟨h, _, rfl, next_place h hl, ?_⟩
        intro k hk
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with hk | hk
        · exact h1 k hk
        · subst hk; exact hw
    · rw [ite_eq_right (by rw [lt_len]; exact h)]
      left; refine ⟨_, rfl, ?_, by simp⟩
      simp only [true_iff]
      intro hm
      obtain ⟨k, hk, hk'⟩ := List.getElem_of_mem hm
      exact h1 k (by omega) (by simp [hk, hk'])

/-! ## Small -/

/-! ### Rulers and sizes -/

theorem clamp_eq (v low high : Std.I64) :
    ∃ r, core.ruler.clamp v low high = ok r ∧ r.val = max low.val (min v.val high.val) := by
  unfold core.ruler.clamp
  split <;> simp only [bind_ok'] <;> split <;> simp <;> scalar_tac

theorem contract_kit_ruler_clamp : ∀ (v low high : Std.I64), low.val ≤ high.val →
    ∃ r, core.ruler.clamp v low high = ok r ∧ r.val = max low.val (min v.val high.val) ∧
      low.val ≤ r.val ∧ r.val ≤ high.val ∧
      (low.val ≤ v.val → v.val ≤ high.val → r = v) := by
  intro v low high h
  obtain ⟨r, h1, h2⟩ := clamp_eq v low high
  exact ⟨r, h1, h2, by omega, by omega, fun a b => by scalar_tac⟩

theorem contract_kit_layout_width : ∀ (s : core.view.Shape) (shut : Bool),
    ∃ r, core.layout.width s shut = ok r ∧ (r.val = 453 ∨ r.val = 1040) ∧
      (s = core.view.Shape.Alone ∨ s = core.view.Shape.Wide →
        ∀ other, core.layout.width s other = ok r) := by
  intro s shut
  cases s <;> cases shut <;>
    simp [core.layout.width, core.layout.LIST_WIDTH, core.layout.OPEN_WIDTH]

theorem contract_kit_layout_scale : ∀ (w room : Std.U32),
    ∃ a b, core.layout.scale w room = ok (a, b) ∧ 0 < b.val ∧ a.val ≤ b.val ∧
      (0 < room.val → w.val * a.val ≤ room.val * b.val) := by
  intro w room
  unfold core.layout.scale
  split
  · split
    · refine ⟨_, _, rfl, by scalar_tac, by scalar_tac, fun _ => ?_⟩
      rw [Nat.mul_comm]
    · refine ⟨_, _, rfl, by simp, by simp, fun _ => ?_⟩
      scalar_tac
  · refine ⟨_, _, rfl, by simp, by simp, fun _ => ?_⟩
    simp; scalar_tac

theorem share_le (a b c most : Std.U32) :
    ∃ r, core.layout.share a b c most = ok r ∧ r.val ≤ most.val := by
  unfold core.layout.share
  simp only [lift_eq, bind_ok']
  split
  · exact ⟨_, rfl, by simp⟩
  · rename_i n _
    split
    · refine ⟨_, rfl, ?_⟩
      rename_i h
      have h1 : n.val < most.val := by simpa [UScalar.lt_equiv] using h
      have : (UScalar.cast .U32 n).val = n.val := by
        apply UScalar.cast_val_mod_pow_of_inBounds_eq; scalar_tac
      omega
    · exact ⟨_, rfl, le_refl _⟩

theorem contract_kit_layout_scroll_mark : ∀ (window content scroll : Std.U32),
    content.val < 2147483648 → window.val < 2147483648 →
    ∃ r, core.layout.scroll_mark window content scroll = ok r ∧
      (r = none ↔ window.val = 0 ∨ content.val ≤ window.val + 2) ∧
      ∀ m, r = some m → 24 ≤ m.length.val ∧ 4 ≤ m.top.val ∧
        (32 ≤ window.val → m.top.val + m.length.val + 4 ≤ window.val) := by
  intro window content scroll hc hw
  unfold core.layout.scroll_mark
  split
  · exact ⟨none, rfl, by simp_all, by simp⟩
  · simp only [lift_eq, bind_ok']
    split
    · exact ⟨none, rfl, by simp; right; scalar_tac, by simp⟩
    · obtain ⟨p, hp, hp'⟩ := share_le (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS)
        window content (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS)
      rw [hp]; simp only [bind_ok']
      have key : ∀ length : Std.U32, 24 ≤ length.val →
          (32 ≤ window.val → length.val ≤ window.val - 8) →
          ∃ r, (do
            let i1 ← core.layout.share (core.num.U32.saturating_sub
              (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS) length) scroll
              (core.num.U32.saturating_sub content window) (core.num.U32.saturating_sub
              (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS) length)
            ok (some ({ top := core.num.U32.saturating_add core.layout.MARGIN i1, length } :
              core.layout.ScrollMark))) = ok r ∧
            (r = none ↔ window.val = 0 ∨ content.val ≤ window.val + 2) ∧
            ∀ m, r = some m → 24 ≤ m.length.val ∧ 4 ≤ m.top.val ∧
              (32 ≤ window.val → m.top.val + m.length.val + 4 ≤ window.val) := by
        intro length h1 h2
        obtain ⟨q, hq, hq'⟩ := share_le (core.num.U32.saturating_sub
              (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS) length) scroll
              (core.num.U32.saturating_sub content window) (core.num.U32.saturating_sub
              (core.num.U32.saturating_sub window core.layout.BOTH_MARGINS) length)
        rw [hq]; simp only [bind_ok']
        refine ⟨_, rfl, by simp; scalar_tac, ?_⟩
        rintro m ⟨⟩
        simp [core.layout.MARGIN, core.layout.BOTH_MARGINS] at hq' ⊢
        refine ⟨h1, by scalar_tac, fun h => ?_⟩
        have := h2 h
        scalar_tac
      simp [core.layout.BOTH_MARGINS] at hp'
      split
      · simpa using key core.layout.LEAST_MARK (by simp [core.layout.LEAST_MARK])
          (by simp [core.layout.LEAST_MARK]; omega)
      · rename_i h
        simpa using key p (by simp [core.layout.LEAST_MARK] at h; scalar_tac) (fun _ => hp')

theorem contract_kit_layout_in_view : ∀ (line window scroll : Std.U32),
    line.val < 2147483648 → scroll.val < 2147483648 → 40 ≤ window.val → window.val < 2147483648 →
    ∃ r, core.layout.kept_in_view line window scroll = ok r ∧
      r.val ≤ line.val ∧ line.val + 36 ≤ r.val + window.val := by
  intro line window scroll h1 h2 h3 h4
  unfold core.layout.kept_in_view
  simp only [lift_eq, bind_ok', core.layout.MARGIN, core.layout.LINE]
  split
  · refine ⟨_, rfl, ?_⟩; simp; scalar_tac
  · split
    · refine ⟨_, rfl, ?_⟩; simp; scalar_tac
    · refine ⟨_, rfl, ?_⟩; scalar_tac

/-! ### Helpers -/

theorem contract_kit_plain_around : ∀ (i n : Std.Usize), i.val < n.val →
    (∃ r, core.plain.around (some i) n true = ok r ∧ r.val = (i.val + 1) % n.val) ∧
    (∃ r, core.plain.around (some i) n false = ok r ∧ r.val = (i.val + n.val - 1) % n.val) := by
  intro i n h
  constructor
  · unfold core.plain.around
    simp only [lift_eq, bind_ok', ite_true]
    split
    · refine ⟨_, rfl, ?_⟩
      have : i.val + 1 = n.val := by scalar_tac
      simp [this]
    · refine ⟨_, rfl, ?_⟩
      rw [Nat.mod_eq_of_lt (by scalar_tac)]; simp; scalar_tac
  · unfold core.plain.around
    simp only [lift_eq, bind_ok', Bool.false_eq_true, ite_false]
    split
    · refine ⟨_, rfl, ?_⟩
      rename_i h0
      rw [Nat.mod_eq_of_lt (by omega)]; simp; omega
    · refine ⟨_, rfl, ?_⟩
      rename_i h0
      have : i.val ≠ 0 := h0
      have h2 : i.val + n.val - 1 = (i.val - 1) + n.val := by omega
      rw [h2, Nat.add_mod_right, Nat.mod_eq_of_lt (by omega)]; simp

/-! ## Reads -/

/-! ### Loops that look through a list -/

/-- A loop that looks at one place after the other, up to `n`. What is found is in `post`,
which must also hold when nothing is found. -/
theorem T.scan {β : Type} (n : Nat) (hn : n ≤ Usize.max) {post : β → Prop}
    {body : Std.Usize → Result (ControlFlow Std.Usize β)} {i : Std.Usize}
    (h : ∀ i : Std.Usize, T False (body i) (fun
      | done y => post y
      | cont j => i.val < n ∧ j = core.num.Usize.saturating_add i 1#usize)) :
    T False (Aeneas.Std.loop body i) post := by
  refine T.loop (fun i => n - i.val) (fun _ => True) post trivial ?_
  intro x _
  refine T.mono (h x) ?_
  intro v _ hv
  cases v with
  | done y => exact hv
  | cont j =>
    obtain ⟨h1, h2⟩ := hv
    refine ⟨trivial, ?_⟩
    dsimp only
    rw [h2, next_place h1 hn]; omega

theorem lt_vec {α : Type _} {v : alloc.vec.Vec α} {i : Std.Usize} (h : i < alloc.vec.Vec.len v) :
    i.val < v.val.length := (lt_vlen _ _).1 h
theorem lt_sl {α : Type _} {v : Slice α} {i : Std.Usize} (h : i < Slice.len v) :
    i.val < v.val.length := (lt_len _ _).1 h

theorem usize_sub_one (i : Std.Usize) : (core.num.Usize.saturating_sub i 1#usize).val = i.val - 1 := by
  simp
theorem usize_add_one (i : Std.Usize) :
    (core.num.Usize.saturating_add i 1#usize).val = min Usize.max (i.val + 1) := by
  simp

/-- The same for a loop that also keeps something, about which `inv` holds. -/
theorem T.scan2 {α β : Type} {b : Prop} (n : Nat) (hn : n ≤ Usize.max) (inv : α → Prop) {post : β → Prop}
    {body : α × Std.Usize → Result (ControlFlow (α × Std.Usize) β)} {x : α × Std.Usize} (h0 : inv x.1)
    (h : ∀ a i, inv a → T b (body (a, i)) (fun
      | done y => post y
      | cont j => inv j.1 ∧ i.val < n ∧ j.2 = core.num.Usize.saturating_add i 1#usize)) :
    T b (Aeneas.Std.loop body x) post := by
  refine T.loop (fun x => n - x.2.val) (fun x => inv x.1) post h0 ?_
  rintro ⟨a, i⟩ ha
  refine T.mono (h a i ha) ?_
  intro v _ hv
  cases v with
  | done y => exact hv
  | cont j =>
    obtain ⟨h0, h1, h2⟩ := hv
    refine ⟨h0, ?_⟩
    dsimp only
    rw [h2, next_place h1 hn]; omega

theorem lt_got {α : Type _} {l : List α} {i : Nat} {x : α} (h : l[i]? = some x) : i < l.length :=
  (List.getElem?_eq_some_iff.1 h).1

theorem clone_vec {α : Type _} (c : core.clone.Clone α) (h : ∀ x, c.clone x = ok x) (v : alloc.vec.Vec α) :
    alloc.vec.CloneVec.clone c v = ok v := by
  obtain ⟨w, h1, h2⟩ := ok_of_spec (Slice.clone_spec (s := v.slice) (fun x _ => h x))
  unfold alloc.vec.CloneVec.clone
  rw [h1, ← h2]; exact bind_ok' _ _
@[simp] theorem clone_text (v : alloc.vec.Vec Std.U32) :
    alloc.vec.CloneVec.clone core.clone.CloneU32 v = ok v := clone_vec _ (fun _ => rfl) v

/-! ### Walking through the engine's functions -/

/-- What the `==` of a type means. -/
def Eqs {α : Type} (e : core.cmp.PartialEq α α) : Prop := ∀ x y, T False (e.eq x y) (fun r => r = true ↔ x = y)

/-- Closes `Eqs` for the types of the crate. -/
macro "eqs" : tactic => `(tactic| (intro x y; first
  | exact core.ids.StateId.Insts.CoreCmpPartialEqStateId.eq.sp x y
  | exact core.ids.FieldId.Insts.CoreCmpPartialEqFieldId.eq.sp x y
  | exact core.ids.RowId.Insts.CoreCmpPartialEqRowId.eq.sp x y
  | exact core.ids.TabId.Insts.CoreCmpPartialEqTabId.eq.sp x y
  | exact core.ids.KindId.Insts.CoreCmpPartialEqKindId.eq.sp x y
  | exact core.ids.OptionId.Insts.CoreCmpPartialEqOptionId.eq.sp x y
  | exact core.ids.CommandId.Insts.CoreCmpPartialEqCommandId.eq.sp x y
  | exact core.field.Zone.Insts.CoreCmpPartialEqZone.eq.sp x y
  | exact core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp x y
  | exact core.say.Tone.Insts.CoreCmpPartialEqTone.eq.sp x y
  | exact core.memory.Owner.Insts.CoreCmpPartialEqOwner.eq.sp x y
  | exact core.field.Value.Insts.CoreCmpPartialEqValue.eq.sp x y
  | exact core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp x y
  | exact T.ok (by simp)))

theorem core.cmp.PartialEq.ne.trait_default.sp {α : Type} (e : core.cmp.PartialEq α α) (a b : α) (h : Eqs e) :
    T False (core.cmp.PartialEq.ne.trait_default e a b) (fun r => r = true ↔ a ≠ b) := by
  obtain ⟨r, h1, h2⟩ := (h a b).out
  unfold core.cmp.PartialEq.ne.trait_default core.cmp.PartialEq.ne.default
  rw [h1]
  simp only [bind_tc_ok]
  exact T.ok (by cases r <;> simp_all)

theorem core.plain.is.sp {α : Type} (e : core.cmp.PartialEq α α) (c : core.marker.Copy α) (a : Option α)
    (t : α) (h : Eqs e) : T False (core.plain.is e c a t) (fun r => r = true ↔ a = some t) := by
  unfold core.plain.is
  cases a with
  | none => exact T.ok (by simp)
  | some x => exact T.mono (h x t) (fun r _ hr => by simpa using hr)
theorem core.plain.alike.sp {α : Type} (e : core.cmp.PartialEq α α) (c : core.marker.Copy α) (a b : Option α)
    (h : Eqs e) : T False (core.plain.alike e c a b) (fun r => r = true ↔ a = b) := by
  unfold core.plain.alike
  cases a with
  | none => cases b <;> exact T.ok (by simp)
  | some x => cases b with
    | none => exact T.ok (by simp)
    | some y => exact T.mono (h x y) (fun r _ hr => by simpa using hr)
theorem core.plain.around.sp (n : Option Std.Usize) (c : Std.Usize) (f : Bool) :
    T False (core.plain.around n c f) (fun _ => True) := by
  unfold core.plain.around; sp <;> trivial

@[simp] theorem clone_spoken (x : core.say.Spoken) :
    core.say.Spoken.Insts.CoreCloneClone.clone x = ok x := by
  unfold core.say.Spoken.Insts.CoreCloneClone.clone
  cases x <;> simp [vec_deref, copy_eq]
@[simp] theorem clone_say (x : core.say.Say) : core.say.Say.Insts.CoreCloneClone.clone x = ok x := by
  unfold core.say.Say.Insts.CoreCloneClone.clone
  cases x <;> simp
theorem core.plain.place_in.sp (list : Slice Std.Usize) (wanted : Std.Usize) :
    T False (core.plain.place_in list wanted) (fun r => ∀ k, r = some k → list.val[k.val]? = some wanted) := by
  obtain ⟨r, h, _, h2⟩ := contract_kit_plain_place_in list wanted
  exact Or.inl ⟨r, h, fun k hk => (h2 k hk).1⟩

macro "sq_simp" : tactic => `(tactic| simp only [lift_eq, bind_ok', bind_bind, uncurry_any, vec_deref,
  vec_deref_mut, slice_get, slice_get_mut, at_eq, vec_slice_val, core.mem.replace, core.mem.swap,
  slice_set_none, clone_text, clone_say, clone_spoken, value_clone, core.option.Option.take, vec_mk_slice])
macro "sq_one" : tactic => `(tactic| first
  | (refine T.ok ?_)
  | sq_simp
  | (sp_call; (first | (intro _ _ _) | skip))
  | (guard_target =~ Eqs _; eqs)
  | (guard_target =~ T _ _ _; split))
/-- Walks through a function, call by call. -/
macro "sq" : tactic => `(tactic| repeat (any_goals sq_one))

/-- Closes what a function that only reads leaves over. -/
macro "read_end" : tactic => `(tactic| first
  | trivial
  | (intros; first | exact lt_got (by assumption) | (simp_all; done))
  | (simp_all; done)
  | skip)
macro "reads" : tactic => `(tactic| (sq; all_goals read_end))
macro "scans" t:term : tactic => `(tactic| (
  refine T.scan ($t).length (by first | exact vec_len_le _ | exact slice_len_le _) ?_
  intro i
  (try dsimp only)
  sq
  all_goals first
    | exact ⟨lt_vec (by assumption), rfl⟩
    | exact ⟨lt_sl (by assumption), rfl⟩
    | read_end))
/-- The same for a loop that keeps something of which nothing need be known. -/
macro "scans2" t:term : tactic => `(tactic| (
  refine T.scan2 ($t).length (by first | exact vec_len_le _ | exact slice_len_le _) (fun _ => True) trivial ?_
  intro a i _
  dsimp only
  sq
  all_goals first
    | exact ⟨trivial, lt_vec (by assumption), rfl⟩
    | exact ⟨trivial, lt_sl (by assumption), rfl⟩
    | read_end))

theorem apart_any (a b : Std.I128) : T False (core.ruler.apart a b) (fun _ => True) := by
  unfold core.ruler.apart
  sq
  all_goals trivial

/-- Looking for the nearest value ends, whatever the limits and the step are. -/
theorem core.ruler.nearest.sp (stops : Slice core.ruler.Stop) (q : core.ruler.Point) (min max step : Std.I64) :
    T False (core.ruler.nearest stops q min max step) (fun _ => True) := by
  unfold core.ruler.nearest
  refine T.bind (Q := fun r => 1 ≤ r.val) ?_ ?_
  · split
    · exact T.ok (by decide)
    · rename_i h; rw [IScalar.lt_equiv] at h
      exact T.ok (by have : (1#i64 : Std.I64).val = 1 := rfl
                     omega)
  intro step1 _ hst
  refine T.bind (core.ruler.Point.percent.sp q) ?_
  intro target _ _
  refine T.bind (core.ruler.place.sp stops min) ?_
  intro i _ _
  refine T.bind (apart_any i target) ?_
  intro best_far _ _
  unfold core.ruler.nearest_loop
  refine T.loop (fun x => (max.val - x.2.2.val).toNat) (fun _ => True) _ trivial ?_
  rintro ⟨best, bf, v⟩ _
  dsimp only
  unfold core.ruler.nearest_loop.body
  split
  · rename_i hlt
    rw [IScalar.lt_equiv] at hlt
    simp only [lift_eq, bind_ok']
    obtain ⟨ha1, ha2⟩ := i64_cadd v step1
    cases ho : I64.checked_add v step1 with
    | none => exact T.ok trivial
    | some next =>
      have hnx : next.val = v.val + step1.val := ha1 _ ho
      dsimp only
      split
      · refine T.bind (core.ruler.place.sp stops next) ?_
        intro i _ _
        refine T.bind (apart_any i target) ?_
        intro far _ _
        split
        · exact T.ok ⟨trivial, by dsimp only; omega⟩
        · exact T.ok ⟨trivial, by dsimp only; omega⟩
      · exact T.ok trivial
  · exact T.ok trivial

/-- Whether a control is a switch. -/
def isSwitch : core.field.Control → Bool
  | .Switch _ => true
  | _ => false

/-! ### What is only read -/

theorem core.view.Panel.facts.sp (p : core.view.Panel) (s : core.ids.StateId) :
    T False (core.view.Panel.facts p s) (fun r => ∀ f, r = some f → f.id = s ∧ f ∈ p.states.val) := by
  unfold core.view.Panel.facts core.view.Panel.facts_loop
  unfold core.view.Panel.facts_loop.body
  scans p.states.val
  rename_i h1 h2 h3
  intro f hf
  have hm := List.mem_of_getElem? hf
  simp_all

/-! ## Gen -/

theorem core.view.View.tab_place.sp (self : core.view.View) (id : core.ids.TabId) :
    T False (core.view.View.tab_place self id)
      (fun r => ∀ k, r = some k → ∃ x, self.tabs.val[k.val]? = some x ∧ x.id = id) := by
  unfold core.view.View.tab_place core.view.View.tab_place_loop
  unfold core.view.View.tab_place_loop.body
  scans self.tabs.val

theorem core.view.View.command_place.sp (self : core.view.View) (id : core.ids.CommandId) :
    T False (core.view.View.command_place self id)
      (fun r => ∀ k, r = some k → ∃ x, self.commands.val[k.val]? = some x ∧ x.id = id) := by
  unfold core.view.View.command_place core.view.View.command_place_loop
  unfold core.view.View.command_place_loop.body
  scans self.commands.val

theorem core.view.View.field_place.sp (self : core.view.View) (id : core.ids.FieldId) (in_question : Bool) :
    T False (core.view.View.field_place self id in_question)
      (fun r => ∀ k, r = some k → ∃ x, self.fields.val[k.val]? = some x ∧ x.id = id ∧ (x.zone = core.field.Zone.Question ↔ in_question = true)) := by
  unfold core.view.View.field_place core.view.View.field_place_loop
  unfold core.view.View.field_place_loop.body
  scans self.fields.val

theorem core.view.View.any_field.sp (self : core.view.View) (id : core.ids.FieldId) :
    T False (core.view.View.any_field self id)
      (fun r => ∀ k, r = some k → ∃ x, self.fields.val[k.val]? = some x ∧ x.id = id) := by
  unfold core.view.View.any_field
  sq
  all_goals
    intro k hk
    obtain ⟨x, h1, h2, _⟩ := (by assumption : ∀ k, _ = some k → _) k (by simpa using hk)
    exact ⟨x, h1, h2⟩

theorem core.memory.Memory.searching.sp (self : core.memory.Memory) :
    T False (core.memory.Memory.searching self)
      (fun _ => True) := by
  unfold core.memory.Memory.searching
  reads

theorem core.view.Panel.settings.sp (self : core.view.Panel) :
    T False (core.view.Panel.settings self)
      (fun _ => True) := by
  unfold core.view.Panel.settings core.view.Panel.settings_loop
  unfold core.view.Panel.settings_loop.body
  scans self.states.val

theorem core.engine.focus.Engine.tab_is_open.sp (self : core.engine.Engine) (tab : core.ids.TabId) :
    T False (core.engine.focus.Engine.tab_is_open self tab)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.tab_is_open
  reads

theorem core.engine.focus.Engine.page_seen.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.page_seen self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.page_seen
  reads

theorem core.engine.focus.Engine.asks.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.asks self)
      (fun r => r = self.view.question.isSome) := by
  unfold core.engine.focus.Engine.asks
  reads

theorem core.engine.focus.Engine.field_seen.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.field_seen self place)
      (fun r => r = true → place.val < self.view.fields.val.length) := by
  unfold core.engine.focus.Engine.field_seen
  reads

theorem core.engine.focus.Engine.is_stop.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.is_stop self place)
      (fun r => r = true → place.val < self.view.fields.val.length) := by
  unfold core.engine.focus.Engine.is_stop
  reads


/-- The places of the fields that Tab may stop at. -/
theorem core.engine.focus.Engine.stops.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.stops self)
      (fun r => ∀ k ∈ r.val, k.val < self.view.fields.val.length ∧
        core.engine.focus.Engine.is_stop self k = ok true) := by
  unfold core.engine.focus.Engine.stops core.engine.focus.Engine.stops_loop
  unfold core.engine.focus.Engine.stops_loop.body
  have hn := vec_len_le self.view.fields
  refine T.loop (fun x => self.view.fields.val.length - x.2.val)
    (fun x => x.1.val.length ≤ x.2.val ∧ ∀ k ∈ x.1.val, k.val < self.view.fields.val.length ∧
        core.engine.focus.Engine.is_stop self k = ok true) _ (by simp) ?_
  rintro ⟨out, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  split
  · rename_i hi
    have hi' := lt_vec hi
    refine T.bind (core.engine.focus.Engine.is_stop.sp self i) ?_
    intro b hb hb'
    refine T.bind (Q := fun o => o.val.length ≤ i.val + 1 ∧ ∀ k ∈ o.val,
      k.val < self.view.fields.val.length ∧ core.engine.focus.Engine.is_stop self k = ok true) ?_ ?_
    · split
      · rename_i ht
        subst ht
        refine T.mono (push_room out i (by omega)) ?_
        intro w _ hw
        rw [hw]
        refine ⟨by simp; omega, ?_⟩
        intro k hk
        rcases List.mem_append.1 hk with hk | hk
        · exact h2 k hk
        · simp at hk; subst hk; exact ⟨hi', hb⟩
      · exact T.ok ⟨by omega, h2⟩
    · intro o _ ho
      simp only [lift_eq, bind_ok']
      refine T.ok ⟨?_, ?_⟩
      · dsimp only; rw [next_place hi' hn]; exact ho
      · dsimp only; rw [next_place hi' hn]; omega
  · exact T.ok h2


theorem core.engine.focus.Engine.field_id.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.field_id self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.field_id
  reads

theorem core.engine.focus.Engine.facts.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.facts self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.facts
  reads

theorem core.engine.focus.Engine.in_settings.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.in_settings self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.in_settings
  reads

theorem core.engine.focus.Engine.owner.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.owner self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.owner
  reads

theorem core.field.Control.value.sp (self : core.field.Control) :
    T False (core.field.Control.value self)
      (fun _ => True) := by
  unfold core.field.Control.value
  reads

theorem core.engine.edit.Engine.is_changed.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.is_changed self)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.is_changed
  reads

theorem core.engine.settings.Engine.has_settings_button.sp (self : core.engine.Engine) :
    T False (core.engine.settings.Engine.has_settings_button self)
      (fun _ => True) := by
  unfold core.engine.settings.Engine.has_settings_button core.engine.settings.Engine.has_settings_button_loop
  unfold core.engine.settings.Engine.has_settings_button_loop.body
  scans self.view.commands.val

theorem core.view.Panel.home.sp (self : core.view.Panel) :
    T False (core.view.Panel.home self)
      (fun _ => True) := by
  unfold core.view.Panel.home
  reads

theorem core.engine.search.Engine.home.sp (self : core.engine.Engine) :
    T False (core.engine.search.Engine.home self)
      (fun _ => True) := by
  unfold core.engine.search.Engine.home
  reads

theorem core.engine.search.Engine.home_after_nothing.sp (self : core.engine.Engine) :
    T False (core.engine.search.Engine.home_after_nothing self)
      (fun _ => True) := by
  unfold core.engine.search.Engine.home_after_nothing
  reads

theorem core.engine.search.Engine.home_after_settings.sp (self : core.engine.Engine) :
    T False (core.engine.search.Engine.home_after_settings self)
      (fun _ => True) := by
  unfold core.engine.search.Engine.home_after_settings
  reads

theorem core.engine.focus.Engine.was_at.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.was_at self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.was_at
  reads

theorem core.engine.focus.Engine.search_caret.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.search_caret self)
      (fun r => True) := by
  unfold core.engine.focus.Engine.search_caret
  reads

theorem core.field.Control.held.sp (self : core.field.Control) :
    T False (core.field.Control.held self)
      (fun _ => True) := by
  unfold core.field.Control.held
  reads

theorem core.field.Control.selection.sp (self : core.field.Control) :
    T False (core.field.Control.selection self)
      (fun _ => True) := by
  unfold core.field.Control.selection
  reads

theorem core.field.copied.sp (value : Option core.field.Value) :
    T False (core.field.copied value)
      (fun _ => True) := by
  unfold core.field.copied
  reads

theorem core.engine.edit.Engine.grab.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.grab self)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.grab
  reads

theorem core.engine.edit.Engine.left_word.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.left_word self)
      (fun r => r = self.word.bind (·.left)) := by
  unfold core.engine.edit.Engine.left_word
  reads

theorem core.engine.edit.Engine.field_name.sp (self : core.engine.Engine) (place : Option Std.Usize) :
    T False (core.engine.edit.Engine.field_name self place)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.field_name
  reads

theorem core.view.View.row_place.sp (self : core.view.View) (id : core.ids.RowId) :
    T False (core.view.View.row_place self id)
      (fun r => ∀ k, r = some k → ∃ x, self.rows.val[k.val]? = some x ∧ x.id = id) := by
  unfold core.view.View.row_place core.view.View.row_place_loop
  unfold core.view.View.row_place_loop.body
  scans self.rows.val

theorem core.engine.search.Engine.row_leads_to.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.search.Engine.row_leads_to self place)
      (fun _ => True) := by
  unfold core.engine.search.Engine.row_leads_to
  reads

theorem core.engine.focus.Engine.selected_hidden.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.selected_hidden self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.selected_hidden
  reads

theorem core.engine.focus.Engine.row_id.sp (self : core.engine.Engine) (place : Option Std.Usize) :
    T False (core.engine.focus.Engine.row_id self place)
      (fun r => ∀ k, r = some k → ∃ x ∈ self.view.rows.val, x.id = k) := by
  unfold core.engine.focus.Engine.row_id
  sq
  all_goals (intro k hk; first | (simp at hk; done) | skip)
  · cases hk; exact ⟨_, List.mem_of_getElem? (by assumption), rfl⟩

theorem core.engine.focus.Engine.first_row.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.first_row self)
      (fun r => ∀ k, r = some k → ∃ x, self.view.rows.val[k.val]? = some x ∧ x.hidden = false) := by
  unfold core.engine.focus.Engine.first_row core.engine.focus.Engine.first_row_loop
  unfold core.engine.focus.Engine.first_row_loop.body
  scans self.view.rows.val

theorem core.engine.focus.Engine.caret_again.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.caret_again self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.caret_again
  reads

theorem core.engine.focus.Engine.owner_of.sp (self : core.engine.Engine) (zone : core.field.Zone) :
    T False (core.engine.focus.Engine.owner_of self zone)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.owner_of
  reads

theorem core.field.Control.judges.sp (self : core.field.Control) :
    T False (core.field.Control.judges self)
      (fun _ => True) := by
  unfold core.field.Control.judges
  reads

theorem core.field.part_limit.sp (i : Std.Usize) :
    T False (core.field.part_limit i)
      (fun _ => True) := by
  unfold core.field.part_limit
  reads

theorem core.field.wrong_part.sp (parts : Array (Option Std.U32) 5#usize) :
    T False (core.field.wrong_part parts)
      (fun _ => True) := by
  unfold core.field.wrong_part core.field.wrong_part_loop
  unfold core.field.wrong_part_loop.body
  refine T.scan 5 (by scalar_tac) ?_
  intro i
  sq
  all_goals first
    | exact ⟨by scalar_tac, rfl⟩
    | read_end

theorem core.field.Control.wrong.sp (self : core.field.Control) :
    T False (core.field.Control.wrong self)
      (fun _ => True) := by
  unfold core.field.Control.wrong
  reads

theorem core.field.Field.wrong.sp (self : core.field.Field) :
    T False (core.field.Field.wrong self)
      (fun _ => True) := by
  unfold core.field.Field.wrong
  reads

theorem core.engine.edit.Engine.zone_at.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.edit.Engine.zone_at self place)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.zone_at
  reads

theorem core.field.Field.last_good.sp (self : core.field.Field) :
    T False (core.field.Field.last_good self)
      (fun _ => True) := by
  unfold core.field.Field.last_good
  reads

theorem core.field.Control.is_switch.sp (self : core.field.Control) :
    T False (core.field.Control.is_switch self)
      (fun r => r = isSwitch self) := by
  unfold core.field.Control.is_switch
  reads

theorem core.memory.Memory.busy_place.sp (self : core.memory.Memory) (owner : core.memory.Owner) (field : core.ids.FieldId) :
    T False (core.memory.Memory.busy_place self owner field)
      (fun r => ∀ k, r = some k → k.val < self.busy.val.length) := by
  unfold core.memory.Memory.busy_place core.memory.Memory.busy_place_loop
  unfold core.memory.Memory.busy_place_loop.body
  scans self.busy.val

theorem core.engine.focus.Engine.is_ready.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.is_ready self place)
      (fun r => r = true → place.val < self.view.fields.val.length) := by
  unfold core.engine.focus.Engine.is_ready
  reads

theorem core.engine.edit.Engine.value_at.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.edit.Engine.value_at self place)
      (fun r => True) := by
  unfold core.engine.edit.Engine.value_at
  reads

theorem core.engine.act.Engine.has_good_news.sp (self : core.engine.Engine) :
    T False (core.engine.act.Engine.has_good_news self)
      (fun _ => True) := by
  unfold core.engine.act.Engine.has_good_news
  reads

theorem core.memory.Memory.value.sp (self : core.memory.Memory) (owner : core.memory.Owner) (field : core.ids.FieldId) :
    T False (core.memory.Memory.value self owner field)
      (fun _ => True) := by
  unfold core.memory.Memory.value core.memory.Memory.value_loop
  unfold core.memory.Memory.value_loop.body
  scans self.values.val

theorem core.engine.act.Engine.is_service.sp (self : core.engine.Engine) (state : core.ids.StateId) :
    T False (core.engine.act.Engine.is_service self state)
      (fun _ => True) := by
  unfold core.engine.act.Engine.is_service
  reads

theorem core.engine.clock.Engine.keys_are_lit.sp (self : core.engine.Engine) :
    T False (core.engine.clock.Engine.keys_are_lit self)
      (fun _ => True) := by
  unfold core.engine.clock.Engine.keys_are_lit
  reads

theorem core.engine.clock.first_begun.sp (busy : Slice core.memory.OnItsWay) :
    T False (core.engine.clock.first_begun busy)
      (fun _ => True) := by
  unfold core.engine.clock.first_begun core.engine.clock.first_begun_loop
  unfold core.engine.clock.first_begun_loop.body
  scans2 busy.val

theorem core.engine.clock.first_done.sp (busy : Slice core.memory.OnItsWay) :
    T False (core.engine.clock.first_done busy)
      (fun _ => True) := by
  unfold core.engine.clock.first_done core.engine.clock.first_done_loop
  unfold core.engine.clock.first_done_loop.body
  refine T.loop (fun x => (busy.val).length - x.2.2.val) (fun _ => True) _ trivial ?_
  rintro ⟨a, b, i⟩ _
  dsimp only
  sq
  all_goals first
    | (simp only [going_cont, going_done]; done)
    | trivial
    | (refine ⟨trivial, ?_⟩; dsimp only; rw [next_place (by first | exact lt_vec (by assumption) | exact lt_sl (by assumption)) (by first | exact vec_len_le _ | exact slice_len_le _)]
       have := (by first | exact lt_vec (by assumption) | exact lt_sl (by assumption) : i.val < (busy.val).length); omega)

theorem core.engine.clock.earlier.sp (best : Option (Std.U64 × core.engine.clock.Due)) («at» : Std.U64) (due : core.engine.clock.Due) :
    T False (core.engine.clock.earlier best «at» due)
      (fun _ => True) := by
  unfold core.engine.clock.earlier
  reads

theorem core.engine.clock.Engine.due.sp (self : core.engine.Engine) :
    T False (core.engine.clock.Engine.due self)
      (fun _ => True) := by
  unfold core.engine.clock.Engine.due
  reads

theorem core.engine.clock.Engine.next_due.sp (self : core.engine.Engine) :
    T False (core.engine.clock.Engine.next_due self)
      (fun _ => True) := by
  unfold core.engine.clock.Engine.next_due
  reads

theorem core.memory.OnItsWay.none.sp  :
    T False (core.memory.OnItsWay.none )
      (fun _ => True) := by
  unfold core.memory.OnItsWay.none
  reads

theorem core.engine.clock.Engine.owned_field.sp (self : core.engine.Engine) (owner : core.memory.Owner) (id : core.ids.FieldId) :
    T False (core.engine.clock.Engine.owned_field self owner id)
      (fun r => ∀ k, r = some k → k.val < self.view.fields.val.length) := by
  unfold core.engine.clock.Engine.owned_field core.engine.clock.Engine.owned_field_loop
  unfold core.engine.clock.Engine.owned_field_loop.body
  scans self.view.fields.val

theorem core.engine.command.Engine.failed_field.sp (self : core.engine.Engine) :
    T False (core.engine.command.Engine.failed_field self)
      (fun r => ∀ k, r = some k → k.val < self.view.fields.val.length) := by
  unfold core.engine.command.Engine.failed_field core.engine.command.Engine.failed_field_loop
  unfold core.engine.command.Engine.failed_field_loop.body
  scans self.view.fields.val

theorem core.engine.speak.Engine.shows_offer.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.shows_offer self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.shows_offer
  reads

theorem core.say.name_in.sp (options : Slice core.field.Choice) (id : core.ids.OptionId) :
    T False (core.say.name_in options id)
      (fun _ => True) := by
  unfold core.say.name_in core.say.name_in_loop
  unfold core.say.name_in_loop.body
  scans options.val

theorem core.say.option_name.sp (field : core.field.Field) (id : core.ids.OptionId) :
    T False (core.say.option_name field id)
      (fun _ => True) := by
  unfold core.say.option_name
  reads

theorem core.say.spoken.sp (field : core.field.Field) :
    T False (core.say.spoken field)
      (fun _ => True) := by
  unfold core.say.spoken
  reads

theorem core.engine.speak.Engine.marked.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.marked self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.marked
  reads

theorem core.engine.speak.Engine.says_choice.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_choice self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_choice
  reads

theorem core.engine.speak.Engine.says_wrong.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_wrong self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_wrong
  reads

theorem core.engine.speak.Engine.news.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.news self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.news
  reads

theorem core.engine.speak.Engine.refusal.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.refusal self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.refusal
  reads

theorem core.engine.speak.Engine.is_counting_aloud.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.is_counting_aloud self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.is_counting_aloud
  reads

theorem core.engine.speak.Engine.spoke_in_question.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.spoke_in_question self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.spoke_in_question
  reads

theorem core.engine.speak.Engine.says_mark.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_mark self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_mark
  reads

theorem core.engine.speak.Engine.says_field.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_field self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_field
  reads

theorem core.engine.speak.Engine.says_pointed.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_pointed self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_pointed
  reads

theorem core.field.Field.failure.sp (self : core.field.Field) :
    T False (core.field.Field.failure self)
      (fun _ => True) := by
  unfold core.field.Field.failure
  reads

theorem core.engine.speak.Engine.says_failed.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_failed self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_failed
  reads

theorem core.engine.speak.Engine.first_saving.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.first_saving self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.first_saving core.engine.speak.Engine.first_saving_loop
  unfold core.engine.speak.Engine.first_saving_loop.body
  simp only [vec_deref, slice_get, bind_ok']
  split
  · scans self.view.fields.val
  · exact T.ok trivial

theorem core.engine.speak.Engine.says_saving.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.says_saving self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.says_saving
  reads

theorem core.engine.speak.Engine.spoke.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.spoke self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.spoke
  reads

theorem core.engine.speak.Engine.offers_retry.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.offers_retry self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.offers_retry
  reads

theorem core.engine.command.Engine.find_tab.sp (self : core.engine.Engine) (key : core.view.Chord) :
    T False (core.engine.command.Engine.find_tab self key)
      (fun _ => True) := by
  unfold core.engine.command.Engine.find_tab core.engine.command.Engine.find_tab_loop
  unfold core.engine.command.Engine.find_tab_loop.body
  scans self.view.tabs.val

theorem core.engine.focus.Engine.in_question.sp (self : core.engine.Engine) (command : core.view.Command) :
    T False (core.engine.focus.Engine.in_question self command)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.in_question
  reads

theorem core.engine.focus.Engine.command_seen.sp (self : core.engine.Engine) (command : core.view.Command) (page_open : Bool) :
    T False (core.engine.focus.Engine.command_seen self command page_open)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.command_seen
  reads

theorem core.engine.command.Engine.find_command.sp (self : core.engine.Engine) (key : core.view.Chord) (in_bar : Bool) (in_question : Bool) :
    T False (core.engine.command.Engine.find_command self key in_bar in_question)
      (fun _ => True) := by
  unfold core.engine.command.Engine.find_command core.engine.command.Engine.find_command_loop
  unfold core.engine.command.Engine.find_command_loop.body
  scans self.view.commands.val

theorem core.engine.command.Engine.find_key.sp (self : core.engine.Engine) (key : core.view.Chord) :
    T False (core.engine.command.Engine.find_key self key)
      (fun _ => True) := by
  unfold core.engine.command.Engine.find_key
  reads

theorem core.engine.command.Engine.folded_tab.sp (self : core.engine.Engine) (key : core.view.Chord) :
    T False (core.engine.command.Engine.folded_tab self key)
      (fun _ => True) := by
  unfold core.engine.command.Engine.folded_tab
  reads

theorem core.engine.command.Engine.find_folded.sp (self : core.engine.Engine) (key : core.view.Chord) :
    T False (core.engine.command.Engine.find_folded self key)
      (fun _ => True) := by
  unfold core.engine.command.Engine.find_folded core.engine.command.Engine.find_folded_loop
  unfold core.engine.command.Engine.find_folded_loop.body
  scans self.view.commands.val

theorem core.engine.command.says_dropped.sp (kept : Bool) («name» : core.ids.Label) :
    T False (core.engine.command.says_dropped kept «name»)
      (fun _ => True) := by
  unfold core.engine.command.says_dropped
  reads

theorem core.engine.command.Engine.wanted_at.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.command.Engine.wanted_at self place)
      (fun _ => True) := by
  unfold core.engine.command.Engine.wanted_at
  reads

theorem core.engine.command.Engine.asks_and_is_wrong.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.command.Engine.asks_and_is_wrong self place)
      (fun _ => True) := by
  unfold core.engine.command.Engine.asks_and_is_wrong
  reads

theorem core.engine.command.Engine.first_wrong.sp (self : core.engine.Engine) :
    T False (core.engine.command.Engine.first_wrong self)
      (fun r => ∀ k, r = some k → k.val < self.view.fields.val.length) := by
  unfold core.engine.command.Engine.first_wrong core.engine.command.Engine.first_wrong_loop
  unfold core.engine.command.Engine.first_wrong_loop.body
  scans self.view.fields.val

theorem core.plain.opposite.sp (b : Bool) :
    T False (core.plain.opposite b)
      (fun _ => True) := by
  unfold core.plain.opposite
  reads

theorem core.engine.focus.Engine.primary.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.primary self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.primary core.engine.focus.Engine.primary_loop
  unfold core.engine.focus.Engine.primary_loop.body
  scans2 self.view.commands.val

theorem core.engine.Engine.carried.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.carried self)
      (fun _ => True) := by
  unfold core.engine.Engine.carried
  reads

theorem core.engine.command.next_in_ring.sp (now : Option Std.Usize) (count : Std.Usize) (forward : Bool) :
    T False (core.engine.command.next_in_ring now count forward)
      (fun _ => True) := by
  unfold core.engine.command.next_in_ring
  reads

theorem core.engine.command.Engine.open_among.sp (self : core.engine.Engine) (tabs : Slice Std.Usize) :
    T False (core.engine.command.Engine.open_among self tabs)
      (fun _ => True) := by
  unfold core.engine.command.Engine.open_among
  reads

theorem core.engine.command.Engine.why_a_tab_sleeps.sp (self : core.engine.Engine) :
    T False (core.engine.command.Engine.why_a_tab_sleeps self)
      (fun _ => True) := by
  unfold core.engine.command.Engine.why_a_tab_sleeps core.engine.command.Engine.why_a_tab_sleeps_loop
  unfold core.engine.command.Engine.why_a_tab_sleeps_loop.body
  scans self.view.tabs.val

theorem core.engine.command.Engine.awake_tabs.sp (self : core.engine.Engine) :
    T True (core.engine.command.Engine.awake_tabs self)
      (fun _ => True) := by
  unfold core.engine.command.Engine.awake_tabs core.engine.command.Engine.awake_tabs_loop
  unfold core.engine.command.Engine.awake_tabs_loop.body
  scans2 self.view.tabs.val

theorem core.memory.Memory.tab.sp (self : core.memory.Memory) (owner : core.memory.Owner) :
    T False (core.memory.Memory.tab self owner)
      (fun _ => True) := by
  unfold core.memory.Memory.tab core.memory.Memory.tab_loop
  unfold core.memory.Memory.tab_loop.body
  scans self.tabs.val

theorem core.engine.focus.Engine.is_behind_same.sp (self : core.engine.Engine) (behind : core.memory.Behind) :
    T False (core.engine.focus.Engine.is_behind_same self behind)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.is_behind_same
  reads

theorem core.text.Selection.within.sp (self : core.text.Selection) (len : Std.Usize) :
    T False (core.text.Selection.within self len)
      (fun _ => True) := by
  unfold core.text.Selection.within
  reads

theorem core.engine.focus.Engine.search_open.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.search_open self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.search_open
  reads

theorem core.engine.draw.Engine.drawn_text.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.drawn_text self)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.drawn_text
  reads

theorem core.engine.draw.Engine.finds_nothing.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.finds_nothing self)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.finds_nothing
  reads

theorem core.engine.draw.Engine.begins_in_search.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.begins_in_search self)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.begins_in_search
  reads

theorem core.engine.draw.Engine.first_of_question.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.first_of_question self)
      (fun r => ∀ k, r = some k → k.val < self.view.fields.val.length) := by
  unfold core.engine.draw.Engine.first_of_question core.engine.draw.Engine.first_of_question_loop
  unfold core.engine.draw.Engine.first_of_question_loop.body
  scans self.view.fields.val
  rename_i v _ hv
  intro k hk
  exact (hv k (List.mem_of_getElem? hk)).1

theorem core.engine.draw.Engine.is_awake_tab.sp (self : core.engine.Engine) (tab : core.ids.TabId) :
    T False (core.engine.draw.Engine.is_awake_tab self tab)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.is_awake_tab
  reads

theorem core.memory.Memory.is_pressed.sp (self : core.memory.Memory) (owner : core.memory.Owner) (command : core.ids.CommandId) :
    T False (core.memory.Memory.is_pressed self owner command)
      (fun _ => True) := by
  unfold core.memory.Memory.is_pressed core.memory.Memory.is_pressed_loop
  unfold core.memory.Memory.is_pressed_loop.body
  scans self.pressed.val

theorem core.engine.edit.kind_value.sp («only» : Option core.ids.KindId) :
    T False (core.engine.edit.kind_value «only»)
      (fun _ => True) := by
  unfold core.engine.edit.kind_value
  reads

theorem core.engine.draw.Engine.kept.sp (self : core.engine.Engine) (owner : core.memory.Owner) (id : core.ids.FieldId) (settings : Bool) :
    T False (core.engine.draw.Engine.kept self owner id settings)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.kept
  reads

theorem core.engine.draw.Engine.is_open.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.draw.Engine.is_open self place)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.is_open
  reads

theorem core.engine.draw.Engine.refused_values.sp (self : core.engine.Engine) :
    T True (core.engine.draw.Engine.refused_values self)
      (fun _ => True) := by
  unfold core.engine.draw.Engine.refused_values core.engine.draw.Engine.refused_values_loop
  unfold core.engine.draw.Engine.refused_values_loop.body
  scans2 self.view.fields.val

theorem core.engine.edit.Engine.left_name.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.left_name self)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.left_name
  reads

theorem core.engine.edit.Engine.queued_for.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.queued_for self)
      (fun _ => True) := by
  unfold core.engine.edit.Engine.queued_for
  reads

theorem core.field.Control.is_note.sp (self : core.field.Control) :
    T False (core.field.Control.is_note self)
      (fun _ => True) := by
  unfold core.field.Control.is_note
  reads

theorem core.engine.edit.says_saved.sp (f : core.field.Field) (after : Option core.ids.Label) :
    T False (core.engine.edit.says_saved f after)
      (fun _ => True) := by
  unfold core.engine.edit.says_saved
  reads

theorem core.engine.focus.Engine.is_saving.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.is_saving self place)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.is_saving
  reads

theorem core.text.Selection.all.sp (len : Std.Usize) :
    T False (core.text.Selection.all len)
      (fun _ => True) := by
  unfold core.text.Selection.all
  reads

theorem core.engine.focus.Engine.is_narrow.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.is_narrow self)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.is_narrow
  reads

theorem core.engine.focus.Engine.neighbour.sp (self : core.engine.Engine) (down : Bool) :
    T False (core.engine.focus.Engine.neighbour self down)
      (fun r => ∀ k, r = some k → ∃ x, self.view.rows.val[k.val]? = some x) := by
  unfold core.engine.focus.Engine.neighbour core.engine.focus.Engine.neighbour_loop
  unfold core.engine.focus.Engine.neighbour_loop.body
  have first : T False (core.engine.focus.Engine.first_row self)
      (fun r => ∀ k, r = some k → ∃ x, self.view.rows.val[k.val]? = some x) :=
    T.mono (core.engine.focus.Engine.first_row.sp self) (fun r _ h k hk => by
      obtain ⟨x, h1, _⟩ := h k hk; exact ⟨x, h1⟩)
  split
  · exact first
  · refine T.bind (core.view.View.row_place.sp _ _) ?_
    intro o _ ho
    split
    · exact first
    · rename_i _ i _
      obtain ⟨x, hx, _⟩ := ho i rfl
      refine T.bind (core.engine.focus.Engine.selected_hidden.sp self) ?_
      intro b _ _
      split
      · exact first
      · refine T.bind (Q := fun r => ∃ x, self.view.rows.val[r.val]? = some x) ?_
          (fun r _ hr => T.ok (fun k hk => by cases hk; exact hr))
        have hl := vec_len_le self.view.rows
        refine T.loop (fun j => if down then self.view.rows.val.length - j.val else j.val)
          (fun _ => True) _ trivial ?_
        intro j _
        cases down
        · dsimp only
          simp only [Bool.false_eq_true, if_false]
          split
          · exact T.ok ⟨x, hx⟩
          · rename_i hj
            have hj' : j.val ≠ 0 := by intro h; apply hj; scalar_tac
            simp only [lift_eq, bind_ok', vec_deref, slice_get]
            have := usize_sub_one j
            split
            · exact T.ok ⟨trivial, by simp only [Bool.false_eq_true, if_false]; omega⟩
            · rename_i r hr
              split
              · exact T.ok ⟨trivial, by simp only [Bool.false_eq_true, if_false]; omega⟩
              · exact T.ok ⟨r, hr⟩
        · dsimp only
          simp only [if_true]
          simp only [lift_eq, bind_ok', vec_deref, slice_get]
          split
          · exact T.ok ⟨x, hx⟩
          · rename_i hj
            have hj' : ¬ (self.view.rows.val.length ≤ (core.num.Usize.saturating_add j 1#usize).val) := by
              intro h; apply hj; scalar_tac
            have := usize_add_one j
            split
            · exact T.ok ⟨trivial, by simp only [if_true]; omega⟩
            · rename_i r hr
              split
              · exact T.ok ⟨trivial, by simp only [if_true]; omega⟩
              · exact T.ok ⟨r, hr⟩

theorem core.engine.focus.Engine.field_key.sp (key : core.input.Key) :
    T False (core.engine.focus.Engine.field_key key)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.field_key
  reads

theorem core.engine.focus.Engine.acts_at.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.acts_at self place)
      (fun _ => True) := by
  unfold core.engine.focus.Engine.acts_at
  reads

theorem core.engine.hand.option_at.sp (options : Slice core.field.Choice) (spot : core.input.Spot) :
    T False (core.engine.hand.option_at options spot)
      (fun _ => True) := by
  unfold core.engine.hand.option_at core.engine.hand.option_at_loop
  unfold core.engine.hand.option_at_loop.body
  split
  any_goals exact T.ok trivial
  scans options.val

theorem core.engine.hand.Engine.why_not.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.hand.Engine.why_not self place)
      (fun _ => True) := by
  unfold core.engine.hand.Engine.why_not
  reads

theorem core.engine.hand.Engine.says_command.sp (self : core.engine.Engine) (id : core.ids.CommandId) :
    T False (core.engine.hand.Engine.says_command self id)
      (fun _ => True) := by
  unfold core.engine.hand.Engine.says_command
  reads

theorem core.engine.hand.Engine.reads_itself.sp (self : core.engine.Engine) (place : Std.Usize) (picture : Bool) :
    T False (core.engine.hand.Engine.reads_itself self place picture)
      (fun _ => True) := by
  unfold core.engine.hand.Engine.reads_itself
  reads

theorem core.ruler.even.sp (point : core.ruler.Point) (min : Std.I64) (max : Std.I64) (step : Std.I64) :
    T False (core.ruler.even point min max step)
      (fun _ => True) := by
  unfold core.ruler.even
  reads

theorem core.ruler.Point.share.sp (self : core.ruler.Point) (whole : Std.I64) :
    T False (core.ruler.Point.share self whole)
      (fun _ => True) := by
  unfold core.ruler.Point.share
  sq
  all_goals first
    | trivial
    | (have : (0#i64 : Std.I64).val = 0 := rfl; simp only [IScalar.le_equiv] at *; omega)

theorem core.engine.hand.place_apart.sp (stops : Slice core.ruler.Stop) (v : Std.I64) («at» : Std.I128) :
    T False (core.engine.hand.place_apart stops v «at»)
      (fun _ => True) := by
  unfold core.engine.hand.place_apart
  reads

theorem core.engine.hand.nearer_mark.sp (stops : Slice core.ruler.Stop) (lower : Std.I64) (upper : Std.I64) («at» : Std.I128) :
    T False (core.engine.hand.nearer_mark stops lower upper «at»)
      (fun _ => True) := by
  unfold core.engine.hand.nearer_mark
  reads

theorem core.engine.hand.under_the_hand.sp (control : core.field.Control) (held : Option core.field.Mark) (point : core.ruler.Point) :
    T False (core.engine.hand.under_the_hand control held point)
      (fun _ => True) := by
  unfold core.engine.hand.under_the_hand
  reads

theorem core.engine.hand.Engine.slides.sp (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.hand.Engine.slides self place)
      (fun _ => True) := by
  unfold core.engine.hand.Engine.slides
  reads

theorem core.engine.hand.Engine.value_before.sp (self : core.engine.Engine) :
    T False (core.engine.hand.Engine.value_before self)
      (fun _ => True) := by
  unfold core.engine.hand.Engine.value_before
  reads

theorem core.plain.small.sp (c : Std.U32) :
    T False (core.plain.small c)
      (fun _ => True) := by
  unfold core.plain.small
  reads

theorem core.engine.keys.with_alt.sp (key : core.input.Key) :
    T False (core.engine.keys.with_alt key)
      (fun _ => True) := by
  unfold core.engine.keys.with_alt
  reads

theorem core.engine.keys.is_up_or_down.sp (key : core.input.Key) :
    T False (core.engine.keys.is_up_or_down key)
      (fun _ => True) := by
  unfold core.engine.keys.is_up_or_down
  reads

theorem core.engine.keys.Engine.on_switch.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.on_switch self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.on_switch
  reads

theorem core.engine.keys.Engine.why_no_field.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.why_no_field self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.why_no_field core.engine.keys.Engine.why_no_field_loop
  unfold core.engine.keys.Engine.why_no_field_loop.body
  scans self.view.fields.val

theorem core.field.Control.is_own.sp (self : core.field.Control) :
    T False (core.field.Control.is_own self)
      (fun _ => True) := by
  unfold core.field.Control.is_own
  reads

theorem core.field.Control.is_words.sp (self : core.field.Control) :
    T False (core.field.Control.is_words self)
      (fun _ => True) := by
  unfold core.field.Control.is_words
  reads

theorem core.engine.keys.Engine.question_primary.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.question_primary self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.question_primary core.engine.keys.Engine.question_primary_loop
  unfold core.engine.keys.Engine.question_primary_loop.body
  scans self.view.commands.val

theorem core.engine.keys.Engine.function_key.sp (self : core.engine.Engine) (key : core.input.Key) :
    T False (core.engine.keys.Engine.function_key self key)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.function_key
  reads

theorem core.engine.keys.Engine.log_is_open.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.log_is_open self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.log_is_open
  reads

theorem core.engine.keys.Engine.is_on_the_log_tab.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.is_on_the_log_tab self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.is_on_the_log_tab
  reads

theorem core.engine.keys.Engine.has_awake_tab.sp (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.has_awake_tab self)
      (fun _ => True) := by
  unfold core.engine.keys.Engine.has_awake_tab core.engine.keys.Engine.has_awake_tab_loop
  unfold core.engine.keys.Engine.has_awake_tab_loop.body
  scans self.view.tabs.val

theorem core.engine.Engine.impl.panel.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.panel self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.panel
  reads

theorem core.engine.Engine.impl.state.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.state self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.state
  reads

theorem core.engine.Engine.impl.view.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.view self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.view
  reads

theorem core.engine.Engine.is_shut.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.is_shut self)
      (fun _ => True) := by
  unfold core.engine.Engine.is_shut
  reads

theorem core.engine.Engine.impl.selected.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.selected self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.selected
  reads

theorem core.engine.Engine.impl.focus.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.focus self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.focus
  reads

theorem core.engine.Engine.field_place.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.field_place self)
      (fun _ => True) := by
  unfold core.engine.Engine.field_place
  reads

theorem core.engine.Engine.impl.edit.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.edit self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.edit
  reads

theorem core.engine.Engine.search.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.search self)
      (fun _ => True) := by
  unfold core.engine.Engine.search
  reads

theorem core.engine.Engine.impl.memory.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.memory self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.memory
  reads

theorem core.engine.Engine.message.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.message self)
      (fun _ => True) := by
  unfold core.engine.Engine.message
  reads

theorem core.engine.Engine.held_back.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.held_back self)
      (fun _ => True) := by
  unfold core.engine.Engine.held_back
  reads

theorem core.engine.Engine.seconds_left.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.seconds_left self)
      (fun _ => True) := by
  unfold core.engine.Engine.seconds_left
  reads

theorem core.engine.Engine.waiting_edit.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.waiting_edit self)
      (fun _ => True) := by
  unfold core.engine.Engine.waiting_edit
  reads

theorem core.engine.Engine.impl.gesture.sp (self : core.engine.Engine) :
    T False (core.engine.Engine.impl.gesture self)
      (fun _ => True) := by
  unfold core.engine.Engine.impl.gesture
  reads

theorem core.engine.speak.arrows.sp (control : core.field.Control) :
    T False (core.engine.speak.arrows control)
      (fun _ => True) := by
  unfold core.engine.speak.arrows
  reads

theorem core.engine.speak.Engine.act_sleeps.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.act_sleeps self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.act_sleeps core.engine.speak.Engine.act_sleeps_loop
  unfold core.engine.speak.Engine.act_sleeps_loop.body
  scans self.view.commands.val

theorem core.engine.speak.Engine.hints.sp (self : core.engine.Engine) :
    T True (core.engine.speak.Engine.hints self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.hints
  reads

theorem core.engine.speak.Engine.offer.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.offer self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.offer
  reads

theorem core.engine.speak.Engine.offer_beside.sp (self : core.engine.Engine) (source : core.say.Source) :
    T False (core.engine.speak.Engine.offer_beside self source)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.offer_beside
  reads

theorem core.engine.speak.Engine.at_rest.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.at_rest self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.at_rest
  reads

theorem core.engine.speak.Engine.said_now.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.said_now self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.said_now
  reads

theorem core.engine.speak.Engine.line.sp (self : core.engine.Engine) :
    T True (core.engine.speak.Engine.line self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.line
  reads

theorem core.engine.speak.Engine.tab_is_marked.sp (self : core.engine.Engine) (tab : core.ids.TabId) :
    T False (core.engine.speak.Engine.tab_is_marked self tab)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.tab_is_marked core.engine.speak.Engine.tab_is_marked_loop0 core.engine.speak.Engine.tab_is_marked_loop1 core.engine.speak.Engine.tab_is_marked_loop2
  unfold core.engine.speak.Engine.tab_is_marked_loop0.body core.engine.speak.Engine.tab_is_marked_loop1.body core.engine.speak.Engine.tab_is_marked_loop2.body
  refine T.bind (core.view.View.tab_place.sp _ _) ?_
  intro o _ _
  split
  · scans self.view.fields.val
  · simp only [vec_deref, slice_get, bind_ok']
    split
    · scans self.view.fields.val
    · split
      · exact T.ok trivial
      · scans self.view.fields.val

theorem core.engine.speak.Engine.look.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.look self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.look
  reads

theorem core.engine.speak.Engine.shown_rows.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.shown_rows self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.shown_rows core.engine.speak.Engine.shown_rows_loop
  unfold core.engine.speak.Engine.shown_rows_loop.body
  scans2 self.view.rows.val

theorem core.find.has_words.sp (text : Slice Std.U32) :
    T False (core.find.has_words text)
      (fun _ => True) := by
  unfold core.find.has_words core.find.has_words_loop
  unfold core.find.has_words_loop.body
  scans text.val

theorem core.engine.speak.Engine.looks_for_words.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.looks_for_words self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.looks_for_words
  reads

theorem core.engine.speak.Engine.counted.sp (self : core.engine.Engine) (total : Std.Usize) :
    T False (core.engine.speak.Engine.counted self total)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.counted
  reads

theorem core.find.under.sp (rows : Slice core.find.Row) (heading : Std.U32) :
    T False (core.find.under rows heading)
      (fun _ => True) := by
  unfold core.find.under core.find.under_loop
  unfold core.find.under_loop.body
  refine T.loop (fun x => (rows.val).length - x.2.2.val) (fun _ => True) _ trivial ?_
  rintro ⟨a, b, i⟩ _
  dsimp only
  sq
  all_goals first
    | (simp only [going_cont, going_done]; done)
    | trivial
    | (refine ⟨trivial, ?_⟩; dsimp only; rw [next_place (by first | exact lt_vec (by assumption) | exact lt_sl (by assumption)) (by first | exact vec_len_le _ | exact slice_len_le _)]
       have := (by first | exact lt_vec (by assumption) | exact lt_sl (by assumption) : i.val < (rows.val).length); omega)

theorem core.engine.speak.Engine.heading.sp (self : core.engine.Engine) (heading : Std.U32) (keep : Bool) :
    T False (core.engine.speak.Engine.heading self heading keep)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.heading
  reads

theorem core.engine.speak.Engine.marked_name.sp (self : core.engine.Engine) :
    T False (core.engine.speak.Engine.marked_name self)
      (fun _ => True) := by
  unfold core.engine.speak.Engine.marked_name
  reads

/-! ## Core -/

/-! ### Lists whose entries keep something -/

/-- Entry by entry, the lists stand in the relation `R`. -/
def EachR {α β : Type} (R : α → β → Prop) (l : List α) (m : List β) : Prop :=
  l.length = m.length ∧ ∀ (k : Nat) (x : α) (y : β), l[k]? = some x → m[k]? = some y → R x y

theorem EachR.refl {α : Type} {R : α → α → Prop} (h : ∀ x, R x x) (l : List α) : EachR R l l :=
  ⟨rfl, fun k x y h1 h2 => by rw [h1] at h2; cases h2; exact h x⟩
theorem EachR.trans {α : Type} {R : α → α → Prop} (h : ∀ x y z, R x y → R y z → R x z)
    {l m n : List α} (h1 : EachR R l m) (h2 : EachR R m n) : EachR R l n := by
  refine ⟨h1.1.trans h2.1, fun k x z hx hz => ?_⟩
  have hk : k < m.length := h1.1 ▸ lt_got hx
  have hy : m[k]? = some m[k] := by simp [hk]
  exact h _ _ _ (h1.2 k _ _ hx hy) (h2.2 k _ _ hy hz)
theorem EachR.set {α : Type} {R : α → α → Prop} (hr : ∀ x, R x x) {l : List α} {k : Nat} {x y : α}
    (hx : l[k]? = some x) (h : R x y) : EachR R l (l.set k y) := by
  refine ⟨by simp, fun j a b ha hb => ?_⟩
  rw [List.getElem?_set] at hb
  split at hb
  · rename_i hj; subst hj
    rw [hx] at ha; cases ha
    split at hb
    · cases hb; exact h
    · simp at hb
  · rw [ha] at hb; cases hb; exact hr a
theorem EachR.set' {α : Type} {R : α → α → Prop} (hr : ∀ x, R x x) {l : List α} {k : Nat} {y : α}
    (h : ∀ x, l[k]? = some x → R x y) : EachR R l (l.set k y) := by
  cases hx : l[k]? with
  | some x => exact EachR.set hr hx (h x hx)
  | none =>
    have : l.length ≤ k := by simpa using hx
    rw [List.set_eq_of_length_le this]; exact EachR.refl hr l
theorem EachR.back {α : Type} {R : α → α → Prop} {l m : List α} (h : EachR R l m) {k : Nat} {y : α}
    (hy : m[k]? = some y) : ∃ x, l[k]? = some x ∧ R x y := by
  have hk : k < l.length := h.1 ▸ lt_got hy
  exact ⟨l[k], by simp [hk], h.2 k _ _ (by simp [hk]) hy⟩
theorem EachR.forth {α : Type} {R : α → α → Prop} {l m : List α} (h : EachR R l m) {k : Nat} {x : α}
    (hx : l[k]? = some x) : ∃ y, m[k]? = some y ∧ R x y := by
  have hk : k < m.length := h.1 ▸ lt_got hx
  exact ⟨m[k], by simp [hk], h.2 k _ _ hx (by simp [hk])⟩

/-! ### Fields, commands and rows that stay the same thing -/

theorem KeepsControl.trans {a b c : core.field.Control} (h1 : KeepsControl a b) (h2 : KeepsControl b c) :
    KeepsControl a c := by
  cases a <;> simp only [KeepsControl] at h1
  · obtain ⟨x, rfl⟩ := h1; exact h2
  · obtain ⟨x, rfl, h3⟩ := h1
    simp only [KeepsControl] at h2 ⊢
    obtain ⟨w, h2, h4⟩ := h2; exact ⟨w, h2, fun h => h4 (h3 h)⟩
  · obtain ⟨x, rfl, h3⟩ := h1
    simp only [KeepsControl] at h2 ⊢
    obtain ⟨w, h2, h4⟩ := h2; exact ⟨w, h2, fun h h' => h4 h (h3 h h')⟩
  · obtain ⟨x, rfl⟩ := h1; exact h2
  · obtain ⟨x, y, z, rfl⟩ := h1; exact h2
  · obtain ⟨x, y, z, rfl⟩ := h1; exact h2
  · obtain ⟨x, y, rfl⟩ := h1; exact h2
  · obtain ⟨x, y, rfl⟩ := h1; exact h2
theorem KeepsControl.switch {a b : core.field.Control} (h : KeepsControl a b) : isSwitch b = isSwitch a := by
  cases a <;> simp only [KeepsControl] at h
  · obtain ⟨x, rfl⟩ := h; rfl
  · obtain ⟨x, rfl, h3⟩ := h; rfl
  · obtain ⟨x, rfl, h3⟩ := h; rfl
  · obtain ⟨x, rfl⟩ := h; rfl
  · obtain ⟨x, y, z, rfl⟩ := h; rfl
  · obtain ⟨x, y, z, rfl⟩ := h; rfl
  · obtain ⟨x, y, rfl⟩ := h; rfl
  · obtain ⟨x, y, rfl⟩ := h; rfl

/-- The field is still the same one: only its value and its marks may have changed. -/
def KeepsField (f g : core.field.Field) : Prop :=
  g.id = f.id ∧ g.«name» = f.«name» ∧ g.zone = f.zone ∧ g.acts = f.acts ∧ g.marked_wrong = f.marked_wrong ∧
    KeepsControl f.control g.control ∧
    ((f.waits = true → f.saving = true) → g.waits = true → g.saving = true)
theorem KeepsField.refl (f : core.field.Field) : KeepsField f f :=
  ⟨rfl, rfl, rfl, rfl, rfl, keeps_control_refl _, id⟩
theorem KeepsField.trans (f g h : core.field.Field) (h1 : KeepsField f g) (h2 : KeepsField g h) :
    KeepsField f h := by
  obtain ⟨a1, a2, a3, a4, a5, a6, a7⟩ := h1
  obtain ⟨b1, b2, b3, b4, b5, b6, b7⟩ := h2
  exact ⟨b1.trans a1, b2.trans a2, b3.trans a3, b4.trans a4, b5.trans a5, a6.trans b6, fun h => b7 (a7 h)⟩

/-- The command is still the same one: only whether it is held may have changed. -/
def KeepsCommand (c d : core.view.Command) : Prop :=
  ∃ h, d = { c with holding := h }
theorem KeepsCommand.refl (c : core.view.Command) : KeepsCommand c c := ⟨c.holding, rfl⟩
theorem KeepsCommand.trans (a b c : core.view.Command) (h1 : KeepsCommand a b) (h2 : KeepsCommand b c) :
    KeepsCommand a c := by
  obtain ⟨x, rfl⟩ := h1; obtain ⟨y, rfl⟩ := h2; exact ⟨y, rfl⟩

/-- The same rows are there, perhaps in another order. -/
def SameRows (l m : List core.find.Row) : Prop := ∀ id, (∃ x ∈ m, x.id = id) ↔ ∃ x ∈ l, x.id = id
theorem SameRows.refl (l : List core.find.Row) : SameRows l l := fun _ => Iff.rfl
theorem SameRows.trans {l m n : List core.find.Row} (h1 : SameRows l m) (h2 : SameRows m n) :
    SameRows l n := fun id => (h2 id).trans (h1 id)

/-! ### What the engine tells, and what it has to do -/

/-- The panel must answer this. -/
def Asks : core.input.Effect → Prop
  | .Show _ | .Save _ _ | .Dropped _ | .TheirsKept _ | .Row _ | .Tab _ | .Command _ _ | .LookAgain
  | .Cancelled | .TimeUp => True
  | _ => False

/-- The question told last and the entry that waits for its answer belong together. -/
def Meets : core.input.Effect → core.engine.Then → Prop
  | .Show s, .Drawing t => s = t
  | .Show _, _ => False
  | x, .Answer => Asks x
  | _, _ => False

/-- The most that an entry can lead to before the engine waits or is done with it. -/
def weight : core.engine.Then → Nat
  | .RowTold _ _ _ _ | .Go _ | .SearchAgain _ | .TimeIsUp => 2
  | .Saved _ _ _ _ | .CommandLeads _ _ _ _ => 3
  | .SearchHome _ => 5
  | _ => 1
/-- All there is to do. What is put off counts for one more, for it must still be moved. -/
def cost (todo after : List core.engine.Then) : Nat :=
  (todo.map weight).sum + (after.map (fun t => weight t + 1)).sum
theorem cost_append (a b c d : List core.engine.Then) : cost (a ++ b) (c ++ d) = cost a c + cost b d := by
  simp only [cost, List.map_append, List.sum_append]; omega

/-- No more than `n`, if there is a limit. -/
def Within (x : Nat) : Option Nat → Prop
  | some n => x ≤ n
  | none => True

/-- What may be told: a command only if it is in `K`, a value to save only if it is in `V`. -/
def May (K : core.ids.CommandId → Prop) (V : core.ids.FieldId → core.field.Value → Prop) :
    core.input.Effect → Prop
  | .Command id _ => K id
  | .Save id v => V id v
  | _ => True
abbrev NoCommand : core.ids.CommandId → Prop := fun _ => False
abbrev NoSave : core.ids.FieldId → core.field.Value → Prop := fun _ _ => False

/-- The engine still has to let time go on. -/
def isUntil : core.engine.Then → Bool
  | .Until _ => true
  | _ => false
/-- No such entry is in the list. -/
def NoUntil (l : List core.engine.Then) : Prop := ∀ x ∈ l, isUntil x = false
@[simp] theorem noUntil_nil : NoUntil [] := by simp [NoUntil]
@[simp] theorem noUntil_cons (x l) : NoUntil (x :: l) ↔ isUntil x = false ∧ NoUntil l := by simp [NoUntil]
@[simp] theorem noUntil_app (l m) : NoUntil (l ++ m) ↔ NoUntil l ∧ NoUntil m := by
  simp only [NoUntil, List.mem_append]
  exact ⟨fun h => ⟨fun x hx => h x (Or.inl hx), fun x hx => h x (Or.inr hx)⟩, fun h x hx => hx.elim (h.1 x) (h.2 x)⟩
theorem nu_nil {t : Prop} : t → NoUntil [] := fun _ => noUntil_nil
theorem nu_true {t : Prop} {l} (h : True → NoUntil l) : t → NoUntil l := fun _ => h trivial
theorem nu_cons {t : Prop} {x l} (h : isUntil x = false) (h1 : t → NoUntil l) : t → NoUntil (x :: l) :=
  fun ht => (noUntil_cons x l).2 ⟨h, h1 ht⟩
theorem nu_app {t : Prop} {l m} (h : t → NoUntil l) (h1 : t → NoUntil m) : t → NoUntil (l ++ m) :=
  fun ht => (noUntil_app l m).2 ⟨h ht, h1 ht⟩

/-! ### What always holds -/

structure Always (q : Prop) (single : Bool) (shape : core.view.Shape) (rows : List core.find.Row)
    (fields : List core.field.Field) (question : Option core.view.Question) (shut : Bool)
    (selected : Option core.ids.RowId) (focus : core.engine.Focus) (field : Option Std.Usize)
    (edit : Option core.engine.Edit) (busy : List core.memory.OnItsWay) (free : Std.U64)
    (todo after : core.engine.stack.Todo) : Prop where
  todoOk : TodoOk todo
  afterOk : TodoOk after
  /-- The marked field exists. -/
  fieldIn : ∀ k, field = some k → k.val < fields.length
  /-- Only a marked field is edited, and never a switch. -/
  editOk : edit ≠ none → ∃ k f, field = some k ∧ fields[k.val]? = some f ∧ isSwitch f.control = false
  /-- The selected row exists. -/
  rowIn : ∀ r, selected = some r → ∃ x ∈ rows, x.id = r
  /-- The marker is not in the search while a question is open. -/
  searchOk : focus = .Search → question = none
  shutOk : shut = true → shape = .Open ∨ shape = .Narrow
  /-- What waits is also being saved. -/
  waitsOk : q → ∀ f ∈ fields, f.waits = true → f.saving = true
  /-- Saves for a service that takes one at a time do not overlap. -/
  apartOk : single = true → ∀ (i j : Nat) (a b : core.memory.OnItsWay), i ≠ j → busy[i]? = some a → busy[j]? = some b →
    a.until.val ≤ b.queued_until.val ∨ b.until.val ≤ a.queued_until.val
  freeOk : single = true → ∀ b ∈ busy, b.until.val ≤ free.val

abbrev Inv (q : Prop) (e : core.engine.Engine) : Prop :=
  Always q e.panel.single e.view.shape e.view.rows.val e.view.fields.val e.view.question e.shut e.selected
    e.focus e.field e.edit e.memory.busy.val e.memory.free_at e.todo e.after

/-- When the marker is not on a field, no field is marked and none is edited. -/
def TidyOf (focus : core.engine.Focus) (field : Option Std.Usize) (edit : Option core.engine.Edit) : Prop :=
  focus ≠ .Field → field = none ∧ edit = none
abbrev Tidy (e : core.engine.Engine) : Prop := TidyOf e.focus e.field e.edit

/-- These entries make the engine tidy again. -/
def Mends : core.engine.Then → Prop
  | .Drawing _ | .SearchAgain _ | .IntoSearch => True
  | _ => False
def LooseOf (focus : core.engine.Focus) (field : Option Std.Usize) (edit : Option core.engine.Edit)
    (todo : List core.engine.Then) : Prop :=
  TidyOf focus field edit ∨ (focus = .Search ∧ ∃ t ts, todo = t :: ts ∧ Mends t)
abbrev Loose (e : core.engine.Engine) : Prop := LooseOf e.focus e.field e.edit (todos e.todo)

/-! ### What a part of a step brings about -/

/-- The parts of the engine a change is measured by. -/
structure Still where
  panel : core.view.Panel
  now : Std.U64
  busy : List core.memory.OnItsWay
  shape : core.view.Shape
  has_page : Bool
  search : Bool
  question : Option core.view.Question
  rows : List core.find.Row
  fields : List core.field.Field
  commands : List core.view.Command
structure Seen where
  still : Still
  todo : List core.engine.Then
  after : List core.engine.Then
  out : List core.input.Effect
abbrev still (e : core.engine.Engine) : Still where
  panel := e.panel
  now := e.now
  busy := e.memory.busy.val
  shape := e.view.shape
  has_page := e.view.has_page
  search := e.view.search.isSome
  question := e.view.question
  rows := e.view.rows.val
  fields := e.view.fields.val
  commands := e.view.commands.val
abbrev seen (e : core.engine.Engine) : Seen where
  still := still e
  todo := todos e.todo
  after := todos e.after
  out := e.out.val

/-- What stays. If `k` holds, the drawing is still the same one; if `t` holds, no time has passed. -/
structure FrameOf (k t : Prop) (a b : Still) : Prop where
  panel : b.panel = a.panel
  now : t → b.now = a.now
  busy : t → ∀ x ∈ b.busy, x ∈ a.busy ∨ (a.now.val < U64.max → a.now.val < x.until.val)
  view : k → b.shape = a.shape ∧ b.has_page = a.has_page ∧ b.search = a.search ∧ b.question = a.question ∧
    SameRows a.rows b.rows
  fields : k → EachR KeepsField a.fields b.fields
  commands : k → EachR KeepsCommand a.commands b.commands
/-- Nothing was asked, and at most `n` was added to what there is to do. If `t` holds, it has nothing to do with time. -/
structure CalmOf (k t : Prop) (n : Option Nat) (C : core.input.Effect → Prop) (a b : Seen) : Prop where
  frame : FrameOf k t a.still b.still
  out : ∃ xs, b.out = a.out ++ xs ∧ ∀ x ∈ xs, ¬ Asks x ∧ C x
  todo : ∃ xs ys, b.todo = xs ++ a.todo ∧ b.after = ys ++ a.after ∧ Within (cost xs ys) n ∧
    (t → NoUntil xs) ∧ (t → NoUntil ys)
/-- Something was asked at last, and the answer to it is the next thing to come. -/
structure HaltOf (k t : Prop) (C : core.input.Effect → Prop) (a b : Seen) : Prop where
  frame : FrameOf k t a.still b.still
  out : ∃ xs x, b.out = a.out ++ (xs ++ [x]) ∧ (∀ y ∈ xs, ¬ Asks y ∧ C y) ∧ Asks x ∧ C x ∧
    ∃ e ts ys, b.todo = (e :: ts) ++ a.todo ∧ b.after = ys ++ a.after ∧ Meets x e ∧
      (t → NoUntil ts) ∧ (t → NoUntil ys)

abbrev Frame (k t : Prop) (e e' : core.engine.Engine) : Prop := FrameOf k t (still e) (still e')
abbrev Calm (k t : Prop) (n : Option Nat) (C : core.input.Effect → Prop) (e e' : core.engine.Engine) : Prop :=
  CalmOf k t n C (seen e) (seen e')
abbrev Halt (k t : Prop) (C : core.input.Effect → Prop) (e e' : core.engine.Engine) : Prop :=
  HaltOf k t C (seen e) (seen e')
/-- Either of the two. -/
abbrev Did (k t : Prop) (n : Option Nat) (C : core.input.Effect → Prop) (e e' : core.engine.Engine) : Prop :=
  Calm k t n C e e' ∨ Halt k t C e e'

theorem FrameOf.refl (k t : Prop) (a : Still) : FrameOf k t a a where
  panel := rfl
  now _ := rfl
  busy _ x hx := Or.inl hx
  view _ := ⟨rfl, rfl, rfl, rfl, SameRows.refl _⟩
  fields _ := EachR.refl KeepsField.refl _
  commands _ := EachR.refl KeepsCommand.refl _
theorem FrameOf.trans {k t : Prop} {a b c : Still} (h1 : FrameOf k t a b) (h2 : FrameOf k t b c) :
    FrameOf k t a c where
  panel := h2.panel.trans h1.panel
  now h := (h2.now h).trans (h1.now h)
  busy h x hx := by
    rcases h2.busy h x hx with h3 | h3
    · exact h1.busy h x h3
    · right; rw [h1.now h] at h3; exact h3
  view h := by
    obtain ⟨a1, a2, a3, a4, a5⟩ := h1.view h
    obtain ⟨b1, b2, b3, b4, b5⟩ := h2.view h
    exact ⟨b1.trans a1, b2.trans a2, b3.trans a3, b4.trans a4, a5.trans b5⟩
  fields h := (h1.fields h).trans KeepsField.trans (h2.fields h)
  commands h := (h1.commands h).trans KeepsCommand.trans (h2.commands h)
theorem FrameOf.mono {k t k' t' : Prop} {a b : Still} (h : FrameOf k t a b) (hk : k' → k) (ht : t' → t) :
    FrameOf k' t' a b where
  panel := h.panel
  now x := h.now (ht x)
  busy x := h.busy (ht x)
  view x := h.view (hk x)
  fields x := h.fields (hk x)
  commands x := h.commands (hk x)

theorem CalmOf.refl (k t : Prop) (n : Option Nat) (C : core.input.Effect → Prop) (a : Seen) : CalmOf k t n C a a where
  frame := FrameOf.refl k t a.still
  out := ⟨[], by simp, by simp⟩
  todo := ⟨[], [], rfl, rfl, by cases n <;> simp [Within, cost], nu_nil, nu_nil⟩
theorem Within.add {x y : Nat} {m n : Nat} {r : Option Nat} (h1 : Within x (some m)) (h2 : Within y (some n))
    (h : Within (m + n) r) : Within (x + y) r := by
  cases r <;> simp only [Within] at * <;> omega
/-- One thing after the other. -/
theorem CalmOf.trans {k t : Prop} {m n : Nat} {r : Option Nat} {C : core.input.Effect → Prop} {a b c : Seen}
    (h1 : CalmOf k t (some m) C a b) (h2 : CalmOf k t (some n) C b c) (h : Within (m + n) r) :
    CalmOf k t r C a c := by
  obtain ⟨f1, ⟨x1, a1, a2⟩, ⟨y1, z1, a3, a4, a5, a6, a7⟩⟩ := h1
  obtain ⟨f2, ⟨x2, b1, b2⟩, ⟨y2, z2, b3, b4, b5, b6, b7⟩⟩ := h2
  refine ⟨f1.trans f2, ⟨x1 ++ x2, by rw [b1, a1, List.append_assoc], ?_⟩,
    ⟨y2 ++ y1, z2 ++ z1, by rw [b3, a3, List.append_assoc], by rw [b4, a4, List.append_assoc], ?_, nu_app b6 a6, nu_app b7 a7⟩⟩
  · intro x hx; rcases List.mem_append.1 hx with hx | hx
    · exact a2 x hx
    · exact b2 x hx
  · rw [cost_append, Nat.add_comm]; exact Within.add a5 b5 h
theorem CalmOf.any {k t : Prop} {n : Option Nat} {C : core.input.Effect → Prop} {a b : Seen}
    (h : CalmOf k t n C a b) : CalmOf k t none C a b := by
  obtain ⟨f1, h1, ⟨y1, z1, a3, a4, a5, a6, a7⟩⟩ := h
  exact ⟨f1, h1, y1, z1, a3, a4, trivial, a6, a7⟩
theorem CalmOf.trans_any {k t : Prop} {m n : Option Nat} {C : core.input.Effect → Prop} {a b c : Seen}
    (h1 : CalmOf k t m C a b) (h2 : CalmOf k t n C b c) : CalmOf k t none C a c := by
  obtain ⟨f1, ⟨x1, a1, a2⟩, ⟨y1, z1, a3, a4, a5, a6, a7⟩⟩ := h1
  obtain ⟨f2, ⟨x2, b1, b2⟩, ⟨y2, z2, b3, b4, b5, b6, b7⟩⟩ := h2
  refine ⟨f1.trans f2, ⟨x1 ++ x2, by rw [b1, a1, List.append_assoc], ?_⟩,
    ⟨y2 ++ y1, z2 ++ z1, by rw [b3, a3, List.append_assoc], by rw [b4, a4, List.append_assoc], trivial, nu_app b6 a6, nu_app b7 a7⟩⟩
  intro x hx; rcases List.mem_append.1 hx with hx | hx
  · exact a2 x hx
  · exact b2 x hx
theorem CalmOf.mono {k t k' t' : Prop} {n n' : Option Nat} {C C' : core.input.Effect → Prop} {a b : Seen}
    (h : CalmOf k t n C a b) (hk : k' → k) (ht : t' → t) (hn : ∀ x, Within x n → Within x n')
    (hC : ∀ x, C x → C' x) : CalmOf k' t' n' C' a b := by
  obtain ⟨f1, ⟨x1, a1, a2⟩, ⟨y1, z1, a3, a4, a5, a6, a7⟩⟩ := h
  exact ⟨f1.mono hk ht, ⟨x1, a1, fun x hx => ⟨(a2 x hx).1, hC x (a2 x hx).2⟩⟩, y1, z1, a3, a4, hn _ a5, a6 ∘ ht, a7 ∘ ht⟩
theorem HaltOf.after {k t : Prop} {n : Option Nat} {C : core.input.Effect → Prop} {a b c : Seen}
    (h1 : CalmOf k t n C a b) (h2 : HaltOf k t C b c) : HaltOf k t C a c := by
  obtain ⟨f1, ⟨x1, a1, a2⟩, ⟨y1, z1, a3, a4, a5, a6, a7⟩⟩ := h1
  obtain ⟨f2, x2, x, b1, b2, b3, b4, e, ts, ys, b5, b6, b7, b8, b9⟩ := h2
  refine ⟨f1.trans f2, x1 ++ x2, x, by rw [b1, a1]; simp, ?_, b3, b4, e, ts ++ y1, ys ++ z1,
    by rw [b5, a3]; simp, by rw [b6, a4, List.append_assoc], b7, nu_app b8 a6, nu_app b9 a7⟩
  intro x hx; rcases List.mem_append.1 hx with hx | hx
  · exact a2 x hx
  · exact b2 x hx
theorem HaltOf.mono {k t k' t' : Prop} {C C' : core.input.Effect → Prop} {a b : Seen}
    (h : HaltOf k t C a b) (hk : k' → k) (ht : t' → t) (hC : ∀ x, C x → C' x) : HaltOf k' t' C' a b := by
  obtain ⟨f1, xs, x, b1, b2, b3, b4, e, ts, ys, b5, b6, b7, b8, b9⟩ := h
  exact ⟨f1.mono hk ht, xs, x, b1, fun y hy => ⟨(b2 y hy).1, hC y (b2 y hy).2⟩, b3, hC _ b4, e, ts, ys, b5, b6, b7, b8 ∘ ht, b9 ∘ ht⟩

/-! ## Tac -/

/-! ### The list of things to do and the list of effects, step by step -/

theorem all_nil {α : Type} {P : α → Prop} : ∀ x ∈ ([] : List α), P x := by simp
theorem all_cons {α : Type} {P : α → Prop} {a : α} {l : List α} (h1 : P a) (h2 : ∀ x ∈ l, P x) :
    ∀ x ∈ a :: l, P x := by simpa using ⟨h1, h2⟩
theorem all_app {α : Type} {P : α → Prop} {l m : List α} (h1 : ∀ x ∈ l, P x) (h2 : ∀ x ∈ m, P x) :
    ∀ x ∈ l ++ m, P x := by
  intro x hx; rcases List.mem_append.1 hx with hx | hx
  · exact h1 x hx
  · exact h2 x hx

theorem May.any {K V x} (h : May NoCommand NoSave x) : May K V x := by
  cases x <;> first | exact h.elim | trivial

theorem all_any {K V} {xs : List core.input.Effect} (h : ∀ x ∈ xs, ¬ Asks x ∧ May NoCommand NoSave x) :
    ∀ x ∈ xs, ¬ Asks x ∧ May K V x := fun x hx => ⟨(h x hx).1, (h x hx).2.any⟩
theorem out_nil {α : Type} (l : List α) : l = l ++ [] := by simp
theorem out_one {α : Type} {l m n xs : List α} {x : α} (h : n = m ++ [x]) (h1 : m = l ++ xs) :
    n = l ++ (xs ++ [x]) := by rw [h, h1, List.append_assoc]
theorem out_app {α : Type} {l m n xs ys : List α} (h : n = m ++ ys) (h1 : m = l ++ xs) :
    n = l ++ (xs ++ ys) := by rw [h, h1, List.append_assoc]
theorem add_nil' {α : Type} (l : List α) : l = [] ++ l := rfl
theorem add_one {α : Type} {l m n xs : List α} {x : α} (h : n = x :: m) (h1 : m = xs ++ l) :
    n = (x :: xs) ++ l := by rw [h, h1]; rfl
theorem add_app {α : Type} {l m n xs ys : List α} (h : n = ys ++ m) (h1 : m = xs ++ l) :
    n = (ys ++ xs) ++ l := by rw [h, h1, List.append_assoc]

theorem FrameOf.step {k t : Prop} {a b c : Still} (h2 : FrameOf True True b c) (h1 : FrameOf k t a b) :
    FrameOf k t a c := h1.trans (h2.mono (fun _ => trivial) (fun _ => trivial))
theorem FrameOf.step' {k t : Prop} {a b c : Still} (h2 : FrameOf k t b c) (h1 : FrameOf k t a b) :
    FrameOf k t a c := h1.trans h2

theorem calm_mk {k t : Prop} {n : Option Nat} {C : core.input.Effect → Prop} {a b : Seen}
    {xs : List core.input.Effect} {ys zs : List core.engine.Then} (h1 : FrameOf k t a.still b.still)
    (h2 : b.out = a.out ++ xs) (h3 : ∀ x ∈ xs, ¬ Asks x ∧ C x) (h4 : b.todo = ys ++ a.todo)
    (h5 : b.after = zs ++ a.after) (h6 : Within (cost ys zs) n)
    (h7 : t → NoUntil ys) (h8 : t → NoUntil zs) : CalmOf k t n C a b :=
  ⟨h1, ⟨xs, h2, h3⟩, ⟨ys, zs, h4, h5, h6, h7, h8⟩⟩
theorem halt_mk {k t : Prop} {C : core.input.Effect → Prop} {a b : Seen}
    {xs : List core.input.Effect} {x : core.input.Effect} {e : core.engine.Then}
    {ys zs : List core.engine.Then} (h1 : FrameOf k t a.still b.still)
    (h2 : b.out = a.out ++ (xs ++ [x])) (h3 : ∀ x ∈ xs, ¬ Asks x ∧ C x) (hx : Asks x ∧ C x)
    (h4 : b.todo = (e :: ys) ++ a.todo) (h5 : b.after = zs ++ a.after) (h6 : Meets x e)
    (h7 : t → NoUntil ys) (h8 : t → NoUntil zs) : HaltOf k t C a b :=
  ⟨h1, xs, x, h2, h3, hx.1, hx.2, e, ys, zs, h4, h5, h6, h7, h8⟩

/-! ### Changing one entry of a list -/

theorem set_opt_len {α : Type _} (s : Slice α) (i : Std.Usize) (o : Option α) :
    (s.set_opt i o).val.length = s.val.length := by
  cases o <;> simp
theorem set_keeps {α : Type} {R : α → α → Prop} (hr : ∀ x, R x x) {v : alloc.vec.Vec α} {i : Std.Usize}
    {f g : α} (h : v.val[i.val]? = some f) (hk : R f g) :
    EachR R v.val (alloc.vec.Vec.mk (v.slice.set_opt i (some g))).val := by
  simp only [vec_mk_val, slice_set_some, vec_slice_val]
  exact EachR.set hr h hk

theorem Always.fields {q single shape rows F G question shut selected focus field edit busy free todo after}
    (h : Always q single shape rows F question shut selected focus field edit busy free todo after)
    (hk : EachR KeepsField F G) :
    Always q single shape rows G question shut selected focus field edit busy free todo after where
  todoOk := h.todoOk
  afterOk := h.afterOk
  fieldIn k hf := by rw [← hk.1]; exact h.fieldIn k hf
  editOk he := by
    obtain ⟨k, f, h1, h2, h3⟩ := h.editOk he
    obtain ⟨g, h4, h5⟩ := hk.forth h2
    exact ⟨k, g, h1, h4, h5.2.2.2.2.2.1.switch.trans h3⟩
  rowIn := h.rowIn
  searchOk := h.searchOk
  shutOk := h.shutOk
  waitsOk hq g hg hw := by
    obtain ⟨k, hk1⟩ := List.getElem?_of_mem hg
    obtain ⟨f, h1, h2⟩ := hk.back hk1
    exact h2.2.2.2.2.2.2 (h.waitsOk hq f (List.mem_of_getElem? h1)) hw
  apartOk := h.apartOk
  freeOk := h.freeOk
theorem Always.newRows {q single shape R S fields question shut selected focus field edit busy free todo after}
    (h : Always q single shape R fields question shut selected focus field edit busy free todo after)
    (hk : SameRows R S) :
    Always q single shape S fields question shut selected focus field edit busy free todo after :=
  { h with rowIn := fun r hr => (hk r).2 (h.rowIn r hr) }
theorem FrameOf.newRows {k t : Prop} {a : Still} {R : List core.find.Row} (h : SameRows a.rows R) :
    FrameOf k t a { a with rows := R } where
  panel := rfl
  now _ := rfl
  busy _ x hx := Or.inl hx
  view _ := ⟨rfl, rfl, rfl, rfl, h⟩
  fields _ := EachR.refl KeepsField.refl _
  commands _ := EachR.refl KeepsCommand.refl _
theorem FrameOf.newFields {k t : Prop} {a : Still} {F : List core.field.Field} (h : EachR KeepsField a.fields F) :
    FrameOf k t a { a with fields := F } where
  panel := rfl
  now _ := rfl
  busy _ x hx := Or.inl hx
  view _ := ⟨rfl, rfl, rfl, rfl, SameRows.refl _⟩
  fields _ := h
  commands _ := EachR.refl KeepsCommand.refl _

/-- The field stays the same one. -/
macro "keeps_one" : tactic => `(tactic| (
  refine ⟨rfl, rfl, rfl, rfl, rfl, ?_, ?_⟩
  · first
    | exact keeps_control_refl _
    | assumption
    | exact KeepsControl.trans (by assumption) (by assumption)
    | exact KeepsControl.trans (by assumption) (KeepsControl.trans (by assumption) (by assumption))
  · first
    | exact id
    | exact fun _ _ => rfl
    | exact fun _ h => absurd h Bool.false_ne_true
    | exact fun _ => id))
macro "keeps" : tactic => `(tactic| repeat first
  | exact EachR.refl KeepsField.refl _
  | assumption
  | refine EachR.trans KeepsField.trans ?_ (set_keeps KeepsField.refl (by assumption) (by keeps_one))
  | refine EachR.trans KeepsField.trans ?_ (by assumption))

/-- Takes what is known apart. -/
macro "flat" : tactic => `(tactic| (casesm* CalmOf _ _ _ _ _ _, Calm _ _ _ _ _ _, Did _ _ _ _ _ _, _ ∧ _, ∃ _, _, _ ∨ _))
macro "frame" : tactic => `(tactic| repeat first
  | exact FrameOf.refl _ _ _
  | exact FrameOf.newFields (by keeps)
  | exact FrameOf.newRows (by assumption)
  | assumption
  | refine FrameOf.step (by assumption) ?_
  | refine FrameOf.step' (by assumption) ?_)
macro "outs" : tactic => `(tactic| repeat first
  | exact out_nil _
  | assumption
  | (apply out_one; assumption)
  | (apply out_app; assumption))
macro "adds" : tactic => `(tactic| repeat first
  | exact add_nil' _
  | assumption
  | (apply add_one; assumption)
  | (apply add_app; assumption))
macro "alls" : tactic => `(tactic| repeat first
  | exact all_nil
  | assumption
  | (apply all_any; assumption)
  | refine all_app ?_ ?_
  | (refine all_cons ?_ ?_; (focus (apply And.intro <;> (simp [Asks, May]; done)))))
macro "costs" : tactic => `(tactic| first
  | trivial
  | (simp only [Within, cost, weight, List.map_append, List.sum_append, List.map_cons, List.sum_cons,
      List.map_nil, List.sum_nil] at *; omega))
macro "untils" : tactic => `(tactic| repeat first
  | exact nu_nil
  | assumption
  | (apply nu_true; assumption)
  | (exact fun h => h.elim)
  | (refine nu_cons rfl ?_)
  | (refine nu_app ?_ ?_))
/-- Nothing was asked. -/
macro "calm_one" : tactic => `(tactic| (
  apply calm_mk
  · frame
  · outs
  · alls
  · adds
  · adds
  · costs
  · untils
  · untils))
macro "calm" : tactic => `(tactic| ((try flat) <;> calm_one))

theorem halt_after {k t : Prop} {C : core.input.Effect → Prop} {a b c : Seen}
    (h2 : HaltOf k t C b c) (h1 : CalmOf k t none C a b) : HaltOf k t C a c := HaltOf.after h1 h2
/-- Something was asked at last. -/
macro "halt_one" : tactic => `(tactic| (
  apply halt_mk
  · frame
  · apply out_one
    · assumption
    · outs
  · alls
  · first
    | exact ⟨trivial, trivial⟩
    | (constructor; exact trivial; assumption)
  · apply add_one
    · assumption
    · adds
  · adds
  · first
    | exact rfl
    | exact trivial
  · untils
  · untils))
macro "halt" : tactic => `(tactic| ((try flat) <;> halt_one))
/-- What was asked by the last call was asked after all the rest. -/
macro "halted" : tactic => `(tactic| (
  apply halt_after
  · first
    | assumption
    | exact HaltOf.mono (by assumption) (fun _ => trivial) (fun _ => trivial) (fun _ h => h.any)
  · calm))
macro "did_one" : tactic => `(tactic| first
  | (apply Or.inr; halted; done)
  | (apply Or.inl; calm_one; done)
  | (apply Or.inr; halt_one; done))
macro "did" : tactic => `(tactic| ((try flat) <;> did_one))

/-- Reads off what became of the engine. -/
macro "shape" : tactic => `(tactic| ((repeat apply Exists.intro); refine ⟨rfl, ?_⟩))

/-! ### What always holds, part by part -/

macro "inv_part" : tactic => `(tactic| first
  | exact Always.todoOk (by assumption) | exact Always.afterOk (by assumption)
  | assumption
  | exact Always.fieldIn (by assumption) | exact Always.editOk (by assumption)
  | exact Always.rowIn (by assumption) | exact Always.searchOk (by assumption)
  | exact Always.shutOk (by assumption) | exact Always.waitsOk (by assumption)
  | exact Always.apartOk (by assumption) | exact Always.freeOk (by assumption)
  | exact fun h => absurd rfl h
  | exact Always.fieldIn (Always.fields (by assumption) (by keeps))
  | exact Always.editOk (Always.fields (by assumption) (by keeps))
  | exact Always.waitsOk (Always.fields (by assumption) (by keeps))
  | (intro _ h; cases h; done)
  | (intro h; cases h; done)
  | exact Always.rowIn (Always.newRows (by assumption) (by assumption))
  | (intros; simp_all; done)
  | skip)
macro "inv" : tactic => `(tactic| first
  | assumption
  | (apply Always.mk <;> inv_part))
macro "tidy" : tactic => `(tactic| first
  | assumption
  | exact id
  | exact fun h => absurd rfl h
  | exact fun _ => ⟨rfl, rfl⟩)

macro "eng_one" : tactic => `(tactic| first
  | (refine T.ok ?_)
  | (guard_target =~ T _ _ _; sq_simp)
  | (sp_call; (first | (intro _ _ _; (try flat) <;> (try subst_vars)) | skip))
  | (guard_target =~ Eqs _; eqs)
  | (guard_target =~ TodoOk _; (first | assumption | exact Always.todoOk (by assumption) | exact Always.afterOk (by assumption)))
  | (guard_target =~ Always _ _ _ _ _ _ _ _ _ _ _ _ _ _ _; (inv; done))
  | (guard_target =~ T _ _ _; split))
macro "eng" : tactic => `(tactic| repeat' eng_one)

/-! ## Eng1 -/

theorem core.engine.Engine.tell.sp (self : core.engine.Engine) (x : core.input.Effect) :
    T True (core.engine.Engine.tell self x)
      (fun r => ∃ v, r = { self with out := v } ∧ v.val = self.out.val ++ [x]) := by
  unfold core.engine.Engine.tell
  sq
  rename_i v _ h
  exact ⟨v, rfl, h⟩
theorem core.engine.focus.Engine.focus_field.sp (self : core.engine.Engine) (place : Option Std.Usize) :
    T False (core.engine.focus.Engine.focus_field self place)
      (fun r => r = { self with focus := .Field, field := place, edit := none }) := T.ok rfl
theorem core.engine.focus.Engine.focus_list.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.focus_list self)
      (fun r => r = { self with focus := .List, field := none, edit := none }) := T.ok rfl
theorem core.engine.settings.Engine.focus_first_stop.sp (self : core.engine.Engine) :
    T False (core.engine.settings.Engine.focus_first_stop self)
      (fun r => ∃ p, r = { self with focus := .Field, field := p, edit := none } ∧
        ∀ k, p = some k → k.val < self.view.fields.val.length) := by
  unfold core.engine.settings.Engine.focus_first_stop
  eng
  rename_i v _ hv
  refine ⟨_, rfl, fun k hk => (hv k (List.mem_of_getElem? hk)).1⟩

theorem core.engine.settings.Engine.give_up_waiting.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.settings.Engine.give_up_waiting self)
      (fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ (Tidy self → Tidy r)) := by
  unfold core.engine.settings.Engine.give_up_waiting
  eng
  all_goals refine ⟨by inv, ?_, by tidy⟩
  all_goals calm
theorem core.memory.Memory.keep.sp (m : core.memory.Memory) (o : core.memory.Owner) (f : core.ids.FieldId)
    (v : core.field.Value) :
    T True (core.memory.Memory.keep m o f v) (fun m' => ∃ vs, m' = { m with values := vs }) :=
  T.mono (memory_keep_ok m o f v) (fun _ _ ⟨vs, h, _⟩ => ⟨vs, h⟩)
theorem core.memory.Memory.keep_tab.sp (m : core.memory.Memory) (o : core.memory.Owner) (t : core.ids.TabId) :
    T True (core.memory.Memory.keep_tab m o t) (fun m' => ∃ vs, m' = { m with tabs := vs }) := by
  unfold core.memory.Memory.keep_tab core.memory.Memory.keep_tab_loop
  refine T.bind (Q := fun r => ∃ vs, r = (m.values, m.pressed, vs, m.shut, m.query, m.folded, m.only,
    m.busy, m.free_at, m.saves, m.row, m.rest, m.stays, m.service, m.settings, m.log)) ?_ ?_
  · refine T.loop (fun x => x.1.tabs.val.length - x.2.val) (fun x => ∃ vs, x.1 = { m with tabs := vs }) _
      ⟨m.tabs, rfl⟩ ?_
    rintro ⟨m', i⟩ ⟨vs, h⟩
    dsimp only at h ⊢
    subst h
    unfold core.memory.Memory.keep_tab_loop.body
    have hl := vec_len_le vs
    eng
    all_goals first
      | exact ⟨_, rfl⟩
      | (have hi : i.val < vs.val.length := lt_vec (by assumption)
         refine ⟨⟨_, rfl⟩, ?_⟩; (try dsimp only)
         rw [next_place hi hl]; (try simp only [set_opt_len, vec_mk_val, vec_slice_val]); omega)
  · rintro _ _ ⟨vs, rfl⟩
    exact T.ok ⟨vs, rfl⟩

theorem core.memory.Memory.press.sp (m : core.memory.Memory) (o : core.memory.Owner) (c : core.ids.CommandId)
    (on : Bool) :
    T True (core.memory.Memory.press m o c on) (fun m' => ∃ vs, m' = { m with pressed := vs }) := by
  unfold core.memory.Memory.press core.memory.Memory.press_loop
  refine T.bind (Q := fun r => ∃ vs, r = (m.values, vs, m.tabs, m.shut, m.query, m.folded, m.only,
    m.busy, m.free_at, m.saves, m.row, m.rest, m.stays, m.service, m.settings, m.log)) ?_ ?_
  · refine T.loop (fun x => x.1.pressed.val.length - x.2.val) (fun x => ∃ vs, x.1 = { m with pressed := vs }) _
      ⟨m.pressed, rfl⟩ ?_
    rintro ⟨m', i⟩ ⟨vs, h⟩
    dsimp only at h ⊢
    subst h
    unfold core.memory.Memory.press_loop.body
    have hl := vec_len_le vs
    eng
    all_goals first
      | exact ⟨_, rfl⟩
      | (have hi : i.val < vs.val.length := lt_vec (by assumption)
         refine ⟨⟨_, rfl⟩, ?_⟩; (try dsimp only)
         rw [next_place hi hl]; (try simp only [set_opt_len, vec_mk_val, vec_slice_val]); omega)
  · rintro _ _ ⟨vs, rfl⟩
    exact T.ok ⟨vs, rfl⟩

/-! ### The edit -/

theorem core.engine.edit.Engine.put.sp (self : core.engine.Engine) (place : Std.Usize) (value : core.field.Value) :
    T True (core.engine.edit.Engine.put self place value) (fun r => ∃ F O,
      r = { self with view := { self.view with fields := F }, out := O } ∧
      EachR KeepsField self.view.fields.val F.val ∧ Calm True True (some 0) (May NoCommand NoSave) self r) := by
  unfold core.engine.edit.Engine.put
  eng
  all_goals shape
  all_goals refine ⟨by keeps, ?_⟩
  all_goals calm

theorem core.engine.edit.Engine.drop_edit.sp (self : core.engine.Engine) :
    T True (core.engine.edit.Engine.drop_edit self) (fun r => ∃ F O G,
      r = { self with view := { self.view with fields := F }, out := O, edit := none, gesture := G } ∧
      EachR KeepsField self.view.fields.val F.val ∧ Calm True True (some 0) (May NoCommand NoSave) self r) := by
  unfold core.engine.edit.Engine.drop_edit
  eng
  all_goals shape
  all_goals refine ⟨by keeps, ?_⟩
  all_goals calm

/-! ## Eng2 -/

theorem core.engine.draw.Engine.say_for.sp (self : core.engine.Engine) (s : core.say.Say) (t : core.say.Tone) (ms : Std.U64) :
    T False (core.engine.draw.Engine.say_for self s t ms) (fun r => ∃ w n l,
      r = { self with word := w, words := n, later := l }) := by
  unfold core.engine.draw.Engine.say_for
  eng
  all_goals exact ⟨_, _, _, rfl⟩
theorem core.engine.draw.Engine.say.sp (self : core.engine.Engine) (s : core.say.Say) (t : core.say.Tone) :
    T False (core.engine.draw.Engine.say self s t) (fun r => ∃ w n l,
      r = { self with word := w, words := n, later := l }) := by
  unfold core.engine.draw.Engine.say
  exact core.engine.draw.Engine.say_for.sp _ _ _ _
theorem core.engine.command.Engine.say_why.sp (self : core.engine.Engine) (why : Option core.ids.Label) :
    T False (core.engine.command.Engine.say_why self why) (fun r => ∃ w n l,
      r = { self with word := w, words := n, later := l }) := by
  unfold core.engine.command.Engine.say_why
  eng
  all_goals exact ⟨_, _, _, rfl⟩
theorem core.engine.edit.Engine.clear_word.sp (self : core.engine.Engine) :
    T False (core.engine.edit.Engine.clear_word self) (fun r => ∃ w, r = { self with word := w }) := by
  unfold core.engine.edit.Engine.clear_word
  eng
  all_goals exact ⟨_, rfl⟩
theorem core.engine.edit.Engine.leave.sp (self : core.engine.Engine) :
    T True (core.engine.edit.Engine.leave self) (fun r => ∃ F O G w n l,
      r = { self with view := { self.view with fields := F }, out := O, edit := none, gesture := G, word := w, words := n, later := l } ∧ EachR KeepsField self.view.fields.val F.val ∧ Calm True True (some 0) (May NoCommand NoSave) self r) := by
  unfold core.engine.edit.Engine.leave
  eng
  · have e : self.edit = none := by simp_all
    obtain ⟨_, _, _, _, _, _, _, _, _⟩ := self
    dsimp only at e; subst e
    exact ⟨_, _, _, _, _, _, rfl, EachR.refl KeepsField.refl _, CalmOf.refl _ _ _ _ _⟩
  all_goals shape
  all_goals refine ⟨by keeps, ?_⟩
  all_goals calm

theorem core.engine.draw.Engine.show.sp (q : Prop) (self : core.engine.Engine) (s : core.ids.StateId) (h : Inv q self) :
    T True (core.engine.draw.Engine.show self s) (fun r => Inv q r ∧
      (r = self ∨ ∃ t O, r = { self with todo := t, out := O } ∧ todos t = .Drawing s :: todos self.todo ∧
        Halt True True (May NoCommand NoSave) self r)) := by
  unfold core.engine.draw.Engine.show
  eng
  all_goals refine ⟨by inv, ?_⟩
  · right; shape
    refine ⟨by assumption, by halt⟩
  · first | exact Or.inl rfl | exact Or.inl trivial
theorem core.engine.draw.Engine.go.sp (q : Prop) (self : core.engine.Engine) (g : core.view.Goto) (h : Inv q self) :
    T True (core.engine.draw.Engine.go self g) (fun r => Inv q r ∧
      Did True True (some 1) (May NoCommand NoSave) self r ∧
      ∃ b m t O, r = { self with back := b, memory := m, todo := t, out := O }) := by
  unfold core.engine.draw.Engine.go
  eng
  all_goals refine ⟨by inv, by did, ⟨_, _, _, _, rfl⟩⟩
theorem core.engine.draw.Engine.fold.sp (q : Prop) (self : core.engine.Engine) (s : Bool) (h : Inv q self) :
    T False (core.engine.draw.Engine.fold self s) (fun r => Inv q r ∧
      ∃ b o, r = { self with shut := b, memory := { self.memory with shut := o } }) := by
  unfold core.engine.draw.Engine.fold
  eng
  all_goals refine ⟨by inv, ⟨_, _, rfl⟩⟩
theorem core.engine.focus.Engine.mark_search.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.mark_search self) (fun r => ∃ f c, r = { self with focus := f, search_chosen := c } ∧
      (self.view.question = none → f = .Search) ∧ (self.view.question ≠ none → f = self.focus)) := by
  unfold core.engine.focus.Engine.mark_search
  eng
  all_goals shape
  all_goals (constructor <;> first | (simp_all; done) | (intro hq; simp [hq] at *; done))
theorem core.engine.focus.Engine.focus_search.sp (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.focus_search self) (fun r => (self.view.question ≠ none ∧ r = self) ∨
      (self.view.question = none ∧ ∃ c, r = { self with focus := .Search, search_chosen := c, field := none, edit := none })) := by
  unfold core.engine.focus.Engine.focus_search
  eng
  · left; exact ⟨fun hn => by simp [hn] at *, by first | rfl | trivial⟩
  · right
    have hq : self.view.question = none := by simp_all
    have hf := (by assumption : self.view.question = none → _) hq
    subst hf
    exact ⟨hq, _, rfl⟩
theorem core.engine.focus.Engine.focus_search_at.sp (self : core.engine.Engine) (c : core.text.Selection) :
    T False (core.engine.focus.Engine.focus_search_at self c) (fun r =>
      (self.view.question ≠ none ∧ ∃ c, r = { self with search_chosen := c }) ∨
      (self.view.question = none ∧ ∃ c, r = { self with focus := .Search, search_chosen := c, field := none, edit := none })) := by
  unfold core.engine.focus.Engine.focus_search_at
  eng
  · exact Or.inl ⟨by assumption, _, rfl⟩
  · exact Or.inr ⟨by assumption, _, rfl⟩
theorem core.engine.focus.Engine.keep_search.sp (self : core.engine.Engine) (c : core.text.Selection) :
    T False (core.engine.focus.Engine.keep_search self c) (fun r => r = self ∨
      (self.view.question = none ∧ ∃ c, r = { self with focus := .Search, search_chosen := c, field := none, edit := none })) := by
  unfold core.engine.focus.Engine.keep_search
  eng
  all_goals first
    | exact Or.inl rfl
    | exact Or.inl trivial
    | exact Or.inr ⟨by assumption, _, rfl⟩
    | (exfalso; simp_all; done)
theorem core.engine.search.Engine.lost.sp (self : core.engine.Engine) :
    T False (core.engine.search.Engine.lost self) (fun r => ∃ n s,
      r = (n, { self with memory := { self.memory with settings := s } })) := by
  unfold core.engine.search.Engine.lost
  eng
  all_goals exact ⟨_, _, rfl⟩

/-! ## Eng3 -/

theorem core.text.words.sp (text : Slice Std.U32) : T True (core.text.words text) (fun _ => True) := by
  unfold core.text.words core.text.words_loop
  refine T.bind (Q := fun _ => True) ?_ ?_
  · refine T.loop (fun x => text.val.length - x.2.2.val) (fun _ => True) _ trivial ?_
    rintro ⟨a, b, i⟩ _
    dsimp only
    unfold core.text.words_loop.body
    sq
    all_goals first
      | trivial
      | (refine ⟨trivial, ?_⟩; dsimp only
         rw [next_place (lt_sl (by assumption)) (slice_len_le _)]
         have := lt_sl (by assumption : i < Slice.len text); omega)
  · rintro ⟨a, b⟩ _ _
    sq
    all_goals trivial

theorem same_ids {l m : List core.find.Row} (h : ∀ k : Nat, (l[k]?).map (·.id) = (m[k]?).map (·.id)) :
    SameRows l m := by
  have e : l.map (·.id) = m.map (·.id) := by
    apply List.ext_getElem?; intro k; simpa [List.getElem?_map] using h k
  intro id
  have h1 : (∃ x ∈ m, x.id = id) ↔ id ∈ m.map (·.id) := by simp [List.mem_map]
  have h2 : (∃ x ∈ l, x.id = id) ↔ id ∈ l.map (·.id) := by simp [List.mem_map]
  rw [h1, h2, e]
theorem core.find.sift.sp (rows : Slice core.find.Row) (a : core.find.Ask) :
    T False (core.find.sift rows a) (fun r => SameRows rows.val r.2.val) := by
  obtain ⟨n, r, h1, h2, _⟩ := sift_ok rows a
  refine Or.inl ⟨_, h1, ?_⟩
  apply same_ids
  intro k
  dsimp only
  rw [h2, List.getElem?_map]
  cases rows.val[k]? <;> rfl
theorem core.find.show_all.sp (rows : Slice core.find.Row) :
    T False (core.find.show_all rows) (fun r => SameRows rows.val r.val) := by
  unfold core.find.show_all core.find.show_all_loop
  have hl := slice_len_le rows
  refine T.loop (fun x => rows.val.length - x.2.val)
    (fun x => x.1.val.length = rows.val.length ∧
      ∀ k : Nat, (rows.val[k]?).map (·.id) = (x.1.val[k]?).map (·.id)) _ ⟨rfl, fun _ => rfl⟩ ?_
  rintro ⟨s, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  unfold core.find.show_all_loop.body
  sq
  · have : i.val < s.val.length := lt_sl (by assumption)
    have := List.getElem?_eq_none_iff.1 (by assumption : s.val[i.val]? = none)
    omega
  · rename_i r hr
    have hi : i.val < s.val.length := lt_sl (by assumption)
    refine ⟨⟨by simp only [set_opt_len]; exact h1, ?_⟩, ?_⟩
    · intro k
      dsimp only
      rw [slice_set_some, List.getElem?_set, h2 k]
      split
      · rename_i hk; subst hk
        rw [hr]; simp [hi]
      · rfl
    · dsimp only
      rw [next_place hi (slice_len_le s)]; omega
  · exact same_ids h2
theorem SameRows.perm {l m : List core.find.Row} (h : m.Perm l) : SameRows l m := fun id => by
  constructor
  · rintro ⟨x, h1, h2⟩; exact ⟨x, h.mem_iff.1 h1, h2⟩
  · rintro ⟨x, h1, h2⟩; exact ⟨x, h.mem_iff.2 h1, h2⟩

theorem core.engine.search.Engine.sift.sp (q : Prop) (self : core.engine.Engine) (quiet : Bool) (h : Inv q self) :
    T True (core.engine.search.Engine.sift self quiet) (fun r =>
      ∃ m st sc R af O, r = (m, { self with search_text := st, search_chosen := sc, view := { self.view with rows := R }, after := af, out := O }) ∧ Inv q r.2 ∧
        Calm True True (some 2) (May NoCommand NoSave) self r.2 ∧
        (quiet = false → Calm True True (some 0) (May NoCommand NoSave) self r.2)) := by
  unfold core.engine.search.Engine.sift
  refine T.bind (Q := fun r => r.1 = self) ?_ ?_
  · split <;> exact T.ok rfl
  rintro ⟨s1, rest⟩ - rfl
  dsimp only
  refine T.bind (Q := fun r => ∃ st sc, r = { s1 with search_text := st, search_chosen := sc }) ?_ ?_
  · eng
    all_goals exact ⟨_, _, rfl⟩
  rintro _ - ⟨st, sc, rfl⟩
  refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
  rintro b - -
  split
  · refine T.ok ?_
    shape
    exact ⟨by inv, by calm, fun _ => by calm⟩
  refine T.bind (Q := fun r => r.1 = s1.memory) ?_ ?_
  · eng
    all_goals rfl
  rintro ⟨m, looked⟩ - hm
  dsimp only at hm; subst hm
  dsimp only
  refine T.bind (Q := fun r => SameRows s1.view.rows.val r.val) ?_ ?_
  · eng
    · exact SameRows.perm (by assumption)
    · exact SameRows.refl _
  intro v _ hv
  cases quiet
  · simp only [Bool.false_eq_true, if_false]
    eng
    all_goals
      have hr : SameRows s1.view.rows.val _ := SameRows.trans hv (by assumption)
      shape
      exact ⟨by inv, by calm, fun _ => by calm⟩
  · simp only [if_true]
    split
    all_goals
      split
      all_goals
        sq_simp
        refine T.bind (T.of (core.find.sift.sp _ _)) ?_
        rintro ⟨shown, s2⟩ - hr2
        have hr : SameRows s1.view.rows.val _ := SameRows.trans hv hr2
        eng
        all_goals
          shape
          exact ⟨by inv, by calm, by simp⟩

/-! ## Eng4 -/

theorem core.engine.search.Engine.pick_row.sp (q : Prop) (self : core.engine.Engine) (row : core.ids.RowId)
    (to' : core.engine.Focus) (h : Inv q self) :
    T True (core.engine.search.Engine.pick_row self row to') (fun r => Inv q r ∧
      (r = self ∨ (Halt True True (May NoCommand NoSave) self r ∧ r.edit = none ∧ r.focus = self.focus ∧
        r.field = self.field))) := by
  unfold core.engine.search.Engine.pick_row
  refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
  intro o _ ho
  cases o with
  | none => exact T.ok ⟨h, Or.inl rfl⟩
  | some place =>
    obtain ⟨x, hx, hid⟩ := ho place rfl
    have hsel : ∀ r, some row = some r → ∃ x ∈ self.view.rows.val, x.id = r := by
      intro r hr; cases hr; exact ⟨x, List.mem_of_getElem? hx, hid⟩
    clear ho
    dsimp only
    refine T.bind (T.of (core.engine.search.Engine.row_leads_to.sp _ _)) ?_
    intro leads _ _
    refine T.bind (core.engine.edit.Engine.leave.sp self) ?_
    rintro _ - ⟨F, O, G, w, n, l, rfl, hF, hc⟩
    refine T.bind (T.of (core.engine.search.Engine.lost.sp _)) ?_
    rintro _ - ⟨waited, s, rfl⟩
    dsimp only
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro left _ _
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    rintro ⟨v, v1, o1, b1⟩ _ _
    dsimp only
    refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 2) (May NoCommand NoSave) self r ∧
      r.edit = none ∧ r.focus = self.focus ∧ r.field = self.field) ?_ ?_
    · eng
      all_goals exact ⟨by inv, by calm, by first | rfl | assumption, by first | rfl | assumption, by first | rfl | assumption⟩
    rintro self3 - ⟨hi, hc3, he, hf, hd⟩
    clear hc hF
    eng
    refine ⟨by inv, Or.inr ⟨by halt, he, hf, hd⟩⟩


theorem core.engine.search.Engine.leave_for_search.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.search.Engine.leave_for_search self) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧
      (self.focus = .Search → r.field = none ∧ r.edit = none) ∧ (self.focus ≠ .Search → r = self)) := by
  unfold core.engine.search.Engine.leave_for_search
  eng
  all_goals refine ⟨by inv, by calm, by first | exact trivial | rfl | assumption, ?_, ?_⟩
  all_goals first | exact trivial | (intro hs; first | exact ⟨rfl, rfl⟩ | rfl | (exfalso; simp_all; done))

/-! ## Eng5 -/

theorem leave_none {self : core.engine.Engine} (h : self.edit = none) :
    core.engine.edit.Engine.leave self = ok self := by
  unfold core.engine.edit.Engine.leave
  simp [core.option.Option.is_none, h]
theorem leave_for_search_none {self : core.engine.Engine} (h : self.edit = none) :
    T False (core.engine.search.Engine.leave_for_search self) (fun r => ∃ d, r = { self with field := d } ∧
      (self.focus = .Search → d = none) ∧ (self.focus ≠ .Search → d = self.field)) := by
  unfold core.engine.search.Engine.leave_for_search
  rw [leave_none h]
  eng
  · refine ⟨_, rfl, fun _ => rfl, fun hn => ?_⟩
    exfalso; simp_all
  · refine ⟨_, rfl, fun hn => ?_, fun _ => rfl⟩
    exfalso; simp_all

/-- What a search ends with when something was found: the first row is chosen, and the marked field is left. -/
def pickTail (self1 : core.engine.Engine) : Result core.engine.Engine := do
  let o ← core.engine.focus.Engine.first_row self1
  let o1 ← core.engine.focus.Engine.row_id self1 o
  let self2 ←
    match o1 with
    | none => ok self1
    | some first =>
      do
      let (m, best) ←
        if self1.panel.ranked
        then
          do
          let b ← alloc.vec.Vec.is_empty self1.memory.query
          ok (self1.memory, ¬ b)
        else ok (self1.memory, false)
      let b ←
        core.engine.focus.Engine.selected_hidden { self1 with memory := m }
      if b
      then
        core.engine.search.Engine.pick_row { self1 with memory := m } first
          self1.focus
      else
        if best
        then
          let b1 ←
            core.plain.is core.ids.RowId.Insts.CoreCmpPartialEqRowId
              core.ids.RowId.Insts.CoreMarkerCopy self1.selected first
          if b1
          then ok { self1 with memory := m }
          else
            core.engine.search.Engine.pick_row { self1 with memory := m }
              first self1.focus
        else ok { self1 with memory := m }
  let self3 ← core.engine.search.Engine.leave_for_search self2
  ok { self3 with memory := { self3.memory with stays := self3.selected } }

theorem pickTail.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self ∨ self.focus = .Search) :
    T True (pickTail self) (fun r => Inv q r ∧ Did True True (some 0) (May NoCommand NoSave) self r ∧
      r.focus = self.focus ∧ Tidy r) := by
  unfold pickTail
  refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
  intro o _ _
  refine T.bind (T.of (core.engine.focus.Engine.row_id.sp _ _)) ?_
  intro o1 _ _
  refine T.bind (Q := fun r => r = self ∨ (Inv q r ∧ Halt True True (May NoCommand NoSave) self r ∧ r.edit = none ∧ r.focus = self.focus ∧
        r.field = self.field)) ?_ ?_
  · cases o1 with
    | none => exact T.ok (Or.inl rfl)
    | some first =>
      refine T.bind (Q := fun r => r.1 = self.memory) ?_ ?_
      · eng
        all_goals rfl
      rintro ⟨m, best⟩ - hm
      dsimp only at hm; subst hm
      simp only [uncurry_any]
      have key : T True (core.engine.search.Engine.pick_row self first self.focus) (fun r => r = self ∨ (Inv q r ∧ Halt True True (May NoCommand NoSave) self r ∧ r.edit = none ∧ r.focus = self.focus ∧
        r.field = self.field)) := by
        refine T.mono (core.engine.search.Engine.pick_row.sp q self first self.focus h) ?_
        rintro r - ⟨h1, h2 | h2⟩
        · exact Or.inl h2
        · exact Or.inr ⟨h1, h2⟩
      refine T.bind (T.of (core.engine.focus.Engine.selected_hidden.sp _)) ?_
      intro b _ _
      split
      · exact key
      split
      · refine T.bind (Q := fun _ => True) ?_ ?_
        · eng
          all_goals trivial
        intro b1 _ _
        split
        · exact T.ok (Or.inl rfl)
        · exact key
      · exact T.ok (Or.inl rfl)
  rintro self2 - (rfl | ⟨hi, hh, he, hf, hd⟩)
  · refine T.bind (core.engine.search.Engine.leave_for_search.sp q self2 h) ?_
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    refine T.ok ⟨by inv, Or.inl (by calm), h3, ?_⟩
    intro hn
    by_cases hs : self2.focus = .Search
    · exact h4 hs
    · have := h5 hs; subst this
      rcases ht with ht | ht
      · exact ht hn
      · exact absurd ht hs
  · refine T.bind (T.of (leave_for_search_none he)) ?_
    rintro _ - ⟨d, rfl, h1, h2⟩
    have hd2 : ∀ k, d = some k → k.val < self2.view.fields.val.length := by
      intro k hk
      by_cases hs : self2.focus = .Search
      · rw [h1 hs] at hk; cases hk
      · rw [h2 hs] at hk; exact hi.fieldIn k hk
    refine T.ok ⟨by inv, Or.inr hh, hf, ?_⟩
    intro hn
    refine ⟨?_, he⟩
    by_cases hs : self2.focus = .Search
    · exact h1 hs
    · show d = none
      rw [h2 hs, hd]
      rcases ht with ht | ht
      · exact (ht (hf ▸ hn)).1
      · exact absurd (hf.trans ht) hs

theorem core.engine.search.Engine.search_now.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self)
    (ht : Tidy self ∨ self.focus = .Search) :
    T True (core.engine.search.Engine.search_now self) (fun r => Inv q r ∧
      Did True True (some 1) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ Loose r) := by
  unfold core.engine.search.Engine.search_now
  refine T.bind (Q := fun r => Inv q r.2 ∧ Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧
    r.2.focus = self.focus ∧ (Tidy r.2 ∨ r.2.focus = .Search)) ?_ ?_
  · refine T.mono (core.engine.search.Engine.sift.sp q self false h) ?_
    rintro _ - ⟨m, st, sc, R, af, O, rfl, hi, -, hc⟩
    exact ⟨hi, hc rfl, rfl, ht⟩
  rintro ⟨shown, s1⟩ - ⟨hi, hc, hf, ht1⟩
  dsimp only at hi hc hf ht1
  simp only [uncurry_any]
  have key := pickTail.sp q s1 hi ht1
  have key2 : T True (pickTail s1) (fun r => Inv q r ∧
      Did True True (some 1) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ Loose r) := by
    refine T.mono key ?_
    rintro r - ⟨h1, h2, h3, h4⟩
    refine ⟨h1, ?_, h3.trans hf, Or.inl h4⟩
    rcases h2 with h2 | h2
    · exact Or.inl (hc.trans h2 (by simp [Within]))
    · exact Or.inr (HaltOf.after hc h2)
  clear key
  split
  · exact key2
  · refine T.bind (T.of (core.engine.focus.Engine.facts.sp _)) ?_
    intro o _ _
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro stays _ _
    split
    · split
      · exact key2
      · refine T.bind (T.of (core.memory.Memory.searching.sp _)) ?_
        intro b _ _
        split
        · refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
          intro b1 _ _
          split
          · exact key2
          · refine T.bind (core.engine.stack.Todo.push.sp _ _ hi.todoOk) ?_
            rintro t - ⟨h1, h2⟩
            refine T.mono (core.engine.draw.Engine.show.sp q _ _ (by inv)) ?_
            rintro r - ⟨h3, h4⟩
            refine ⟨h3, ?_, ?_, ?_⟩
            · rcases h4 with rfl | ⟨t', O, rfl, h5, h6⟩ <;> did
            · rcases h4 with rfl | ⟨t', O, rfl, h5, h6⟩ <;> exact hf
            · rcases ht1 with ht1 | ht1
              · rcases h4 with rfl | ⟨t', O, rfl, h5, h6⟩ <;> exact Or.inl ht1
              · rcases h4 with rfl | ⟨t', O, rfl, h5, h6⟩
                · exact Or.inr ⟨ht1, _, _, h2, trivial⟩
                · exact Or.inr ⟨ht1, _, _, h5, trivial⟩
        · exact key2
    · exact key2

/-! ## Eng6 -/

/-- What may be told to be saved: a value that one of these fields may hold and does not call wrong. -/
def MaySave (F : List core.field.Field) : core.ids.FieldId → core.field.Value → Prop := fun id v =>
  ∃ f ∈ F, f.id = id ∧ ∃ g, KeepsField f g ∧ core.field.Control.value g.control = ok v ∧
    core.field.Field.wrong g = ok false
theorem MaySave.back {F G : List core.field.Field} (h : EachR KeepsField F G) {id v} (hs : MaySave G id v) :
    MaySave F id v := by
  obtain ⟨f, hf, h1, g, h2, h3, h4⟩ := hs
  obtain ⟨k, hk⟩ := List.getElem?_of_mem hf
  obtain ⟨f', h5, h6⟩ := h.back hk
  exact ⟨f', List.mem_of_getElem? h5, h6.1.symm.trans h1, g, h6.trans _ _ _ h2, h3, h4⟩
theorem MaySave.of {F : List core.field.Field} {k : Nat} {f g : core.field.Field} {v : core.field.Value}
    (h : F[k]? = some f) (hk : KeepsField f g) (hv : core.field.Control.value g.control = ok v)
    (hw : core.field.Field.wrong g = ok false) : MaySave F f.id v :=
  ⟨f, List.mem_of_getElem? h, rfl, g, hk, hv, hw⟩
theorem May.save {K} {F G : List core.field.Field} (h : EachR KeepsField F G) {x}
    (hx : May K (MaySave G) x) : May K (MaySave F) x := by
  cases x <;> first | exact hx.back h | exact hx

theorem core.engine.search.Engine.search_home.sp (q : Prop) (self : core.engine.Engine) (lost : Option core.say.Left)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.search_home self lost) (fun r => Inv q r ∧
      Did True True (some 4) (May NoCommand NoSave) self r ∧ Loose r) := by
  unfold core.engine.search.Engine.search_home
  refine T.bind (Q := fun r => ∃ a, r = { self with after := a } ∧ Inv q r ∧
    Calm True True (some 2) (May NoCommand NoSave) self r) ?_ ?_
  · eng
    all_goals exact ⟨_, rfl, by inv, by calm⟩
  rintro _ - ⟨a, rfl, hi, hc⟩
  refine T.bind (T.of (core.engine.focus.Engine.mark_search.sp _)) ?_
  rintro _ - ⟨f, c, rfl, h1, h2⟩
  have hf : f = .Search ∨ f = self.focus := by
    by_cases hq : self.view.question = none
    · exact Or.inl (h1 hq)
    · exact Or.inr (h2 hq)
  have ht1 : TidyOf f self.field self.edit ∨ f = .Search := by
    rcases hf with hf | hf
    · exact Or.inr hf
    · exact Or.inl (hf ▸ ht)
  have hs : f = .Search → self.view.question = none := by
    intro hs
    by_cases hq : self.view.question = none
    · exact hq
    · exact h.searchOk ((h2 hq).symm.trans hs)
  clear h1 h2 hf
  have hi2 : Inv q { self with after := a, focus := f, search_chosen := c } := by inv
  refine T.bind (T.of (core.plain.is.sp _ _ _ _ (by eqs))) ?_
  intro b _ _
  split
  · refine T.bind (T.of (core.memory.Memory.searching.sp _)) ?_
    intro had _ _
    refine T.bind (core.engine.stack.Todo.push.sp _ _ hi2.todoOk) ?_
    rintro t - ⟨h3, h4⟩
    refine T.bind (T.of (core.engine.search.Engine.home_after_nothing.sp _)) ?_
    intro si _ _
    refine T.mono (core.engine.draw.Engine.show.sp q _ _ (by inv)) ?_
    rintro r - ⟨h5, h6⟩
    refine ⟨h5, ?_, ?_⟩
    · rcases h6 with rfl | ⟨t', O, rfl, h7, h8⟩ <;> did
    · rcases ht1 with ht1 | ht1 <;> rcases h6 with rfl | ⟨t', O, rfl, h7, h8⟩
      · exact Or.inl ht1
      · exact Or.inl ht1
      · exact Or.inr ⟨ht1, _, _, h4, trivial⟩
      · exact Or.inr ⟨ht1, _, _, h7, trivial⟩
  · refine T.mono (core.engine.search.Engine.search_now.sp q _ hi2 ht1) ?_
    rintro r - ⟨h5, h6, -, h7⟩
    exact ⟨h5, by did, h7⟩

theorem core.engine.search.Engine.look_up.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.look_up self) (fun r => Inv q r ∧
      Did True True none (May NoCommand NoSave) self r ∧ Loose r) := by
  unfold core.engine.search.Engine.look_up
  refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
  intro b _ _
  split
  · refine T.bind (T.of (core.engine.search.Engine.home_after_settings.sp _)) ?_
    intro to' _ _
    refine T.bind (T.of (core.engine.search.Engine.lost.sp _)) ?_
    rintro _ - ⟨n, s, rfl⟩
    simp only [uncurry_any]
    refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
    rintro t - ⟨h3, h4⟩
    refine T.mono (core.engine.draw.Engine.show.sp q _ _ (by inv)) ?_
    rintro r - ⟨h5, h6⟩
    refine ⟨h5, ?_, ?_⟩
    · rcases h6 with rfl | ⟨t', O, rfl, h7, h8⟩ <;> did
    · rcases h6 with rfl | ⟨t', O, rfl, h7, h8⟩ <;> exact Or.inl ht
  · refine T.mono (core.engine.search.Engine.search_home.sp q _ _ (by inv) ht) ?_
    rintro r - ⟨h5, h6, h7⟩
    exact ⟨h5, by did, h7⟩

theorem core.engine.edit.shown_kind.sp (v : core.field.Value) :
    T False (core.engine.edit.shown_kind v) (fun _ => True) := by
  unfold core.engine.edit.shown_kind
  eng
  all_goals trivial
theorem core.engine.edit.Engine.commit_from.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize)
    (before : Option core.field.Value) (h : Inv q self) :
    T True (core.engine.edit.Engine.commit_from self place before) (fun r => Inv q r ∧
      Did True True none (May NoCommand (MaySave self.view.fields.val)) self r ∧ r.focus = self.focus ∧
      r.field = self.field ∧ r.edit = self.edit) := by
  unfold core.engine.edit.Engine.commit_from
  sq_simp
  cases hf : self.view.fields.val[place.val]? with
  | none =>
    eng
    exact ⟨by inv, by did, rfl, rfl, rfl⟩
  | some f =>
    dsimp only
    split
    · eng
      exact ⟨by inv, by did, rfl, rfl, rfl⟩
    refine T.bind (T.of (core.field.Field.wrong.sp _)) ?_
    intro w hw _
    split
    · eng
      all_goals exact ⟨by inv, by did, rfl, rfl, rfl⟩
    have hw' : w = false := by simp_all
    subst hw'
    refine T.bind (T.of (core.field.Control.value.sp _)) ?_
    intro value hv _
    have hm : MaySave self.view.fields.val f.id value := MaySave.of hf (KeepsField.refl f) hv hw
    have hk : EachR KeepsField self.view.fields.val (alloc.vec.Vec.mk (self.view.fields.slice.set_opt place (some { f with failed := none, good := none }))).val := by keeps
    revert hk
    generalize alloc.vec.Vec.mk (self.view.fields.slice.set_opt place (some { f with failed := none, good := none })) = F
    intro hk
    refine T.bind (T.of (core.engine.focus.Engine.owner_of.sp _ _)) ?_
    intro owner _ _
    refine T.bind (Q := fun m => ∃ vs, m = { self.memory with values := vs }) ?_ ?_
    · eng
      all_goals exact ⟨_, rfl⟩
    rintro _ - ⟨vs, rfl⟩
    refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
    intro b1 _ _
    refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 2) (May NoCommand NoSave) self r ∧
        r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) ?_ ?_
    · eng
      all_goals (try dsimp only at *)
      all_goals exact ⟨by inv, by calm, rfl, rfl, rfl⟩
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    eng
    refine ⟨by inv, Or.inr ?_, h3, h4, h5⟩
    halt

/-! ## Eng7b -/

theorem core.engine.edit.Engine.enter.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) :
    T True (core.engine.edit.Engine.enter self place) (fun r => Inv q r.2 ∧
      Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧ (r.1 = false → r.2 = self) ∧
      (r.1 = true → r.2.focus = .Field ∧ r.2.field = some place ∧ place.val < self.view.fields.val.length)) := by
  unfold core.engine.edit.Engine.enter
  refine T.bind (T.of (core.engine.focus.Engine.is_ready.sp _ _)) ?_
  intro b _ hb
  split
  swap
  · exact T.ok ⟨h, CalmOf.refl _ _ _ _ _, fun _ => rfl, fun h => by cases h⟩
  replace hb := hb (by assumption)
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r) ?_ ?_
  · eng
    all_goals exact ⟨by inv, by first | exact CalmOf.refl _ _ _ _ _ | calm⟩
  rintro s1 - ⟨hi, hc⟩
  have hlen : place.val < s1.view.fields.val.length := (hc.frame.fields trivial).1 ▸ hb
  refine T.bind (T.of (core.engine.edit.Engine.clear_word.sp _)) ?_
  rintro _ - ⟨w, rfl⟩
  sq_simp
  cases hf : s1.view.fields.val[place.val]? with
  | none => exact absurd hf (by simp [hlen])
  | some f =>
    refine T.bind (T.of (core.field.Control.is_switch.sp _)) ?_
    intro sw _ hsw
    split
    · refine T.ok ?_
      have hk : EachR KeepsField s1.view.fields.val (alloc.vec.Vec.mk (s1.view.fields.slice.set_opt place (some f))).val := by keeps
      have hF := Always.fields hi hk
      have hc2 : Calm True True (some 0) (May NoCommand NoSave) s1 { s1 with view := { s1.view with fields := alloc.vec.Vec.mk (s1.view.fields.slice.set_opt place (some f)) }, word := w, focus := .Field, field := some place, edit := none } := by
        clear hc
        calm
      refine ⟨?_, hc.trans hc2 (by simp [Within]), (fun h => by cases h), fun _ => ⟨rfl, rfl, hb⟩⟩
      apply Always.mk <;> inv_part
    · have hk : EachR KeepsField s1.view.fields.val (alloc.vec.Vec.mk (s1.view.fields.slice.set_opt place (some { f with fresh := true }))).val := by keeps
      have hF := Always.fields hi hk
      refine T.bind (T.of (core.field.Field.last_good.sp _)) ?_
      intro before _ _
      refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro mixed _ _
      refine T.bind (push_sp _ _) ?_
      intro v _ hv
      refine T.ok ?_
      have hc2 : Calm True True (some 0) (May NoCommand NoSave) s1 { s1 with view := { s1.view with fields := alloc.vec.Vec.mk (s1.view.fields.slice.set_opt place (some { f with fresh := true })) }, word := w, focus := .Field, field := some place, edit := some { before, mixed }, out := v } := by
        clear hc
        calm
      refine ⟨?_, hc.trans hc2 (by simp [Within]), (fun h => by cases h), fun _ => ⟨rfl, rfl, hb⟩⟩
      apply Always.mk <;> inv_part

/-! ## Eng8c -/

theorem T.loopW {α β γ : Type _} {b : Prop} {r : γ → γ → Prop} (wf : WellFounded r) (measure : α → γ) (inv : α → Prop) (post : β → Prop)
    {body : α → Result (ControlFlow α β)} {x : α} (hInv : inv x)
    (hBody : ∀ x, inv x → T b (body x) (fun | done y => post y | cont x' => inv x' ∧ r (measure x') (measure x))) :
    T b (Aeneas.Std.loop body x) post := by
  suffices ∀ n x, measure x = n → inv x → T b (Aeneas.Std.loop body x) post from this _ x rfl hInv
  intro n
  induction n using wf.induction with
  | _ n ih =>
    intro x hm hi
    unfold Aeneas.Std.loop
    refine T.bind (hBody x hi) ?_
    intro r _ hr
    cases r with
    | done y => exact T.ok hr
    | cont x' => exact ih _ (hm ▸ hr.2) x' rfl hr.1

/-- The save that is due first. -/
theorem first_done_all (busy : Slice core.memory.OnItsWay) :
    T False (core.engine.clock.first_done busy) (fun r => (r = none → busy.val = []) ∧
      ∀ t i, r = some (t, i) → ∃ b, busy.val[i.val]? = some b ∧ t = b.until ∧ ∀ x ∈ busy.val, t.val ≤ x.until.val) := by
  unfold core.engine.clock.first_done core.engine.clock.first_done_loop
  unfold core.engine.clock.first_done_loop.body
  refine T.loop (fun x => (busy.val).length - x.2.2.val) (fun x => x.2.2.val ≤ busy.val.length ∧
      (x.1 = none → x.2.2.val = 0) ∧
      ∀ t i, x.1 = some (t, i) → ∃ b, busy.val[i.val]? = some b ∧ t = b.until ∧ ∀ (j : Nat) y, j < x.2.2.val → busy.val[j]? = some y → t.val ≤ y.until.val)
    _ ⟨by simp, by simp, by simp⟩ ?_
  rintro ⟨a, n, i⟩ ⟨h0, h1, h2⟩
  dsimp only at h0 h1 h2 ⊢
  split
  swap
  · refine T.ok ⟨?_, ?_⟩
    · intro ha
      have := h1 ha
      have hl : ¬ i.val < busy.val.length := by simpa using (by assumption : ¬ i < busy.len)
      exact List.length_eq_zero_iff.1 (by omega)
    · intro t k ha
      obtain ⟨b, h3, h4, h5⟩ := h2 t k ha
      refine ⟨b, h3, h4, ?_⟩
      intro x hx
      obtain ⟨j, hj⟩ := List.getElem?_of_mem hx
      have hl : ¬ i.val < busy.val.length := by simpa using (by assumption : ¬ i < busy.len)
      exact h5 j x (by have := lt_got hj; omega) hj
  have hl : i.val < busy.val.length := lt_sl (by assumption)
  have hl2 := slice_len_le busy
  have hn := usize_add_one i
  sq_simp
  obtain ⟨b, hb⟩ : ∃ b, busy.val[i.val]? = some b := ⟨_, List.getElem?_eq_getElem hl⟩
  rw [hb]
  (try dsimp only)
  (try sq_simp)
  refine T.bind (Q := fun p => p.2.1 = b ∧ p.1 = a ∧ (p.2.2 = true → ∀ t k, a = some (t, k) → b.until.val ≤ t.val) ∧
      (p.2.2 = false → ∃ t k, a = some (t, k) ∧ t.val ≤ b.until.val)) ?_ ?_
  · split
    · exact T.ok ⟨rfl, rfl, by simp, by simp⟩
    · rename_i p
      obtain ⟨t, k⟩ := p
      sq_simp
      refine T.bind (Q := fun f => (f = true → b.until.val ≤ t.val) ∧ (f = false → t.val ≤ b.until.val)) ?_ ?_
      · split
        · exact T.ok ⟨fun _ => by scalar_tac, by simp⟩
        split
        · refine T.ok ⟨fun _ => by scalar_tac, fun _ => by scalar_tac⟩
        · exact T.ok ⟨by simp, fun _ => by scalar_tac⟩
      rintro f - ⟨h3, h4⟩
      refine T.ok ⟨rfl, rfl, ?_, ?_⟩
      · intro hf t' k' he; cases he; exact h3 hf
      · intro hf; exact ⟨t, k, rfl, h4 hf⟩
  rintro ⟨a', b', f⟩ - ⟨h3, h4, h5, h6⟩
  dsimp only at h3 h4 h5 h6
  subst h3; subst h4
  simp only [uncurry_any]
  split
  · rename_i hf
    sq_simp
    refine T.ok ?_
    simp only [going_cont]
    refine ⟨⟨by omega, by simp, ?_⟩, by omega⟩
    intro t k he
    cases he
    refine ⟨b', hb, rfl, ?_⟩
    intro j y hj hy
    by_cases hji : j = i.val
    · subst hji; rw [hb] at hy; cases hy; exact Nat.le_refl _
    · cases ha : a' with
      | none => have := h1 ha; omega
      | some p =>
        obtain ⟨t, k⟩ := p
        obtain ⟨c, h7, h8, h9⟩ := h2 t k ha
        exact Nat.le_trans (h5 hf t k ha) (h9 j y (by omega) hy)
  · rename_i hf
    obtain ⟨t0, k0, h7, h8⟩ := h6 (by simpa using hf)
    sq_simp
    refine T.ok ?_
    simp only [going_cont]
    refine ⟨⟨by omega, by simp [h7], ?_⟩, by omega⟩
    intro t k he
    obtain ⟨c, h9, h10, h11⟩ := h2 t k he
    refine ⟨c, h9, h10, ?_⟩
    intro j y hj hy
    by_cases hji : j = i.val
    · subst hji; rw [hb] at hy; cases hy; rw [h7] at he; cases he; exact h8
    · exact h11 j y (by omega) hy

theorem first_begun_all (busy : Slice core.memory.OnItsWay) :
    T False (core.engine.clock.first_begun busy) (fun r => ∀ t, r = some t → ∃ b ∈ busy.val, b.begun = false ∧ t = b.queued_until) := by
  unfold core.engine.clock.first_begun core.engine.clock.first_begun_loop
  unfold core.engine.clock.first_begun_loop.body
  refine T.scan2 (busy.val).length (slice_len_le _) (fun r => ∀ t, r = some t → ∃ b ∈ busy.val, b.begun = false ∧ t = b.queued_until) (by simp) ?_
  intro a i ha
  dsimp only
  split
  swap
  · exact T.ok ha
  have hl : i.val < busy.val.length := lt_sl (by assumption)
  sq_simp
  obtain ⟨b, hb⟩ : ∃ b, busy.val[i.val]? = some b := ⟨_, List.getElem?_eq_getElem hl⟩
  rw [hb]
  (try dsimp only)
  (try sq_simp)
  refine T.bind (Q := fun p => p.1 = b) ?_ ?_
  · split <;> exact T.ok rfl
  rintro ⟨b1, f⟩ - h1
  dsimp only at h1; subst h1
  simp only [uncurry_any]
  split
  · sq_simp
    exact T.ok ⟨ha, hl, rfl⟩
  · split
    · sq_simp
      refine T.ok ⟨?_, hl, rfl⟩
      intro t ht; cases ht
      exact ⟨b1, List.mem_of_getElem? hb, by simp_all, rfl⟩
    · sq_simp
      exact T.ok ⟨ha, hl, rfl⟩

/-- What is due, at a time that is not before now. -/
def IsDue (e : core.engine.Engine) (t : Std.U64) : core.engine.clock.Due → Prop
  | .Begun => ∃ b ∈ e.memory.busy.val, b.begun = false ∧ b.queued_until.val ≤ t.val
  | .Done i => i.val < e.memory.busy.val.length
  | .Word => e.word ≠ none
  | .Second => ∃ c, e.counting = some c ∧ c.ended = false
theorem due_all (self : core.engine.Engine) :
    T False (core.engine.clock.Engine.due self) (fun r => (r = none → self.memory.busy.val = []) ∧
      ∀ t d, r = some (t, d) → IsDue self t d ∧ self.now.val ≤ t.val ∧
        (self.now.val < t.val → ∀ b ∈ self.memory.busy.val, t.val ≤ b.until.val)) := by
  unfold core.engine.clock.Engine.due
  let G : Option (Std.U64 × core.engine.clock.Due) → Prop := fun r => (r = none → self.memory.busy.val = []) ∧
      ∀ t d, r = some (t, d) → IsDue self t d ∧ ∀ b ∈ self.memory.busy.val, t.val ≤ b.until.val
  have he : ∀ r t d, G r → IsDue self t d → T False (core.engine.clock.earlier r t d) G := by
    intro r t d hr hd
    unfold core.engine.clock.earlier
    cases r with
    | none =>
      refine T.ok ⟨by simp, ?_⟩
      intro t' d' h; cases h
      exact ⟨hd, by rw [hr.1 rfl]; simp⟩
    | some p =>
      obtain ⟨t0, d0⟩ := p
      sq_simp
      split
      · exact T.ok hr
      · refine T.ok ⟨by simp, ?_⟩
        intro t' d' h; cases h
        refine ⟨hd, fun b hb => ?_⟩
        have := (hr.2 t0 d0 rfl).2 b hb
        scalar_tac
  dsimp only
  refine T.bind (first_done_all _) ?_
  rintro o - ⟨h1, h2⟩
  simp only [vec_deref, vec_slice_val] at h1 h2
  refine T.bind (Q := G) ?_ ?_
  · split
    · exact T.ok ⟨fun _ => h1 rfl, by simp⟩
    · rename_i p
      obtain ⟨t, i⟩ := p
      obtain ⟨b, h3, h4, h5⟩ := h2 t i rfl
      refine T.ok ⟨by simp, ?_⟩
      intro t' d' h; cases h
      exact ⟨lt_got h3, h5⟩
  intro b1 _ g1
  refine T.bind (first_begun_all _) ?_
  intro o1 _ h3
  simp only [vec_deref, vec_slice_val] at h3
  refine T.bind (Q := G) ?_ ?_
  · split
    · exact T.ok g1
    · obtain ⟨b, h4, h5, h6⟩ := h3 _ rfl
      exact he _ _ _ g1 ⟨b, h4, h5, by rw [h6]⟩
  intro b2 _ g2
  refine T.bind (Q := G) ?_ ?_
  · split
    · exact T.ok g2
    · exact he _ _ _ g2 (by simp [IsDue, *])
  intro b3 _ g3
  refine T.bind (Q := G) ?_ ?_
  · split
    · exact T.ok g3
    · split
      · exact T.ok g3
      · exact he _ _ _ g3 ⟨_, by assumption, by simp_all⟩
  intro b4 _ g4
  cases b4 with
  | none => exact T.ok ⟨g4.1, by simp⟩
  | some p =>
    obtain ⟨t, d⟩ := p
    obtain ⟨h7, h8⟩ := g4.2 t d rfl
    sq_simp
    split
    · rename_i hlt
      refine T.ok ⟨by simp, ?_⟩
      intro t' d' h; cases h
      refine ⟨?_, Nat.le_refl _, fun h => absurd h (Nat.lt_irrefl _)⟩
      cases d <;> simp only [IsDue] at h7 ⊢ <;> try exact h7
      obtain ⟨b, h9, h10, h11⟩ := h7
      exact ⟨b, h9, h10, by scalar_tac⟩
    · refine T.ok ⟨by simp, ?_⟩
      intro t' d' h; cases h
      exact ⟨h7, by scalar_tac, fun _ => h8⟩

/-! ## Eng9c -/

theorem Always.newBusy {q single shape rows fields question shut selected focus field edit busy free todo after} {b' : List core.memory.OnItsWay}
    (h : Always q single shape rows fields question shut selected focus field edit busy free todo after)
    (h1 : single = true → ∀ (i j : Nat) (a b : core.memory.OnItsWay), i ≠ j → b'[i]? = some a → b'[j]? = some b →
      a.until.val ≤ b.queued_until.val ∨ b.until.val ≤ a.queued_until.val)
    (h2 : single = true → ∀ b ∈ b', b.until.val ≤ free.val) :
    Always q single shape rows fields question shut selected focus field edit b' free todo after :=
  { h with apartOk := h1, freeOk := h2 }
theorem getElem?_eraseIdx' {α : Type} (l : List α) (k i : Nat) : (l.eraseIdx k)[i]? = l[if i < k then i else i + 1]? := by
  rw [List.getElem?_eraseIdx]; split <;> rfl
theorem Always.eraseBusy {q single shape rows fields question shut selected focus field edit busy free todo after}
    (h : Always q single shape rows fields question shut selected focus field edit busy free todo after) (k : Nat) :
    Always q single shape rows fields question shut selected focus field edit (busy.eraseIdx k) free todo after := by
  refine h.newBusy ?_ ?_
  · intro hs i j a b hij ha hb
    rw [getElem?_eraseIdx'] at ha hb
    refine h.apartOk hs _ _ a b ?_ ha hb
    split <;> split <;> omega
  · intro hs b hb
    exact h.freeOk hs b (List.mem_of_mem_eraseIdx hb)

theorem core.engine.clock.Engine.end_save.sp (q : Prop) (self : core.engine.Engine) (i : Std.Usize) (h : Inv q self)
    (hl : i.val < self.memory.busy.val.length) :
    T True (core.engine.clock.Engine.end_save self i) (fun r => Inv q r ∧
      Calm True False (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit ∧
      r.memory.busy.val = self.memory.busy.val.eraseIdx i.val ∧ r.now = self.now ∧ r.counting = self.counting ∧ r.todo = self.todo ∧ r.after = self.after) := by
  unfold core.engine.clock.Engine.end_save
  refine T.bind (T.of (take_out_ok _ _)) ?_
  rintro ⟨o, v⟩ - ⟨h1, h2⟩
  dsimp only at h1 h2
  simp only [uncurry_any]
  have h3 : Inv q { self with memory := { self.memory with busy := v } } := by
    have := h.eraseBusy i.val
    rw [← h2] at this
    exact this
  cases o with
  | none => rw [List.getElem?_eq_getElem hl] at h1; cases h1
  | some b =>
    dsimp only
    refine T.bind (T.of (core.engine.clock.Engine.owned_field.sp _ _ _)) ?_
    intro place _ _
    refine T.bind (Q := fun v1 => ∃ F, v1 = { self.view with fields := F } ∧ EachR KeepsField self.view.fields.val F.val) ?_ ?_
    · split
      · exact T.ok ⟨_, rfl, EachR.refl KeepsField.refl _⟩
      · sq_simp
        refine T.bind (Q := fun F => EachR KeepsField self.view.fields.val F.val) ?_ ?_
        · split
          · exact T.ok (EachR.refl KeepsField.refl _)
          · exact T.ok (by keeps)
        intro F _ hF
        exact T.ok ⟨_, rfl, hF⟩
    rintro _ - ⟨F, rfl, hF⟩
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro editing _ _
    eng
    all_goals exact ⟨by inv, ⟨⟨rfl, fun h => h.elim, fun h => h.elim, fun _ => ⟨rfl, rfl, rfl, rfl, SameRows.refl _⟩, fun _ => hF, fun _ => EachR.refl KeepsCommand.refl _⟩, ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩, rfl, rfl, rfl, h2, rfl, rfl, rfl, rfl⟩

/-- How many saves have not begun. -/
def notBegun (l : List core.memory.OnItsWay) : Nat := l.countP (fun b => !b.begun)
def SameSave (a b : core.memory.OnItsWay) : Prop := ∃ g, b = { a with begun := g } ∧ (a.begun = true → g = true)
theorem SameSave.refl (a : core.memory.OnItsWay) : SameSave a a := ⟨a.begun, rfl, id⟩
theorem SameSave.trans (a b c : core.memory.OnItsWay) (h1 : SameSave a b) (h2 : SameSave b c) : SameSave a c := by
  obtain ⟨g, rfl, h1⟩ := h1; obtain ⟨g', rfl, h2⟩ := h2
  exact ⟨g', rfl, fun h => h2 (h1 h)⟩
theorem Always.sameBusy {q single shape rows fields question shut selected focus field edit busy free todo after} {b' : List core.memory.OnItsWay}
    (h : Always q single shape rows fields question shut selected focus field edit busy free todo after)
    (hb : EachR SameSave busy b') :
    Always q single shape rows fields question shut selected focus field edit b' free todo after := by
  refine h.newBusy ?_ ?_
  · intro hs i j a b hij ha hb'
    obtain ⟨a', h1, g, rfl, -⟩ := hb.back ha
    obtain ⟨c', h2, g', rfl, -⟩ := hb.back hb'
    exact h.apartOk hs i j a' c' hij h1 h2
  · intro hs b hb'
    obtain ⟨k, hk⟩ := List.getElem?_of_mem hb'
    obtain ⟨a', h1, g, rfl, -⟩ := hb.back hk
    exact h.freeOk hs a' (List.mem_of_getElem? h1)

/-- What a save that begins changes. -/
structure Begins (self r : core.engine.Engine) : Prop where
  shape : ∃ F b, r = { self with view := { self.view with fields := F }, memory := { self.memory with busy := b } } ∧
    EachR KeepsField self.view.fields.val F.val ∧ EachR SameSave self.memory.busy.val b.val
theorem Begins.refl (self : core.engine.Engine) : Begins self self :=
  ⟨_, _, rfl, EachR.refl KeepsField.refl _, EachR.refl SameSave.refl _⟩
theorem Begins.trans {a b c : core.engine.Engine} (h1 : Begins a b) (h2 : Begins b c) : Begins a c := by
  obtain ⟨F, x, rfl, h3, h4⟩ := h1
  obtain ⟨G, y, rfl, h5, h6⟩ := h2
  exact ⟨_, _, rfl, h3.trans KeepsField.trans h5, h4.trans SameSave.trans h6⟩

theorem core.engine.clock.Engine.begin_save.sp (self : core.engine.Engine) (i : Std.Usize) :
    T False (core.engine.clock.Engine.begin_save self i) (fun r => Begins self r ∧
      ∀ b, self.memory.busy.val[i.val]? = some b → b.begun = false → b.queued_until.val ≤ self.now.val →
        r.memory.busy.val[i.val]? = some { b with begun := true }) := by
  unfold core.engine.clock.Engine.begin_save
  refine T.bind (Q := fun p => ∃ bs, p.2 = { self with memory := { self.memory with busy := bs } } ∧ EachR SameSave self.memory.busy.val bs.val ∧
      ∀ b, self.memory.busy.val[i.val]? = some b → b.begun = false → b.queued_until.val ≤ self.now.val →
        bs.val[i.val]? = some { b with begun := true }) ?_ ?_
  · unfold core.engine.clock.Engine.whose_turn
    sq_simp
    cases hb : self.memory.busy.val[i.val]? with
    | none =>
      (try sq_simp)
      exact T.ok ⟨_, rfl, EachR.refl SameSave.refl _, by simp⟩
    | some b =>
      dsimp only
      have hset : ∀ g : core.memory.OnItsWay, (alloc.vec.Vec.mk (self.memory.busy.slice.set_opt i (some g))).val = self.memory.busy.val.set i.val g := by
        intro g; simp only [vec_mk_val, slice_set_some, vec_slice_val]
      have hsame : EachR SameSave self.memory.busy.val (alloc.vec.Vec.mk (self.memory.busy.slice.set_opt i (some b))).val := by
        rw [hset]; exact EachR.set SameSave.refl hb (SameSave.refl b)
      split
      · refine T.ok ⟨_, rfl, hsame, ?_⟩
        intro b' he h1; cases he; simp_all
      split
      · refine T.ok ⟨_, rfl, ?_, ?_⟩
        · rw [hset]; exact EachR.set SameSave.refl hb ⟨true, rfl, fun _ => rfl⟩
        · intro b' he h1 h2; cases he
          rw [hset, List.getElem?_set_self (lt_got hb)]
      · refine T.ok ⟨_, rfl, hsame, ?_⟩
        intro b' he h1 h2; cases he
        exfalso; scalar_tac
  rintro ⟨o, s1⟩ - ⟨bs, h1, h2, h3⟩
  dsimp only at h1; subst h1
  simp only [uncurry_any]
  cases o with
  | none => exact T.ok ⟨⟨_, _, rfl, EachR.refl KeepsField.refl _, h2⟩, h3⟩
  | some p =>
    obtain ⟨owner, field⟩ := p
    sq_simp
    refine T.bind (T.of (core.engine.clock.Engine.owned_field.sp _ _ _)) ?_
    intro o1 _ _
    split
    · exact T.ok ⟨⟨_, _, rfl, EachR.refl KeepsField.refl _, h2⟩, h3⟩
    · split
      · exact T.ok ⟨⟨_, _, rfl, EachR.refl KeepsField.refl _, h2⟩, h3⟩
      · exact T.ok ⟨⟨_, _, rfl, by keeps, h2⟩, h3⟩

theorem core.engine.clock.Engine.begun.sp (self : core.engine.Engine) :
    T False (core.engine.clock.Engine.begun self) (fun r => Begins self r ∧
      ∀ b ∈ r.memory.busy.val, b.queued_until.val ≤ self.now.val → b.begun = true) := by
  unfold core.engine.clock.Engine.begun core.engine.clock.Engine.begun_loop
  refine T.loop (fun x => Usize.max - x.2.val) (fun x => Begins self x.1 ∧
      ∀ (j : Nat) b, j < x.2.val → x.1.memory.busy.val[j]? = some b → b.queued_until.val ≤ self.now.val → b.begun = true) _
    ⟨Begins.refl self, by simp⟩ ?_
  rintro ⟨s1, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2
  dsimp only
  unfold core.engine.clock.Engine.begun_loop.body
  have hlen : s1.memory.busy.val.length = self.memory.busy.val.length := by
    obtain ⟨F, b, rfl, h3, h4⟩ := h1; exact h4.1.symm
  have hnow : s1.now = self.now := by
    obtain ⟨F, b, rfl, h3, h4⟩ := h1; rfl
  split
  swap
  · refine T.ok ⟨h1, ?_⟩
    intro b hb hq
    obtain ⟨j, hj⟩ := List.getElem?_of_mem hb
    have hl : ¬ i.val < self.memory.busy.val.length := by simpa using (by assumption : ¬ i < self.memory.busy.len)
    exact h2 j b (by have := lt_got hj; omega) hj hq
  have hl : i.val < self.memory.busy.val.length := lt_vec (by assumption)
  have hl2 := vec_len_le self.memory.busy
  refine T.bind (T.of (core.engine.clock.Engine.begin_save.sp _ _)) ?_
  rintro s2 - ⟨h3, h4⟩
  sq_simp
  have := usize_add_one i
  refine T.ok ⟨⟨h1.trans h3, ?_⟩, by dsimp only; omega⟩
  intro j b hj hb hq
  dsimp only at hj hb
  obtain ⟨F, bs, rfl, h5, h6⟩ := h3
  obtain ⟨a, h7, g, h8, h9⟩ := h6.back hb
  by_cases hji : j < i.val
  · subst h8
    exact h9 (h2 j a hji h7 hq)
  · have : j = i.val := by omega
    subst this
    cases ha : a.begun with
    | true => subst h8; exact h9 ha
    | false =>
      have := h4 a h7 ha (by rw [hnow]; subst h8; exact hq)
      rw [hb] at this; cases this; rfl

theorem core.engine.clock.Engine.second.sp (self : core.engine.Engine) (time : Std.U64) :
    T False (core.engine.clock.Engine.second self time) (fun r => (self.counting = none → r = (false, self)) ∧
      ∀ c, self.counting = some c → ∃ d n, r.2 = { self with counting := some d, now := n } ∧ self.now.val ≤ n.val ∧ (self.now.val ≤ time.val → n.val ≤ time.val) ∧
        (r.1 = false → d.ended = false ∧ d.left.val < c.left.val)) := by
  unfold core.engine.clock.Engine.second
  cases hc : self.counting with
  | none => exact T.ok ⟨fun _ => rfl, by simp⟩
  | some c =>
    dsimp only
    refine T.bind (T.of (core.engine.clock.Engine.due.sp _)) ?_
    intro o _ _
    refine T.bind (Q := fun l => l.val ≤ time.val) ?_ ?_
    · split
      · exact T.ok (Nat.le_refl _)
      · sq_simp
        split
        · exact T.ok (by scalar_tac)
        · exact T.ok (Nat.le_refl _)
    intro limit _ hlim
    sq_simp
    refine T.bind (Q := fun p => p.1 = c ∧ p.2.val * 1000 ≤ limit.val - self.now.val) ?_ ?_
    · have hd := (u64_cdiv (core.num.U64.saturating_sub limit self.now) 1000#u64).1
      split
      · exact T.ok ⟨rfl, by simp⟩
      · rename_i n hn
        obtain ⟨-, h1⟩ := hd n hn
        have h2 : (core.num.U64.saturating_sub limit self.now).val = limit.val - self.now.val := by simp
        rw [h2] at h1
        (try sq_simp)
        refine T.bind (Q := fun m => m.val ≤ n.val) ?_ ?_
        · split
          · refine T.ok ?_
            rename_i hlt
            have h3 : n.val < c.left.val := by simpa using hlt
            have h4 : c.left.val ≤ U32.max := by scalar_tac
            have h5 : (UScalar.cast .U32 n).val = n.val := by
              rw [UScalar.cast_val_eq]
              apply Nat.mod_eq_of_lt
              scalar_tac
            rw [h5]
          · refine T.ok ?_
            rename_i hlt
            simpa using hlt
        intro m _ hm
        refine T.ok ⟨rfl, ?_⟩
        dsimp only
        have h1' : n.val = (limit.val - self.now.val) / 1000 := h1
        omega
    rintro ⟨c1, more⟩ - ⟨h1, hmore⟩
    dsimp only at hmore
    dsimp only at h1; subst h1
    simp only [uncurry_any]
    refine T.bind (Q := fun m => (c1.left.val = 0 → m.val = 1) ∧ (c1.left.val ≠ 0 → m = c1.left)) ?_ ?_
    · split
      · exact T.ok ⟨fun _ => rfl, fun h => absurd (by scalar_tac) h⟩
      · exact T.ok ⟨fun h => absurd h (by scalar_tac), fun _ => rfl⟩
    rintro most - ⟨h2, h3⟩
    (try sq_simp)
    refine T.bind (Q := fun m => 1 ≤ m.val ∧ m.val ≤ more.val + 1) ?_ ?_
    · split
      · rename_i hgt
        have h5 : (core.num.U32.saturating_add more 1#u32).val ≤ more.val + 1 := by simp
        have h6 : most.val < (core.num.U32.saturating_add more 1#u32).val := by scalar_tac
        refine T.ok ⟨?_, by omega⟩
        by_cases h4 : c1.left.val = 0
        · rw [h2 h4]
        · rw [h3 h4]; omega
      · refine T.ok ⟨?_, by simp⟩
        simp
        scalar_tac
    rintro y - ⟨hy, hy2⟩
    (try sq_simp)
    refine T.ok ⟨by simp, ?_⟩
    intro c' he; cases he
    refine ⟨_, _, rfl, ?_, ?_, ?_⟩
    · have := self.now.hBounds
      simp
      scalar_tac
    · intro hle
      have hc1 : (UScalar.cast UScalarTy.U64 (core.num.U32.saturating_sub y 1#u32)).val = y.val - 1 := by
        rw [UScalar.cast_val_eq]
        have h5 : (core.num.U32.saturating_sub y 1#u32).val = y.val - 1 := by simp
        rw [h5]
        apply Nat.mod_eq_of_lt
        have := y.hBounds
        scalar_tac
      have hm := u64_cmul (UScalar.cast UScalarTy.U64 (core.num.U32.saturating_sub y 1#u32)) 1000#u64
      rw [hc1] at hm
      have h1000 : (1000#u64).val = 1000 := rfl
      rw [h1000] at hm
      have hb := time.hBounds
      cases hcm : U64.checked_mul (UScalar.cast UScalarTy.U64 (core.num.U32.saturating_sub y 1#u32)) 1000#u64 with
      | none =>
        have := hm.2 hcm
        exfalso; scalar_tac
      | some z =>
        have := hm.1 z hcm
        simp [core.option.Option.unwrap_or]
        omega
    · intro h5
      have h6 : ¬ (core.num.U32.saturating_sub c1.left y = 0#u32) := by simpa using h5
      refine ⟨by simpa using h6, ?_⟩
      have h7 : (core.num.U32.saturating_sub c1.left y).val = c1.left.val - y.val := by simp
      have h8 : (core.num.U32.saturating_sub c1.left y).val ≠ 0 := fun h => h6 (by scalar_tac)
      dsimp only
      omega

/-! ## Eng10c -/

theorem notBegun_le {l m : List core.memory.OnItsWay} (h : EachR SameSave l m) : notBegun m ≤ notBegun l := by
  obtain ⟨h1, h2⟩ := h
  induction l generalizing m with
  | nil => cases m <;> simp_all
  | cons a l ih =>
    cases m with
    | nil => simp at h1
    | cons b m =>
      have h3 := ih (m := m) (by simpa using h1) (fun k x y hx hy => h2 (k + 1) x y (by simpa using hx) (by simpa using hy))
      obtain ⟨g, rfl, h4⟩ := h2 0 a b rfl rfl
      simp only [notBegun, List.countP_cons] at h3 ⊢
      cases ha : a.begun <;> cases g <;> simp_all <;> omega
theorem notBegun_lt {l m : List core.memory.OnItsWay} (h : EachR SameSave l m) {k : Nat} {a b : core.memory.OnItsWay}
    (ha : l[k]? = some a) (hb : m[k]? = some b) (h3 : a.begun = false) (h4 : b.begun = true) : notBegun m < notBegun l := by
  obtain ⟨h1, h2⟩ := h
  induction l generalizing m k with
  | nil => simp at ha
  | cons x l ih =>
    cases m with
    | nil => simp at hb
    | cons y m =>
      have hr : EachR SameSave l m := ⟨by simpa using h1, fun k x y hx hy => h2 (k + 1) x y (by simpa using hx) (by simpa using hy)⟩
      obtain ⟨g, rfl, h5⟩ := h2 0 x y rfl rfl
      cases k with
      | zero =>
        have := notBegun_le hr
        simp at ha hb
        subst ha
        cases hb
        simp only [notBegun, List.countP_cons] at this ⊢
        simp_all
      | succ k =>
        have := ih (m := m) (by simpa using ha) (by simpa using hb) hr.1 hr.2
        simp only [notBegun, List.countP_cons] at this ⊢
        cases hx : x.begun <;> cases g <;> simp_all <;> omega

/-- What is still to happen by itself: saves, saves that have not begun, seconds, the message. -/
def ahead (e : core.engine.Engine) : Nat × Nat × Nat × Nat :=
  (e.memory.busy.val.length, notBegun e.memory.busy.val,
    (match e.counting with | some c => if c.ended then 0 else c.left.val + 1 | none => 0),
    (match e.word with | some _ => 1 | none => 0))
abbrev Less : Nat × Nat × Nat × Nat → Nat × Nat × Nat × Nat → Prop :=
  Prod.Lex (· < ·) (Prod.Lex (· < ·) (Prod.Lex (· < ·) (· < ·)))
theorem less_wf : WellFounded Less :=
  WellFounded.prod_lex Nat.lt_wfRel.wf (WellFounded.prod_lex Nat.lt_wfRel.wf (WellFounded.prod_lex Nat.lt_wfRel.wf Nat.lt_wfRel.wf))

/-- What time that goes on leaves alone. -/
def Ticks (q : Prop) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Calm True False (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit ∧ r.todo = self.todo ∧ r.after = self.after
theorem Ticks.trans {q : Prop} {a b c : core.engine.Engine} (h1 : Ticks q a b) (h2 : Ticks q b c) : Ticks q a c :=
  ⟨h2.1, h1.2.1.trans h2.2.1 (by simp [Within]), h2.2.2.1.trans h1.2.2.1, h2.2.2.2.1.trans h1.2.2.2.1, h2.2.2.2.2.1.trans h1.2.2.2.2.1, h2.2.2.2.2.2.1.trans h1.2.2.2.2.2.1, h2.2.2.2.2.2.2.trans h1.2.2.2.2.2.2⟩
/-- The countdown has run out. -/
def RunsOut (q : Prop) (time : Std.U64) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Halt True False (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit ∧
    todos r.todo = .Answer :: .TimeIsUp :: .Until time :: todos self.todo ∧ r.after = self.after ∧ (self.now.val ≤ time.val → r.now.val ≤ time.val)
/-- The time has come. -/
def Arrives (time : Std.U64) (r : core.engine.Engine) : Prop :=
  (time.val ≤ r.now.val ∧ r.now.val ≤ time.val) ∧ ∀ b ∈ r.memory.busy.val, time.val < b.until.val

theorem ticks_frame {k : Prop} {q : Prop} {self : core.engine.Engine} {F : alloc.vec.Vec core.field.Field}
    {b : alloc.vec.Vec core.memory.OnItsWay} {w c n} (h : Inv q { self with view := { self.view with fields := F }, memory := { self.memory with busy := b }, word := w, counting := c, now := n })
    (hF : EachR KeepsField self.view.fields.val F.val) :
    Ticks q self { self with view := { self.view with fields := F }, memory := { self.memory with busy := b }, word := w, counting := c, now := n } :=
  ⟨h, ⟨⟨rfl, fun h => h.elim, fun h => h.elim, fun _ => ⟨rfl, rfl, rfl, rfl, SameRows.refl _⟩, fun _ => hF, fun _ => EachR.refl KeepsCommand.refl _⟩,
    ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩, rfl, rfl, rfl, rfl, rfl⟩

theorem core.engine.clock.Engine.next_until.sp (q : Prop) (self : core.engine.Engine) (time : Std.U64) (h : Inv q self) :
    T True (core.engine.clock.Engine.next_until self time) (fun r =>
      (r.1 = true → Ticks q self r.2 ∧ Less (ahead r.2) (ahead self) ∧ (self.now.val ≤ time.val → r.2.now.val ≤ time.val)) ∧
      (r.1 = false → (Ticks q self r.2 ∧ (self.now.val ≤ time.val → Arrives time r.2)) ∨ RunsOut q time self r.2)) := by
  unfold core.engine.clock.Engine.next_until
  have key : ∀ d n, Ticks q self { self with counting := d, now := n } := fun d n =>
    ticks_frame (k := True) (F := self.view.fields) (b := self.memory.busy) (w := self.word) (by inv) (EachR.refl KeepsField.refl _)
  have over : (self.now.val ≤ time.val → ∀ b ∈ self.memory.busy.val, time.val < b.until.val) → T True
      (if time > self.now then ok (false, { self with now := time }) else ok (false, self)) (fun r =>
      (r.1 = true → Ticks q self r.2 ∧ Less (ahead r.2) (ahead self) ∧ (self.now.val ≤ time.val → r.2.now.val ≤ time.val)) ∧
      (r.1 = false → (Ticks q self r.2 ∧ (self.now.val ≤ time.val → Arrives time r.2)) ∨ RunsOut q time self r.2)) := by
    intro hb
    split
    · exact T.ok ⟨by simp, fun _ => Or.inl ⟨key self.counting time, fun hn => ⟨⟨Nat.le_refl _, Nat.le_refl _⟩, hb hn⟩⟩⟩
    · exact T.ok ⟨by simp, fun _ => Or.inl ⟨key self.counting self.now, fun hn => ⟨⟨by scalar_tac, hn⟩, hb hn⟩⟩⟩
  refine T.bind (T.of (due_all self)) ?_
  rintro o - ⟨h1, h2⟩
  cases o with
  | none => exact over (by rw [h1 rfl]; simp)
  | some p =>
    obtain ⟨t, d⟩ := p
    obtain ⟨h3, h4, h5⟩ := h2 t d rfl
    sq_simp
    split
    swap
    · refine over (fun hn b hb => ?_)
      have := h5 (by scalar_tac) b hb
      scalar_tac
    have hle : t.val ≤ time.val := by scalar_tac
    cases d with
    | Begun =>
      dsimp only
      refine T.bind (T.of (core.engine.clock.Engine.begun.sp _)) ?_
      rintro r - ⟨⟨F, b, rfl, h6, h7⟩, h8⟩
      refine T.ok ⟨fun _ => ⟨ticks_frame (k := True) (by have := h.sameBusy h7; inv) h6, ?_, fun _ => hle⟩, by simp⟩
      obtain ⟨x, hx, h9, h10⟩ := h3
      obtain ⟨k, hk⟩ := List.getElem?_of_mem hx
      obtain ⟨y, h11, h12⟩ := h7.forth hk
      have := notBegun_lt h7 hk h11 h9 (h8 y (List.mem_of_getElem? h11) (by obtain ⟨g, rfl, -⟩ := h12; exact h10))
      have hl := h7.1
      show Less (b.val.length, notBegun b.val, _) (self.memory.busy.val.length, notBegun self.memory.busy.val, _)
      dsimp only at hl
      rw [hl]
      exact Prod.Lex.right _ (Prod.Lex.left _ _ this)
    | Done i =>
      dsimp only
      refine T.bind (core.engine.clock.Engine.end_save.sp q _ i (by inv) h3) ?_
      rintro r - ⟨h6, h7, h8, h9, h10, h11, h12, h13, h14, h15⟩
      refine T.ok ⟨fun _ => ⟨(key self.counting t).trans ⟨h6, h7, h8, h9, h10, h14, h15⟩, ?_, fun _ => by rw [h12]; exact hle⟩, by simp⟩
      apply Prod.Lex.left
      show r.memory.busy.val.length < self.memory.busy.val.length
      rw [h11, List.length_eraseIdx]
      simp only [IsDue] at h3
      have h3' : i.val < self.memory.busy.val.length := h3
      dsimp only
      rw [if_pos h3']; omega
    | Word =>
      refine T.ok ⟨fun _ => ⟨ticks_frame (k := True) (F := self.view.fields) (b := self.memory.busy) (c := self.counting) (by inv) (EachR.refl KeepsField.refl _), ?_, fun _ => hle⟩, by simp⟩
      cases hw : self.word with
      | none => exact absurd hw h3
      | some w =>
        simp only [ahead, hw]
        exact Prod.Lex.right _ (Prod.Lex.right _ (Prod.Lex.right _ (by decide)))
    | Second =>
      dsimp only
      obtain ⟨c, h6, h7⟩ := h3
      refine T.bind (T.of (core.engine.clock.Engine.second.sp _ _)) ?_
      rintro ⟨b, s1⟩ - ⟨-, h8⟩
      obtain ⟨d, n, h9, h10, h14, h11⟩ := h8 c h6
      dsimp only at h9 h11
      subst h9
      simp only [uncurry_any]
      cases b with
      | false =>
        refine T.ok ⟨fun _ => ⟨key (some d) n, ?_, fun _ => h14 hle⟩, by simp⟩
        obtain ⟨h12, h13⟩ := h11 rfl
        simp only [ahead, h6, h7, h12]
        exact Prod.Lex.right _ (Prod.Lex.right _ (Prod.Lex.left _ _ (by simp; omega)))
      | true =>
        simp only [if_true]
        eng
        refine ⟨by simp, fun _ => Or.inr ⟨by inv, ?_, rfl, rfl, rfl, ?_, ?_⟩⟩
        · refine HaltOf.after (key (some d) n).2.1 ?_
          halt
        · simp [*]
        · exact ⟨rfl, fun _ => h14 hle⟩

theorem core.engine.clock.Engine.until.sp (q : Prop) (self : core.engine.Engine) (time : Std.U64) (h : Inv q self) :
    T True (core.engine.clock.Engine.until self time) (fun r => (Ticks q self r ∧ (self.now.val ≤ time.val → Arrives time r)) ∨ RunsOut q time self r) := by
  unfold core.engine.clock.Engine.until core.engine.clock.Engine.until_loop
  refine T.loopW less_wf ahead (fun x => Ticks q self x ∧ (self.now.val ≤ time.val → x.now.val ≤ time.val)) _ ⟨⟨h, CalmOf.refl _ _ _ _ _, rfl, rfl, rfl, rfl, rfl⟩, id⟩ ?_
  rintro s1 ⟨h1, hn⟩
  unfold core.engine.clock.Engine.until_loop.body
  refine T.bind (core.engine.clock.Engine.next_until.sp q s1 time h1.1) ?_
  rintro ⟨b, s2⟩ - ⟨h2, h3⟩
  dsimp only at h2 h3
  simp only [uncurry_any]
  cases b with
  | true => exact T.ok ⟨⟨h1.trans (h2 rfl).1, fun h => (h2 rfl).2.2 (hn h)⟩, (h2 rfl).2.1⟩
  | false =>
    refine T.ok ?_
    rcases h3 rfl with ⟨h4, h5⟩ | ⟨h4, h5, h6, h7, h8, h9, h10, h11⟩
    · exact Or.inl ⟨h1.trans h4, fun h => h5 (hn h)⟩
    · refine Or.inr ⟨h4, HaltOf.after h1.2.1 h5, h6.trans h1.2.2.1, h7.trans h1.2.2.2.1, h8.trans h1.2.2.2.2.1, ?_, h10.trans h1.2.2.2.2.2.2, fun h => h11 (hn h)⟩
      rw [h9, h1.2.2.2.2.2.1]

theorem core.engine.clock.Engine.time_is_up.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.clock.Engine.time_is_up self) (fun r => Inv q r ∧
      Did True True (some 1) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) := by
  unfold core.engine.clock.Engine.time_is_up
  eng
  · exact ⟨by assumption, Or.inl (CalmOf.refl _ _ _ _ _), rfl, rfl, rfl⟩
  all_goals exact ⟨by assumption, by did, rfl, rfl, rfl⟩

/-! ## Eng7a -/

theorem core.engine.edit.Engine.commit.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) :
    T True (core.engine.edit.Engine.commit self place) (fun r => Inv q r ∧
      Did True True none (May NoCommand (MaySave self.view.fields.val)) self r ∧ r.focus = self.focus ∧
      r.field = self.field ∧ r.edit = self.edit) := by
  unfold core.engine.edit.Engine.commit
  exact core.engine.edit.Engine.commit_from.sp q self place none h

theorem core.engine.edit.Engine.save.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.edit.Engine.save self) (fun r => Inv q r ∧
      Did True True none (May NoCommand (MaySave self.view.fields.val)) self r ∧ r.focus = self.focus ∧
      r.field = self.field ∧ (r.edit = self.edit ∨ r.edit = none)) := by
  unfold core.engine.edit.Engine.save
  eng
  all_goals (try dsimp only at *)
  all_goals exact ⟨by inv, by did, by first | assumption | rfl, by first | assumption | rfl, by first | (right; assumption) | exact Or.inl rfl | exact Or.inr rfl⟩

/-! ## Eng8a -/

theorem Always.free0 {q single shape rows fields question shut selected focus field edit busy free todo after} {b' f'}
    (h : Always q single shape rows fields question shut selected focus field edit busy free todo after) (hb : b' = []) :
    Always q single shape rows fields question shut selected focus field edit b' f' todo after where
  todoOk := h.todoOk
  afterOk := h.afterOk
  fieldIn := h.fieldIn
  editOk := h.editOk
  rowIn := h.rowIn
  searchOk := h.searchOk
  shutOk := h.shutOk
  waitsOk := h.waitsOk
  apartOk _ i j a b _ ha := by subst hb; simp at ha
  freeOk _ b hb' := by subst hb; cases hb'

theorem core.engine.settings.Engine.settings_tab.sp (q : Prop) (self : core.engine.Engine) (tab : core.ids.TabId) (h : Inv q self) :
    T True (core.engine.settings.Engine.settings_tab self tab) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = .Field ∧ r.edit = none) := by
  unfold core.engine.settings.Engine.settings_tab
  eng
  all_goals (try dsimp only at *)
  all_goals exact ⟨by inv, by calm, rfl, rfl⟩

theorem core.engine.act.Engine.put_marker.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self)
    (hp : place.val < self.view.fields.val.length) :
    T True (core.engine.act.Engine.put_marker self place) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = .Field ∧ r.edit = none) := by
  unfold core.engine.act.Engine.put_marker
  eng
  all_goals (try dsimp only at *)
  all_goals exact ⟨by inv, by calm, rfl, rfl⟩

theorem core.memory.Memory.new.sp : T False core.memory.Memory.new (fun m => m.busy.val = []) := T.ok rfl
theorem core.engine.act.Engine.reset.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.act.Engine.reset self) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = none) := by
  unfold core.engine.act.Engine.reset
  refine T.bind (T.of core.memory.Memory.new.sp) ?_
  intro m _ hm
  refine T.ok ⟨?_, ?_, rfl, rfl, rfl⟩
  · have := h.free0 (f' := m.free_at) hm
    inv
  · exact ⟨{ FrameOf.refl _ _ (still self) with busy := fun _ x hx => by rw [show (still { self with memory := m }).busy = [] from hm] at hx; cases hx }, ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩

theorem core.engine.draw.Engine.lend.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.lend self) (fun r => ∃ b l, r = { self with view := { self.view with bar := b }, laid := l }) := by
  unfold core.engine.draw.Engine.lend
  eng
  all_goals exact ⟨_, _, rfl⟩

theorem core.engine.act.Engine.lay_over.sp (q : Prop) (self : core.engine.Engine) (state : core.ids.StateId)
    (service : core.view.Service) (h : Inv q self) :
    T True (core.engine.act.Engine.lay_over self state service) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) := by
  unfold core.engine.act.Engine.lay_over
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  rintro ⟨o, in_bar⟩ - -
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  rintro ⟨b, o1⟩ - -
  simp only [uncurry_any]
  refine T.bind (T.of (core.engine.act.Engine.is_service.sp _ _)) ?_
  intro b1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro si _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b2 _ _
  eng
  all_goals exact ⟨by inv, by calm, rfl, rfl, rfl⟩

theorem core.engine.act.Engine.settle.sp (q : Prop) (self : core.engine.Engine) (say : Option core.say.Say)
    (rest : Option core.ids.Label) (h : Inv q self) :
    T True (core.engine.act.Engine.settle self say rest) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) := by
  unfold core.engine.act.Engine.settle
  refine T.bind (T.of (core.engine.search.Engine.home.sp _)) ?_
  intro home _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro o _ _
  refine T.bind (T.of (core.engine.act.Engine.is_service.sp _ _)) ?_
  intro b1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro si _ _
  refine T.bind (Q := fun v => ∃ b, v = { self.view with bar := b }) ?_ ?_
  · eng
    all_goals exact ⟨_, rfl⟩
  rintro _ - ⟨b2, rfl⟩
  refine T.bind (Q := fun p => p.1 = self.panel ∧ ∃ b, p.2.1 = { self.view with bar := b }) ?_ ?_
  · split
    · refine T.bind (Q := fun p => p.1 = self.panel.refresh) ?_ ?_
      · eng
        · exact Eq.symm (by assumption)
        · rfl
      rintro ⟨o2, o3⟩ - h2
      dsimp only at h2; subst h2
      exact T.ok ⟨rfl, _, rfl⟩
    · exact T.ok ⟨rfl, _, rfl⟩
  rintro ⟨p, v1, o1⟩ - ⟨h1, b3, h2⟩
  dsimp only at h1 h2; subst h1; subst h2
  simp only [uncurry_any]
  eng
  all_goals exact ⟨by inv, by calm, rfl, rfl, rfl⟩

/-! ## Eng8d -/

theorem was_at_any (e : core.engine.Engine) : T False (core.engine.focus.Engine.was_at e) (fun _ => True) :=
  T.mono (core.engine.focus.Engine.was_at.sp e) (fun _ _ _ => trivial)
/-- What a turn of the user may do, and that it leaves the marker in one place. -/
def Goes (q : Prop) (n : Option Nat) (C : core.input.Effect → Prop) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Did True True n C self r ∧ Tidy r

def settingsLeave (self : core.engine.Engine) : Result core.engine.Engine := do
  let self1 ← core.engine.edit.Engine.leave self
  let said ← core.engine.edit.Engine.left_word self1
  let «to» ← core.engine.search.Engine.home_after_settings self1
  let t ←
    core.engine.stack.Todo.push self1.todo
      (core.engine.Then.SettingsLeft said)
  core.engine.draw.Engine.go { self1 with todo := t }
    (core.view.Goto.State «to»)
theorem settingsLeave.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (settingsLeave self) (Goes q none (May NoCommand NoSave) self) := by
  unfold settingsLeave
  refine T.bind (core.engine.edit.Engine.leave.sp self) ?_
  rintro _ - ⟨F, O, G, w, n, l, rfl, h1, h2⟩
  have hi := h.fields h1
  refine T.bind (T.of (core.engine.edit.Engine.left_word.sp _)) ?_
  intro said _ _
  refine T.bind (T.of (core.engine.search.Engine.home_after_settings.sp _)) ?_
  intro to' _ _
  refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
  rintro t - ⟨h3, h4⟩
  refine T.mono (core.engine.draw.Engine.go.sp q _ _ (by inv)) ?_
  rintro r - ⟨h5, h6, b, m, t', O', rfl⟩
  exact ⟨h5, by did, fun hn => ⟨(ht hn).1, rfl⟩⟩

def settingsEnter (self : core.engine.Engine) (tab : Option core.ids.TabId) (id : core.ids.StateId) : Result core.engine.Engine := do
  let o1 ← core.engine.focus.Engine.facts self
  let «from» ←
    match o1 with
    | none => ok self.state
    | some f =>
      if f.service
      then core.engine.search.Engine.home self
      else ok self.state
  let self1 ← core.engine.settings.Engine.give_up_waiting self
  let wa ← core.engine.focus.Engine.was_at self1
  let o2 ← core.engine.edit.Engine.grab self1
  let o3 ← core.engine.focus.Engine.search_caret self1
  let t ←
    match tab with
    | none => ok self1.todo
    | some tab1 =>
      core.engine.stack.Todo.push self1.todo
        (core.engine.Then.SettingsTab tab1)
  core.engine.draw.Engine.go
    {
      self1
        with
        edit := none,
        memory :=
          {
            self1.memory
              with
              settings :=
                {
                  «from» := (some «from»),
                  «at» := (some wa),
                  «open» := o2,
                  caret := o3
                }
          },
        todo := t
    } (core.view.Goto.State id)
theorem settingsEnter.sp (q : Prop) (self : core.engine.Engine) (tab : Option core.ids.TabId) (id : core.ids.StateId) (h : Inv q self) (ht : Tidy self) :
    T True (settingsEnter self tab id) (Goes q none (May NoCommand NoSave) self) := by
  unfold settingsEnter
  refine T.bind (T.of (core.engine.focus.Engine.facts.sp _)) ?_
  intro o1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro fr _ _
  refine T.bind (core.engine.settings.Engine.give_up_waiting.sp q self h) ?_
  rintro s1 - ⟨h1, h2, h3⟩
  replace h3 := h3 ht
  refine T.bind (T.of (was_at_any _)) ?_
  intro wa _ _
  refine T.bind (T.of (core.engine.edit.Engine.grab.sp _)) ?_
  intro o2 _ _
  refine T.bind (T.of (core.engine.focus.Engine.search_caret.sp _)) ?_
  intro o3 _ _
  refine T.bind (Q := fun t => TodoOk t ∧ (todos t = todos s1.todo ∨ ∃ x, todos t = .SettingsTab x :: todos s1.todo)) ?_ ?_
  · split
    · exact T.ok ⟨h1.todoOk, Or.inl rfl⟩
    · exact T.mono (core.engine.stack.Todo.push.sp _ _ h1.todoOk) (fun t _ h => ⟨h.1, Or.inr ⟨_, h.2⟩⟩)
  rintro t - ⟨h4, h5⟩
  refine T.mono (core.engine.draw.Engine.go.sp q _ _ (by inv)) ?_
  rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
  refine ⟨h6, ?_, fun hn => ⟨(h3 hn).1, rfl⟩⟩
  rcases h5 with h5 | ⟨x, h5⟩
  · have : Calm True True none (May NoCommand NoSave) self { s1 with edit := none, todo := t } := by
      obtain ⟨f, o, xs, ys, a1, a2, a3, a4, a5⟩ := h2
      exact ⟨f, o, xs, ys, h5.trans a1, a2, trivial, a4, a5⟩
    clear h2 h5
    did
  · did

theorem core.engine.settings.Engine.settings.sp (q : Prop) (self : core.engine.Engine) (tab : Option core.ids.TabId) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.settings.Engine.settings self tab) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.settings.Engine.settings
  have k0 : Goes q none (May NoCommand NoSave) self self := ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
  have k1 := settingsLeave.sp q self h ht
  have k2 := fun id => settingsEnter.sp q self tab id h ht
  have k3 : ∀ t, T True (core.engine.settings.Engine.settings_tab self t) (Goes q none (May NoCommand NoSave) self) := by
    intro t
    refine T.mono (core.engine.settings.Engine.settings_tab.sp q self t h) ?_
    rintro r - ⟨h1, h2, h3, h4⟩
    exact ⟨h1, Or.inl h2.any, fun hn => absurd h3 hn⟩
  refine T.bind (T.of (core.view.Panel.settings.sp _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  refine T.bind (T.of (core.engine.settings.Engine.has_settings_button.sp _)) ?_
  intro b _ _
  split
  swap
  · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
  intro b1 _ _
  split
  · dsimp only
    split
    · exact k1
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b3 _ _
    split
    · exact k1
    refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
    intro b4 _ _
    split
    · split
      · exact T.ok k0
      · exact k3 _
    · exact k2 _
  · exact k2 _

def logOpen (self : core.engine.Engine) : Result core.engine.Engine :=
      match self.panel.log with
      | none => do
        let self1 ← core.engine.Engine.tell self core.input.Effect.OpenLog
        core.engine.draw.Engine.say self1 core.say.Say.LogOpens
          core.say.Tone.Ok
      | some state => do
        let b2 ←
          core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq self.focus
            core.engine.Focus.Field
        let field ←
          if b2
          then core.engine.focus.Engine.field_id self
          else ok none
        let o1 ← core.engine.edit.Engine.grab self
        core.engine.draw.Engine.go
          {
            self
              with
              edit := none,
              memory :=
                { self.memory with log := (some { «open» := o1, field }) }
          } (core.view.Goto.State state)
theorem logOpen.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (logOpen self) (Goes q none (May NoCommand NoSave) self) := by
  unfold logOpen
  split
  · eng
    exact ⟨by inv, by did, ht⟩
  · refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
    intro b _ _
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro fr _ _
    refine T.bind (T.of (core.engine.edit.Engine.grab.sp _)) ?_
    intro o2 _ _
    refine T.mono (core.engine.draw.Engine.go.sp q _ _ (by inv)) ?_
    rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
    exact ⟨h6, by did, fun hn => ⟨(ht hn).1, rfl⟩⟩
theorem core.engine.settings.Engine.open_log.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.settings.Engine.open_log self) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.settings.Engine.open_log
  have k1 := logOpen.sp q self h ht
  refine T.bind (T.of (core.view.Panel.settings.sp _)) ?_
  intro o _ _
  dsimp only
  split
  · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
    intro b _ _
    split
    · exact k1
    · refine T.bind (T.of (core.engine.settings.Engine.has_settings_button.sp _)) ?_
      intro b _ _
      split
      · exact core.engine.settings.Engine.settings.sp q self _ h ht
      · exact k1
  · exact k1

theorem core.engine.settings.Engine.close_log.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.settings.Engine.close_log self) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.settings.Engine.close_log
  eng
  all_goals exact ⟨by inv, by did, ht⟩

/-- `leave`, without the details. -/
theorem leave_weak (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.edit.Engine.leave self) (fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧
      r.focus = self.focus ∧ r.field = self.field ∧ r.edit = none ∧ r.view.commands = self.view.commands ∧
      (self.edit = none → r = self)) := by
  by_cases he : self.edit = none
  · rw [leave_none he]
    exact T.ok ⟨h, CalmOf.refl _ _ _ _ _, rfl, rfl, he, rfl, fun _ => rfl⟩
  · refine T.mono (core.engine.edit.Engine.leave.sp self) ?_
    rintro _ - ⟨F, O, G, w, n, l, rfl, h1, h2⟩
    exact ⟨by inv, h2, rfl, rfl, rfl, rfl, fun h => absurd h he⟩

theorem core.engine.command.Engine.open_tab.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.open_tab self place) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.open_tab
  sq_simp
  split
  · exact T.ok ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
  rename_i t _
  split
  · refine T.mono (T.of (core.engine.command.Engine.say_why.sp _ _)) ?_
    rintro _ - ⟨w, n, l, rfl⟩
    exact ⟨by inv, by did, ht⟩
  refine T.bind (leave_weak q self h) ?_
  rintro s1 - ⟨h1, h2, h3, h4, h5, h6, -⟩
  have ht1 : Tidy s1 := fun hn => ⟨h4.trans (ht (h3 ▸ hn)).1, h5⟩
  clear h3 h4 h5 h6
  refine T.bind (T.of (core.engine.edit.Engine.left_word.sp _)) ?_
  intro left _ _
  split
  · refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
    intro owner _ _
    refine T.bind (core.memory.Memory.keep_tab.sp _ _ _) ?_
    rintro _ - ⟨vs, rfl⟩
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b1 _ _
    refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
    · eng
      all_goals (try dsimp only at *)
      all_goals exact ⟨by inv, by calm, by first | exact ht1 | exact fun _ => ⟨rfl, rfl⟩ | exact fun h => absurd rfl h⟩
    rintro s2 - ⟨h3, h4, ht2⟩
    refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 1) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
    · clear h2
      eng
      all_goals exact ⟨by inv, by calm, ht2⟩
    clear h2 h4 h3 ht2
    rintro s3 - ⟨h3, h4, ht2⟩
    eng
    exact ⟨by inv, by did, ht2⟩
  · refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
    · eng
      all_goals (try dsimp only at *)
      all_goals exact ⟨by inv, by calm, by first | exact ht1⟩
    rintro s2 - ⟨h3, h4, ht2⟩
    refine T.mono (core.engine.draw.Engine.go.sp q _ _ h3) ?_
    rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
    clear h2
    exact ⟨h6, by did, ht2⟩

/-! ## Hold -/

theorem core.field.Control.hold.sp (c : core.field.Control) (part : Std.U32) :
    T False (core.field.Control.hold c part) (KeepsControl c) := by
  unfold core.field.Control.hold
  cases c <;> dsimp only <;> eng
  all_goals first
    | exact keeps_control_refl _
    | (simp [KeepsControl]; done)
theorem core.field.Control.hold_wrong_part.sp (c : core.field.Control) :
    T False (core.field.Control.hold_wrong_part c) (KeepsControl c) := by
  unfold core.field.Control.hold_wrong_part
  cases c <;> dsimp only <;> eng
  all_goals first
    | exact keeps_control_refl _
    | (simp [KeepsControl]; done)

/-! ## Eng9d -/

theorem FrameOf.weaken {k t : Prop} {a b : Still} (h : FrameOf k t a b) : FrameOf k t a b := h
theorem Goes.mono {q n C C'} {a b : core.engine.Engine} (h : Goes q n C a b) (hC : ∀ x, C x → C' x) : Goes q none C' a b := by
  obtain ⟨h1, h2, h3⟩ := h
  refine ⟨h1, ?_, h3⟩
  rcases h2 with h2 | h2
  · exact Or.inl (h2.mono id id (fun _ _ => trivial) hC)
  · exact Or.inr (h2.mono id id hC)
theorem Goes.any {q n K V} {a b : core.engine.Engine} (h : Goes q n (May NoCommand NoSave) a b) : Goes q none (May K V) a b :=
  h.mono (fun _ h => h.any)
theorem Goes.after {q m n C} {a b c : core.engine.Engine} (h1 : Calm True True m C a b) (h2 : Goes q n C b c) : Goes q none C a c := by
  obtain ⟨h3, h4, h5⟩ := h2
  refine ⟨h3, ?_, h5⟩
  rcases h4 with h4 | h4
  · exact Or.inl (h1.trans_any h4)
  · exact Or.inr (HaltOf.after h1 h4)
theorem Goes.still {q n C} {a b : core.engine.Engine} (h : Inv q b) (h1 : Calm True True n C a b) (h2 : Tidy b) : Goes q none C a b :=
  ⟨h, Or.inl h1.any, h2⟩
theorem CalmOf.wide {k t n K V} {a b : Seen} (h : CalmOf k t n (May NoCommand NoSave) a b) : CalmOf k t n (May K V) a b :=
  h.mono id id (fun _ h => h) (fun _ h => h.any)
theorem Goes.afterSave {q m n K} {a b c : core.engine.Engine} (h1 : Calm True True m (May NoCommand NoSave) a b)
    (h2 : Goes q n (May K (MaySave b.view.fields.val)) b c) : Goes q none (May K (MaySave a.view.fields.val)) a c :=
  Goes.after h1.wide (h2.mono (fun _ h => h.save (h1.frame.fields trivial)))

/-- What may be told to be run: the command at this place, if it is awake. -/
def RunAt (cs : List core.view.Command) (place : Std.Usize) : core.ids.CommandId → Prop := fun id =>
  ∃ c, cs[place.val]? = some c ∧ c.id = id ∧ c.asleep = false

theorem commit_goes (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.commit self place) (Goes q none (May NoCommand (MaySave self.view.fields.val)) self) := by
  refine T.mono (core.engine.edit.Engine.commit.sp q self place h) ?_
  rintro r - ⟨h1, h2, h3, h4, h5⟩
  exact ⟨h1, h2, by unfold Tidy; rw [h3, h4, h5]; exact ht⟩
theorem save_goes (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.save self) (Goes q none (May NoCommand (MaySave self.view.fields.val)) self) := by
  refine T.mono (core.engine.edit.Engine.save.sp q self h) ?_
  rintro r - ⟨h1, h2, h3, h4, h5⟩
  refine ⟨h1, h2, ?_⟩
  unfold Tidy; rw [h3, h4]
  rcases h5 with h5 | h5 <;> rw [h5]
  · exact ht
  · exact fun hn => ⟨(ht hn).1, rfl⟩
theorem enter_goes (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.enter self place) (fun r => Inv q r.2 ∧
      Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧ Tidy r.2) := by
  refine T.mono (core.engine.edit.Engine.enter.sp q self place h) ?_
  rintro ⟨b, r⟩ - ⟨h1, h2, h3, h4⟩
  refine ⟨h1, h2, ?_⟩
  cases b with
  | false => rw [h3 rfl]; exact ht
  | true => exact fun hn => absurd (h4 rfl).1 hn
theorem put_weak (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (v : core.field.Value) (h : Inv q self) :
    T True (core.engine.edit.Engine.put self place v) (fun r => Inv q r ∧
      Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) := by
  refine T.mono (core.engine.edit.Engine.put.sp self place v) ?_
  intro r _ h1
  flat
  all_goals subst_vars
  all_goals exact ⟨by inv, by calm, rfl, rfl, rfl⟩

theorem core.engine.edit.Engine.flip.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.flip self place) (Goes q none (May NoCommand (MaySave self.view.fields.val)) self) := by
  unfold core.engine.edit.Engine.flip
  refine T.bind (T.of (core.engine.focus.Engine.is_ready.sp _ _)) ?_
  intro b _ hb
  split
  swap
  · exact T.ok (Goes.still h (CalmOf.refl _ _ (some 0) _ _) ht)
  replace hb := hb (by assumption)
  refine T.bind (T.of (core.engine.focus.Engine.field_id.sp _)) ?_
  intro fr _ _
  refine T.bind (T.of (core.engine.edit.Engine.is_changed.sp _)) ?_
  intro b1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro unsaid _ _
  refine T.bind (leave_weak q self h) ?_
  rintro s1 - ⟨h1, h2, h3, h4, h5, h6, -⟩
  have hl : place.val < s1.view.fields.val.length := (h2.frame.fields trivial).1 ▸ hb
  refine T.bind (T.of (core.engine.focus.Engine.focus_field.sp _ _)) ?_
  rintro _ - rfl
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = .Field) ?_ ?_
  · eng
    all_goals exact ⟨by inv, by calm, rfl⟩
  clear h1 h2 h3 h4 h5 h6 hl
  rintro s2 - ⟨h1, h2, h3⟩
  have ht2 : Tidy s2 := fun hn => absurd h3 hn
  refine T.bind (T.of (core.engine.edit.Engine.value_at.sp _ _)) ?_
  intro o _ _
  have k : T True (ok s2) (Goes q none (May NoCommand (MaySave self.view.fields.val)) self) := T.ok (Goes.still h1 h2.wide ht2)
  split
  · exact k
  split <;> try exact k
  refine T.bind (put_weak q s2 _ _ h1) ?_
  rintro s3 - ⟨h4, h5, h6, h7, h8⟩
  have ht3 : Tidy s3 := fun hn => absurd (h6.trans h3) hn
  have h9 := h2.trans h5 (r := some 0) (by simp [Within])
  refine T.bind (T.of (core.engine.edit.Engine.zone_at.sp _ _)) ?_
  intro o1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b2 _ _
  split
  · exact T.ok (Goes.still h4 h9.wide ht3)
  · exact T.mono (commit_goes q s3 place h4 ht3) (fun r _ h => Goes.afterSave h9 h)

theorem core.engine.command.Engine.retry.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.retry self) (Goes q none (May NoCommand (MaySave self.view.fields.val)) self) := by
  unfold core.engine.command.Engine.retry
  refine T.bind (T.of (core.engine.command.Engine.failed_field.sp _)) ?_
  intro o _ _
  split
  · exact T.ok (Goes.still h (CalmOf.refl _ _ (some 0) _ _) ht)
  refine T.bind (T.of (core.engine.command.Engine.wanted_at.sp _ _)) ?_
  intro o1 _ _
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit) ?_ ?_
  · split
    · exact T.ok ⟨h, CalmOf.refl _ _ _ _ _, rfl, rfl, rfl⟩
    · exact put_weak q self _ _ h
  rintro s1 - ⟨h1, h2, h3, h4, h5⟩
  have ht1 : Tidy s1 := by unfold Tidy; rw [h3, h4, h5]; exact ht
  exact T.mono (commit_goes q s1 _ h1 ht1) (fun r _ h => Goes.afterSave h2 h)

theorem core.engine.command.Engine.take_theirs.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) :
    T True (core.engine.command.Engine.take_theirs self place) (fun r => Inv q r.2 ∧ Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧
      r.2.focus = self.focus ∧ r.2.field = self.field ∧ r.2.edit = self.edit) := by
  unfold core.engine.command.Engine.take_theirs
  eng
  all_goals (try dsimp only at *)
  all_goals exact ⟨by inv, by calm, rfl, rfl, rfl⟩
theorem core.engine.command.Engine.drop_failed.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.drop_failed self) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.drop_failed
  refine T.bind (T.of (core.engine.command.Engine.failed_field.sp _)) ?_
  intro o _ _
  split
  · exact T.ok (Goes.still h (CalmOf.refl _ _ (some 0) _ _) ht)
  refine T.bind (core.engine.command.Engine.take_theirs.sp q self _ h) ?_
  rintro ⟨theirs, s1⟩ - ⟨h1, h2, h3, h4, h5⟩
  dsimp only at h1 h2 h3 h4 h5
  simp only [uncurry_any]
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
  · split
    · exact T.ok ⟨h1, h2, by unfold Tidy; rw [h3, h4, h5]; exact ht⟩
    · refine T.mono (put_weak q s1 _ _ h1) ?_
      rintro s2 - ⟨h6, h7, h8, h9, h10⟩
      exact ⟨h6, h2.trans h7 (by simp [Within]), by unfold Tidy; rw [h8, h9, h10, h3, h4, h5]; exact ht⟩
  clear h1 h2 h3 h4 h5
  rintro s2 - ⟨h1, h2, h3⟩
  eng
  all_goals (try dsimp only at *)
  · exact Goes.still h1 h2 h3
  all_goals exact ⟨by inv, by did, h3⟩

/-! ## Eng10d -/

theorem Goes.refl {q C} {a : core.engine.Engine} (h : Inv q a) (ht : Tidy a) : Goes q none C a a :=
  ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
theorem core.engine.command.Engine.lead.sp (q : Prop) (C : core.input.Effect → Prop) (self : core.engine.Engine) (x : core.input.Effect)
    (goto : core.view.Goto) (d : Option core.ids.Label) (h : Inv q self) (ht : Tidy self)
    (hC : ∀ y, May NoCommand NoSave y → C y) (hx : (∃ id, x = .Command id none) ∨ x = .LookAgain) (hx2 : C x) :
    T True (core.engine.command.Engine.lead self x goto d) (Goes q none C self) := by
  unfold core.engine.command.Engine.lead
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
  · split
    · exact T.ok ⟨by inv, by calm, fun hn => ⟨(ht hn).1, rfl⟩⟩
    · refine T.bind (T.of (core.engine.edit.Engine.grab.sp _)) ?_
      intro o _ _
      refine T.mono (leave_weak q { self with in_hand := o } (by inv)) ?_
      rintro r - ⟨h1, h2, h3, h4, h5, h6, -⟩
      exact ⟨h1, h2, fun hn => ⟨h4.trans (ht (h3 ▸ hn)).1, h5⟩⟩
  rintro s1 - ⟨h1, h2, h3⟩
  replace h2 := h2.mono id id (fun _ h => h) hC
  refine T.bind (T.of (core.engine.edit.Engine.left_word.sp _)) ?_
  intro left _ _
  rcases hx with ⟨id, rfl⟩ | rfl
  all_goals
    eng
    exact ⟨by inv, by did, h3⟩

theorem core.engine.command.Engine.f5.sp (q : Prop) (C : core.input.Effect → Prop) (self : core.engine.Engine) (ci : Option core.ids.CommandId)
    (goto : Option core.view.Goto) (d : Option core.ids.Label) (h : Inv q self) (ht : Tidy self)
    (hC : ∀ y, May NoCommand NoSave y → C y) (hx : ∀ i, ci = some i → C (.Command i none)) :
    T True (core.engine.command.Engine.f5 self ci goto d) (Goes q none C self) := by
  unfold core.engine.command.Engine.f5
  refine T.bind (Q := fun x => ((∃ id, x = .Command id none) ∨ x = .LookAgain) ∧ C x) ?_ ?_
  · split
    · exact T.ok ⟨Or.inr rfl, hC _ trivial⟩
    · exact T.ok ⟨Or.inl ⟨_, rfl⟩, hx _ rfl⟩
  rintro x - ⟨hx1, hx2⟩
  have k : T True (core.engine.command.Engine.lead { self with memory := { self.memory with service := none } } x (goto.getD .Back) d) (Goes q none C self) := by
    refine T.mono (core.engine.command.Engine.lead.sp q C _ x _ d (by inv) ht hC hx1 hx2) ?_
    intro r _ hr
    refine Goes.after (m := some 0) ?_ hr
    exact CalmOf.mono (by calm) id id (fun _ h => h) hC
  split
  · dsimp only
    refine T.bind (Q := fun p => ∃ b, p.1 = { self.view with bar := b }) ?_ ?_
    · split
      · exact T.ok ⟨_, rfl⟩
      · refine T.bind (Q := fun _ => True) ?_ ?_
        · eng
          all_goals trivial
        rintro ⟨t, b⟩ - -
        exact T.ok ⟨_, rfl⟩
    rintro ⟨v, bad⟩ - ⟨b, h1⟩
    dsimp only at h1; subst h1
    simp only [uncurry_any]
    refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
    · eng
      all_goals exact ⟨by inv, by calm, ht⟩
    rintro s1 - ⟨h1, h2, h3⟩
    replace h2 := h2.mono id id (fun _ h => h) hC
    rcases hx1 with ⟨id, rfl⟩ | rfl
    all_goals
      eng
      exact ⟨by inv, by did, h3⟩
  · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
    intro b _ _
    split
    · split
      · exact k
      · refine T.bind (T.of (core.view.Panel.facts.sp _ _)) ?_
        intro o _ _
        split
        · exact k
        · split
          · exact k
          · refine T.mono (core.engine.act.Engine.lay_over.sp q self _ _ h) ?_
            rintro r - ⟨h1, h2, h3, h4, h5⟩
            exact Goes.still h1 (h2.mono id id (fun _ h => h) hC) (by unfold Tidy; rw [h3, h4, h5]; exact ht)
    · exact k

theorem core.engine.command.Engine.look_again.sp (q : Prop) (self : core.engine.Engine) (from' : Option core.ids.CommandId) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.look_again self from') (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.look_again
  split
  · refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
    · eng
      all_goals exact ⟨by inv, by calm, ht⟩
    rintro s1 - ⟨h1, h2, h3⟩
    split
    · exact T.ok (Goes.still h1 h2 h3)
    · eng
      exact ⟨by inv, by did, h3⟩
  · exact core.engine.command.Engine.f5.sp q _ self none _ _ h ht (fun _ h => h) (by simp)

theorem set_keeps_command {C : alloc.vec.Vec core.view.Command} {i : Std.Usize} {c : core.view.Command} {h'}
    (h : C.val[i.val]? = some c) :
    EachR KeepsCommand C.val (alloc.vec.Vec.mk (C.slice.set_opt i (some { c with holding := h' }))).val := by
  simp only [vec_mk_val, slice_set_some, vec_slice_val]
  exact EachR.set KeepsCommand.refl h ⟨_, rfl⟩
theorem set_got_command {C : alloc.vec.Vec core.view.Command} {i : Std.Usize} :
    EachR KeepsCommand C.val (alloc.vec.Vec.mk (C.slice.set_opt i C.val[i.val]?)).val := by
  cases h : C.val[i.val]? with
  | none => rw [slice_set_none]; exact EachR.refl KeepsCommand.refl _
  | some c => exact set_keeps_command (c := c) (h' := c.holding) h
theorem calm_commands {q : Prop} {self : core.engine.Engine} {C : alloc.vec.Vec core.view.Command} (h : Inv q self) (hc : EachR KeepsCommand self.view.commands.val C.val) :
    Inv q { self with view := { self.view with commands := C } } ∧
      Calm True True (some 0) (May NoCommand NoSave) self { self with view := { self.view with commands := C } } :=
  ⟨by inv, ⟨⟨rfl, fun _ => rfl, fun _ _ h => Or.inl h, fun _ => ⟨rfl, rfl, rfl, rfl, SameRows.refl _⟩, fun _ => EachR.refl KeepsField.refl _, fun _ => hc⟩,
    ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩⟩
theorem core.engine.command.Engine.hold_command.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (on : Bool) (h : Inv q self) :
    T False (core.engine.command.Engine.hold_command self place on) (fun r => ∃ C, r = { self with view := { self.view with commands := C } } ∧
      Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r) := by
  unfold core.engine.command.Engine.hold_command
  sq_simp
  split
  · exact T.ok ⟨_, rfl, calm_commands h (EachR.refl KeepsCommand.refl _)⟩
  · rename_i c hc
    split
    · exact T.ok ⟨_, rfl, calm_commands h set_got_command⟩
    · exact T.ok ⟨_, rfl, calm_commands h (set_keeps_command hc)⟩

theorem core.engine.command.Engine.reveal.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (field : core.ids.FieldId) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.reveal self place field) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.reveal
  sq_simp
  refine T.bind (Q := fun p => EachR KeepsCommand self.view.commands.val p.1.val) ?_ ?_
  · split
    · exact T.ok (EachR.refl KeepsCommand.refl _)
    · rename_i c hc
      split
      · exact T.ok set_got_command
      · exact T.ok (set_keeps_command hc)
  rintro ⟨v, on⟩ - h1
  dsimp only at h1
  obtain ⟨h2, h3⟩ := calm_commands h h1
  simp only [uncurry_any]
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
  · split
    · refine T.bind (T.of (core.engine.focus.Engine.field_id.sp _)) ?_
      intro o1 _ _
      refine T.bind (T.of (core.plain.is.sp _ _ _ _ (by eqs))) ?_
      intro b1 _ _
      split
      · exact T.ok ⟨h2, h3, ht⟩
      · refine T.bind (T.of (core.view.View.field_place.sp _ _ _)) ?_
        intro o2 _ _
        split
        · exact T.ok ⟨h2, h3, ht⟩
        · refine T.bind (enter_goes q _ _ h2 ht) ?_
          rintro ⟨b, r⟩ - ⟨h4, h5, h6⟩
          exact T.ok ⟨h4, h3.trans h5 (by simp [Within]), h6⟩
    · exact T.ok ⟨h2, h3, ht⟩
  clear h1 h2 h3
  rintro s1 - ⟨h1, h2, h3⟩
  eng
  exact ⟨by inv, by did, h3⟩

theorem core.engine.command.Engine.refuse.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.refuse self) (fun r => Inv q r.2 ∧ Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧ Tidy r.2 ∧
      (r.1 = false → r.2 = self)) := by
  unfold core.engine.command.Engine.refuse
  refine T.bind (T.of (core.engine.command.Engine.first_wrong.sp _)) ?_
  intro o _ _
  split
  · exact T.ok ⟨h, CalmOf.refl _ _ _ _ _, ht, fun _ => rfl⟩
  refine T.bind (enter_goes q { self with edit := none } _ (by inv) (fun hn => ⟨(ht hn).1, rfl⟩)) ?_
  rintro ⟨b, s1⟩ - ⟨h1, h2, h3⟩
  dsimp only at h1 h2 h3
  replace h2 : Calm True True (some 0) (May NoCommand NoSave) self s1 := h2
  sq_simp
  split
  · exact T.ok ⟨by inv, h2, h3, by simp⟩
  · refine T.bind (T.of (core.field.Control.hold_wrong_part.sp _)) ?_
    intro c _ hc
    refine T.ok ⟨by inv, h2.trans (n := 0) ?_ (by simp [Within]), h3, by simp⟩
    clear h2
    calm

/-! ## Eng11d -/

theorem core.engine.command.Engine.act_at_once.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self)
    (hw : ∀ c, self.view.commands.val[place.val]? = some c → c.asleep = false) :
    T True (core.engine.command.Engine.act_at_once self place) (Goes q none (May (RunAt self.view.commands.val place) NoSave) self) := by
  unfold core.engine.command.Engine.act_at_once
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro owner _ _
  sq_simp
  split
  · exact T.ok (Goes.refl h ht)
  rename_i c hc
  have hr : RunAt self.view.commands.val place c.id := ⟨c, hc, rfl, hw c hc⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro on _ _
  refine T.bind (Q := fun p => ∃ r : core.engine.Engine, p = (r.panel, r.state, r.view, r.drawing, r.shut, r.selected, r.focus, r.field, r.edit, r.search_text,
      r.search_chosen, r.search_before, r.memory, r.back, r.word, r.just_left, r.words, r.pointed, r.lent, r.laid, r.later, r.behind, r.in_hand, r.gesture,
      r.spent_until, r.calm_until, r.alt_since, r.counting, r.now, r.todo, r.after, r.out) ∧
      Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
  · split
    · exact T.ok ⟨self, rfl, h, CalmOf.refl _ _ _ _ _, ht⟩
    · refine T.bind (T.of (core.engine.command.Engine.hold_command.sp q _ _ _ h)) ?_
      rintro _ - ⟨C, rfl, h1, h2⟩
      refine T.bind (core.memory.Memory.press.sp _ _ _ _) ?_
      rintro _ - ⟨vs, rfl⟩
      exact T.ok ⟨{ self with view := { self.view with commands := C }, memory := { self.memory with pressed := vs } }, rfl, by inv, h2, ht⟩
  rintro _ - ⟨s1, rfl, h1, h2, h3⟩
  simp only [uncurry_any]
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b2 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro sy _ _
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) ?_ ?_
  · split
    · exact T.ok ⟨h1, h2, h3⟩
    · refine T.mono (T.of (core.engine.draw.Engine.say.sp _ _ _)) ?_
      rintro _ - ⟨w, n, l, rfl⟩
      exact ⟨by inv, h2, h3⟩
  clear h1 h2 h3
  rintro s2 - ⟨h1, h2, h3⟩
  eng
  refine ⟨by inv, ?_, h3⟩
  right
  halt

theorem core.engine.search.Engine.clear_search.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.clear_search self) (fun r => Inv q r ∧ Did True True none (May NoCommand NoSave) self r ∧ Loose r) := by
  unfold core.engine.search.Engine.clear_search
  refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
  intro b _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro o _ _
  refine T.bind (T.of (core.text.Selection.at.sp _)) ?_
  intro s _ _
  exact core.engine.search.Engine.look_up.sp q _ (by inv) ht

def runRest (self : core.engine.Engine) (c : core.view.Command) (place : Std.Usize) : Result core.engine.Engine := do
      let b1 ←
        core.view.Chord.Insts.CoreCmpPartialEqChord.eq c.key
          (core.view.Chord.F 5#u8)
      if b1
      then core.engine.command.Engine.f5 self (some c.id) c.goto c.done
      else
        let b2 ←
          core.view.Chord.Insts.CoreCmpPartialEqChord.eq c.key
            (core.view.Chord.F 1#u8)
        if b2
        then
          let b3 := core.option.Option.is_none c.goto
          if b3
          then core.engine.settings.Engine.open_log self
          else
            match c.goto with
            | none => core.engine.command.Engine.act_at_once self place
            | some goto =>
              core.engine.command.Engine.lead self
                (core.input.Effect.Command c.id none) goto c.done
        else
          match c.goto with
          | none => core.engine.command.Engine.act_at_once self place
          | some goto =>
            core.engine.command.Engine.lead self (core.input.Effect.Command
              c.id none) goto c.done

theorem runRest.sp (q : Prop) (self : core.engine.Engine) (c : core.view.Command) (place : Std.Usize) (h : Inv q self) (ht : Tidy self)
    (hc : self.view.commands.val[place.val]? = some c) (hw : c.asleep = false) :
    T True (runRest self c place) (Goes q none (May (RunAt self.view.commands.val place) NoSave) self) := by
  have hr : RunAt self.view.commands.val place c.id := ⟨c, hc, rfl, hw⟩
  have k1 : ∀ goto d, T True (core.engine.command.Engine.lead self (core.input.Effect.Command c.id none) goto d)
      (Goes q none (May (RunAt self.view.commands.val place) NoSave) self) := fun goto d =>
    core.engine.command.Engine.lead.sp q _ self _ goto d h ht (fun _ h => h.any) (Or.inl ⟨_, rfl⟩) hr
  have k2 := core.engine.command.Engine.act_at_once.sp q self place h ht (fun c' h' => by rw [hc] at h'; cases h'; exact hw)
  unfold runRest
  refine T.bind (T.of (core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp _ _)) ?_
  intro b1 _ _
  split
  · exact core.engine.command.Engine.f5.sp q _ self _ _ _ h ht (fun _ h => h.any) (fun i hi => by cases hi; exact hr)
  refine T.bind (T.of (core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp _ _)) ?_
  intro b2 _ _
  split
  · dsimp only
    split
    · exact T.mono (core.engine.settings.Engine.open_log.sp q self h ht) (fun _ _ h => h.any)
    · split
      · exact k2
      · exact k1 _ _
  · split
    · exact k2
    · exact k1 _ _

def runAsk (self : core.engine.Engine) (c : core.view.Command) (place : Std.Usize) : Result core.engine.Engine := do
  if c.primary
  then
    let (b1, self1) ← core.engine.command.Engine.refuse self
    if b1
    then ok self1
    else runRest self1 c place
  else runRest self c place
theorem runAsk.sp (q : Prop) (self : core.engine.Engine) (c : core.view.Command) (place : Std.Usize) (h : Inv q self) (ht : Tidy self)
    (hc : self.view.commands.val[place.val]? = some c) (hw : c.asleep = false) :
    T True (runAsk self c place) (Goes q none (May (RunAt self.view.commands.val place) NoSave) self) := by
  unfold runAsk
  split
  · refine T.bind (core.engine.command.Engine.refuse.sp q self h ht) ?_
    rintro ⟨b, s1⟩ - ⟨h1, h2, h3, h4⟩
    dsimp only at h1 h2 h3 h4
    simp only [uncurry_any]
    split
    · exact T.ok (Goes.still h1 h2.wide h3)
    · rw [h4 (by simp_all)]
      exact runRest.sp q self c place h ht hc hw
  · exact runRest.sp q self c place h ht hc hw

theorem core.engine.command.Engine.run_command.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run_command self place) (fun r => Inv q r ∧ Did True True none (May (RunAt self.view.commands.val place) NoSave) self r ∧ Loose r) := by
  have low : ∀ {r}, Goes q none (May (RunAt self.view.commands.val place) NoSave) self r → Inv q r ∧ Did True True none (May (RunAt self.view.commands.val place) NoSave) self r ∧ Loose r :=
    fun h => ⟨h.1, h.2.1, Or.inl h.2.2⟩
  unfold core.engine.command.Engine.run_command
  sq_simp
  split
  · exact T.ok (low (Goes.refl h ht))
  rename_i c hc
  have ks : T True (do
        let self1 ← core.engine.command.Engine.say_why self c.why
        core.engine.Engine.tell self1 (core.input.Effect.Refused c.id)) (fun r => Inv q r ∧ Did True True none (May (RunAt self.view.commands.val place) NoSave) self r ∧ Loose r) := by
    eng
    exact ⟨by inv, by did, Or.inl ht⟩
  split
  · split
    · exact ks
    · rename_i hw
      refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
      intro b _ _
      split
      · exact T.mono (runAsk.sp q self c place h ht hc (by simpa using hw)) (fun _ _ h => low h)
      · exact T.mono (runRest.sp q self c place h ht hc (by simpa using hw)) (fun _ _ h => low h)
  · exact T.mono (core.engine.command.Engine.look_again.sp q self _ h ht) (fun _ _ h => low h.any)
  · exact T.mono (core.engine.settings.Engine.settings.sp q self _ h ht) (fun _ _ h => low h.any)
  · split
    · exact ks
    · rename_i hw
      refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
      intro b _ _
      split
      · exact T.mono (runAsk.sp q self c place h ht hc (by simpa using hw)) (fun _ _ h => low h)
      · refine T.bind (leave_weak q self h) ?_
        rintro s1 - ⟨h1, h2, h3, h4, h5, h6, -⟩
        refine T.bind (T.of (core.engine.focus.Engine.focus_search.sp _)) ?_
        rintro s2 - h7
        have h8 : Inv q s2 ∧ Calm True True (some 0) (May NoCommand NoSave) self s2 ∧ Tidy s2 := by
          rcases h7 with ⟨h7, rfl⟩ | ⟨h7, ch, rfl⟩
          · exact ⟨h1, h2, fun hn => ⟨h4.trans (ht (h3 ▸ hn)).1, h5⟩⟩
          · exact ⟨by inv, h2, fun _ => ⟨rfl, rfl⟩⟩
        obtain ⟨h9, h10, h11⟩ := h8
        refine T.mono (core.engine.search.Engine.clear_search.sp q s2 h9 h11) ?_
        rintro r - ⟨h12, h13, h14⟩
        refine ⟨h12, ?_, h14⟩
        rcases h13 with h13 | h13
        · exact Or.inl (h10.trans_any h13).wide
        · exact Or.inr (HaltOf.after h10.wide (h13.mono id id (fun _ h => h.any)))
  · split
    · exact ks
    · exact T.mono (core.engine.command.Engine.reveal.sp q self _ _ h ht) (fun _ _ h => low h.any)
  · split
    · exact ks
    · rename_i hw
      refine T.bind (T.of (core.engine.draw.Engine.say.sp _ _ _)) ?_
      rintro _ - ⟨w, n, l, rfl⟩
      have h1 : Inv q { self with word := w, words := n, later := l } := by inv
      refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
      intro b _ _
      split
      · exact T.mono (runAsk.sp q _ c place h1 ht hc (by simpa using hw)) (fun _ _ h => low h)
      · exact T.mono (runRest.sp q _ c place h1 ht hc (by simpa using hw)) (fun _ _ h => low h)

/-! ## Eng12a -/

theorem core.engine.search.Engine.say_left.sp (q : Prop) (self : core.engine.Engine) (l : core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.say_left self l) (Goes q (some 0) (May NoCommand NoSave) self) := by
  unfold core.engine.search.Engine.say_left
  eng
  exact ⟨by inv, by did, ht⟩

theorem core.engine.command.Engine.command_leads.sp (q : Prop) (self : core.engine.Engine) (state : core.ids.StateId) (goto : core.view.Goto)
    (d : Option core.ids.Label) (l : Option core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.command_leads self state goto d l) (Goes q (some 2) (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.command_leads
  refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
  rintro t - ⟨h3, h4⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  split
  · refine T.mono (core.engine.draw.Engine.go.sp q _ _ (by inv)) ?_
    rintro r - ⟨h5, h6, b, m, t', O', rfl⟩
    exact ⟨h5, by did, ht⟩
  · exact T.ok ⟨by inv, by did, ht⟩

theorem core.engine.command.Engine.command_led.sp (q : Prop) (self : core.engine.Engine) (d : Option core.ids.Label)
    (l : Option core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.command_led self d l) (Goes q (some 0) (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.command_led
  have h0 : Inv q { self with in_hand := none } := by inv
  split
  · split
    · exact T.ok ⟨h0, by did, ht⟩
    · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
      intro b _ _
      split
      · exact T.ok ⟨h0, by did, ht⟩
      · exact core.engine.search.Engine.say_left.sp q _ _ h0 ht
  · eng
    all_goals exact ⟨by inv, by did, ht⟩

theorem core.engine.command.Engine.looked.sp (q : Prop) (self : core.engine.Engine) (state : core.ids.StateId) (n w : Std.U32) (s b : Bool)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.looked self state n w s b) (Goes q (some 0) (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.looked
  have h0 : Inv q { self with pointed := none } := by inv
  have k0 : Goes q (some 0) (May NoCommand NoSave) self { self with pointed := none } := ⟨h0, by did, ht⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  dsimp only
  split
  · exact T.ok k0
  split
  · exact T.ok k0
  split
  · exact T.ok k0
  split
  · exact T.ok k0
  split
  · refine T.mono (core.engine.act.Engine.settle.sp q _ _ _ h0) ?_
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    exact ⟨h1, Or.inl h2, by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht hn⟩
  split
  · eng
    exact ⟨by inv, by did, ht⟩
  · eng
    exact ⟨by inv, by did, ht⟩

theorem core.engine.command.Engine.next_tab.sp (q : Prop) (self : core.engine.Engine) (f : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.next_tab self f) (Goes q none (May NoCommand NoSave) self) := by
  unfold core.engine.command.Engine.next_tab
  refine T.bind (T.of (core.engine.focus.Engine.page_seen.sp _)) ?_
  intro b _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro awake _ _
  dsimp only
  have k : ∀ i, T True (core.engine.command.Engine.open_tab self i) (Goes q none (May NoCommand NoSave) self) :=
    fun i => core.engine.command.Engine.open_tab.sp q self i h ht
  have k1 : T True (do
      let b1 ← alloc.vec.Vec.is_empty awake
      if b1
      then ok self
      else
        let s := alloc.vec.Vec.deref awake
        let o1 ← core.engine.command.Engine.open_among self s
        let i1 := alloc.vec.Vec.len awake
        let next ← core.engine.command.next_in_ring o1 i1 f
        let s1 := alloc.vec.Vec.deref awake
        let o2 ← core.plain.at core.marker.CopyUsize s1 next
        match o2 with
        | none => ok self
        | some place => core.engine.command.Engine.open_tab self place) (Goes q none (May NoCommand NoSave) self) := by
    refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
    intro b _ _
    split
    · exact T.ok (Goes.refl h ht)
    refine T.bind (T.of (core.engine.command.Engine.open_among.sp _ _)) ?_
    intro o1 _ _
    refine T.bind (T.of (core.engine.command.next_in_ring.sp _ _ _)) ?_
    intro nx _ _
    sq_simp
    split
    · exact T.ok (Goes.refl h ht)
    · exact k _
  split
  · refine T.bind (T.of (core.engine.command.Engine.why_a_tab_sleeps.sp _)) ?_
    intro o _ _
    split
    · exact k1
    · refine T.mono (T.of (core.engine.draw.Engine.say.sp _ _ _)) ?_
      rintro _ - ⟨w, n, l, rfl⟩
      exact ⟨by inv, by did, ht⟩
  · exact k1

/-- What a command of the user's may do. -/
def Ran (q : Prop) (K : core.ids.CommandId → Prop) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Did True True none (May K (MaySave self.view.fields.val)) self r ∧ Loose r
theorem May.mono {K K' : core.ids.CommandId → Prop} {V V' : core.ids.FieldId → core.field.Value → Prop} (hK : ∀ i, K i → K' i)
    (hV : ∀ i v, V i v → V' i v) (x : core.input.Effect) (h : May K V x) : May K' V' x := by
  cases x <;> first | exact hK _ h | exact hV _ _ h | trivial
theorem CalmOf.any' {k t n K V C} {a b : Seen} (h : CalmOf k t n C a b) (hC : ∀ x, C x → May K V x) : CalmOf k t none (May K V) a b :=
  h.any.mono id id (fun _ h => h) hC
theorem Did.mono' {k t n C C'} {a b : core.engine.Engine} (h : Did k t n C a b) (hC : ∀ x, C x → C' x) : Did k t none C' a b := by
  rcases h with h | h
  · exact Or.inl (h.any.mono id id (fun _ h => h) hC)
  · exact Or.inr (h.mono id id hC)
theorem Goes.ran {q n K K' V} {a b : core.engine.Engine} (h : Goes q n (May K V) a b) (hK : ∀ i, K i → K' i)
    (hV : ∀ i v, V i v → MaySave a.view.fields.val i v) : Ran q K' a b :=
  ⟨h.1, h.2.1.mono' (May.mono hK hV), Or.inl h.2.2⟩

/-- What a key or a press may run: an entry of the list of commands that is awake. -/
def HitRuns (self : core.engine.Engine) : core.engine.command.Hit → core.ids.CommandId → Prop
  | .Command i => RunAt self.view.commands.val i
  | _ => NoCommand
theorem core.engine.command.Engine.run.sp (q : Prop) (self : core.engine.Engine) (hit : core.engine.command.Hit) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run self hit) (Ran q (HitRuns self hit) self) := by
  unfold core.engine.command.Engine.run
  split
  · refine T.mono (core.engine.command.Engine.run_command.sp q self _ h ht) ?_
    rintro r - ⟨h1, h2, h3⟩
    exact ⟨h1, h2.mono' (May.mono (fun _ h => h) (fun _ _ h => False.elim h)), h3⟩
  · exact T.mono (core.engine.command.Engine.open_tab.sp q self _ h ht) (fun _ _ h => h.ran (fun _ h => h) (fun _ _ h => False.elim h))
  · exact T.mono (core.engine.command.Engine.retry.sp q self h ht) (fun _ _ h => h.ran (fun _ h => h) (fun _ _ h => h))
  · exact T.mono (core.engine.command.Engine.drop_failed.sp q self h ht) (fun _ _ h => h.ran (fun _ h => h) (fun _ _ h => False.elim h))
  · exact T.mono (core.engine.settings.Engine.open_log.sp q self h ht) (fun _ _ h => h.ran (fun _ h => h) (fun _ _ h => False.elim h))
  · exact T.mono (core.engine.command.Engine.look_again.sp q self _ h ht) (fun _ _ h => h.ran (fun _ h => h) (fun _ _ h => False.elim h))

theorem core.engine.command.Engine.run_by_id.sp (q : Prop) (self : core.engine.Engine) (id : core.ids.CommandId) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run_by_id self id) (Ran q (fun i => i = id ∧ ∃ p, RunAt self.view.commands.val p i) self) := by
  unfold core.engine.command.Engine.run_by_id
  refine T.bind (T.of (core.view.View.command_place.sp _ _)) ?_
  intro o _ ho
  split
  · exact T.ok (Goes.ran (Goes.refl (C := May NoCommand NoSave) h ht) (fun _ h => False.elim h) (fun _ _ h => False.elim h))
  · rename_i i _
    obtain ⟨c, hc, hi⟩ := ho i rfl
    refine T.mono (core.engine.command.Engine.run_command.sp q self _ h ht) ?_
    rintro r - ⟨h1, h2, h3⟩
    refine ⟨h1, h2.mono' (May.mono ?_ (fun _ _ h => False.elim h)), h3⟩
    rintro j ⟨d, hd, hj, hs⟩
    rw [hc] at hd; cases hd
    exact ⟨hj.symm.trans hi, i, c, hc, hj, hs⟩
theorem core.engine.command.Engine.run_primary.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run_primary self) (Ran q (fun i => core.engine.focus.Engine.primary self = ok (some i) ∧ ∃ p, RunAt self.view.commands.val p i) self) := by
  unfold core.engine.command.Engine.run_primary
  refine T.bind (T.of (core.engine.focus.Engine.primary.sp _)) ?_
  intro o ho _
  split
  · exact T.ok (Goes.ran (Goes.refl (C := May NoCommand NoSave) h ht) (fun _ h => False.elim h) (fun _ _ h => False.elim h))
  · refine T.mono (core.engine.command.Engine.run_by_id.sp q self _ h ht) ?_
    rintro r - ⟨h1, h2, h3⟩
    refine ⟨h1, h2.mono' (May.mono ?_ (fun _ _ h => h)), h3⟩
    rintro j ⟨rfl, hp⟩
    exact ⟨ho, hp⟩

/-! ## Eng12b -/

theorem core.engine.edit.put_on_its_way.sp (busy : alloc.vec.Vec core.memory.OnItsWay) (place : Option Std.Usize) (x : core.memory.OnItsWay) :
    T True (core.engine.edit.put_on_its_way busy place x) (fun r =>
      (∀ (i : Nat) b, r.val[i]? = some b → b = x ∨ busy.val[i]? = some b) ∧
      (∀ (i j : Nat), r.val[i]? = some x → r.val[j]? = some x → i ≠ j → (∃ k : Nat, busy.val[k]? = some x))) := by
  unfold core.engine.edit.put_on_its_way
  split
  · refine T.mono (push_sp _ _) ?_
    intro r _ hr
    rw [hr]
    refine ⟨fun i b hb => ?_, fun i j hi hj hn => ?_⟩
    · rw [List.getElem?_append] at hb
      split at hb
      · exact Or.inr hb
      · left; have := List.mem_of_getElem? hb; simpa using this
    · by_cases h1 : i < busy.val.length
      · rw [List.getElem?_append_left h1] at hi; exact ⟨i, hi⟩
      · by_cases h2 : j < busy.val.length
        · rw [List.getElem?_append_left h2] at hj; exact ⟨j, hj⟩
        · have a1 := lt_got hi
          have a2 := lt_got hj
          simp at a1 a2; omega
  · sq_simp
    split
    · refine T.ok ?_
      exact ⟨fun _ _ h => Or.inr h, fun i _ h1 _ _ => ⟨i, h1⟩⟩
    · refine T.ok ?_
      rename_i i _ y hy
      simp only [vec_mk_val, slice_set_some, vec_slice_val]
      refine ⟨fun j b hb => ?_, fun j k hj hk hn => ?_⟩
      · rw [List.getElem?_set] at hb
        split at hb
        · split at hb
          · cases hb; exact Or.inl rfl
          · cases hb
        · exact Or.inr hb
      · rw [List.getElem?_set] at hj hk
        split at hj
        · split at hk
          · omega
          · exact ⟨k, hk⟩
        · exact ⟨j, hj⟩

theorem save_ms : core.engine.SAVE_MS.val = 450 := by simp [core.engine.SAVE_MS]

theorem core.engine.edit.Engine.saved.sp (q : Prop) (self : core.engine.Engine) (id : core.ids.FieldId) (place : Std.Usize)
    (state : core.ids.StateId) (n : Std.U32) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.saved self id place state n) (Goes q (some 2) (May NoCommand NoSave) self) := by
  unfold core.engine.edit.Engine.saved
  refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
  intro b _ _
  refine T.bind (Q := Goes q (some 2) (May NoCommand NoSave) self) ?_ ?_
  · split
    · split
      · refine T.bind (core.engine.search.Engine.sift.sp q self true h) ?_
        rintro _ - ⟨m, st, sc, R, af, O, rfl, h1, h2, -⟩
        simp only [uncurry_any]
        exact T.ok ⟨h1, Or.inl h2, ht⟩
      · exact T.ok ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
    · exact T.ok ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
  rintro s1 - h1
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b1 _ _
  split
  · exact T.ok h1
  split
  · exact T.ok h1
  sq_simp
  split
  · exact T.ok h1
  rename_i f hf
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b2 _ _
  split
  · exact T.ok h1
  split
  · exact T.ok h1
  split
  · exact T.ok h1
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b3 _ _
  split
  · exact T.ok h1
  refine T.bind (T.of (core.engine.edit.Engine.left_name.sp _)) ?_
  intro after _ _
  refine T.bind (T.of (core.engine.edit.says_saved.sp _ _)) ?_
  intro sy _ _
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro owner _ _
  refine T.bind (Q := fun u => s1.panel.single = true → s1.memory.free_at.val ≤ s1.now.val + u.val) ?_ ?_
  · unfold core.engine.edit.Engine.queued_for
    split
    · refine T.ok ?_
      intro _
      have := usat_sub_val s1.memory.free_at s1.now
      simp only [core.num.U64.saturating_sub]
      omega
    · refine T.ok ?_
      intro h; simp_all
  intro u _ hu
  try sq_simp
  refine T.bind (T.of (core.memory.Memory.busy_place.sp _ _ _)) ?_
  intro at' _ _
  refine T.bind (core.engine.edit.put_on_its_way.sp _ _ _) ?_
  rintro v - ⟨hv1, hv2⟩
  obtain ⟨i1, i2, i3⟩ := h1
  have e1 := usat_add_val s1.now u
  have e2 := usat_add_val (UScalar.saturating_add s1.now u) core.engine.SAVE_MS
  have e3 := save_ms
  have e6 : U64.max = 18446744073709551615 := by first | rfl | scalar_tac | (simp [U64.max, U64.numBits, UScalarTy.numBits]; done) | (unfold U64.max; rfl) | decide
  have e4 : UScalar.max .U64 = 18446744073709551615 := by simp [UScalar.max]; exact e6
  have e5 : s1.memory.free_at.val ≤ 18446744073709551615 := by have := s1.memory.free_at.hBounds; scalar_tac
  simp only [core.num.U64.saturating_add] at *
  generalize UScalar.saturating_add s1.now u = a at *
  generalize UScalar.saturating_add a core.engine.SAVE_MS = z at *
  generalize UScalar.saturating_add s1.memory.saves 1#u64 = w at *
  have hx : ∀ x : core.memory.OnItsWay, x.queued_until = a → x.until = z →
      (∀ (i : Nat) b, v.val[i]? = some b → b = x ∨ s1.memory.busy.val[i]? = some b) →
      (∀ (i j : Nat), v.val[i]? = some x → v.val[j]? = some x → i ≠ j → (∃ k : Nat, s1.memory.busy.val[k]? = some x)) →
      Always q s1.panel.single s1.view.shape s1.view.rows.val s1.view.fields.val s1.view.question s1.shut s1.selected
        s1.focus s1.field s1.edit v.val z s1.todo s1.after ∧
      (∀ b ∈ v.val, b ∈ s1.memory.busy.val ∨ (s1.now.val < U64.max → s1.now.val < b.until.val)) := by
    intro x hq hz h1 h2
    have hq' := congrArg UScalar.val hq
    have hz' := congrArg UScalar.val hz
    constructor
    · refine { i1 with apartOk := ?_, freeOk := ?_ }
      · intro hs i j b c hn hb hc
        have hu := hu hs
        rcases h1 i b hb with rfl | hb'
        · rcases h1 j c hc with rfl | hc'
          · obtain ⟨k, hk⟩ := h2 i j hb hc hn
            have := i1.freeOk hs _ (List.mem_of_getElem? hk)
            left; omega
          · have := i1.freeOk hs _ (List.mem_of_getElem? hc')
            right; omega
        · rcases h1 j c hc with rfl | hc'
          · have := i1.freeOk hs _ (List.mem_of_getElem? hb')
            left; omega
          · exact i1.apartOk hs i j b c hn hb' hc'
      · intro hs b hb
        have hu := hu hs
        obtain ⟨k, hk⟩ := List.getElem?_of_mem hb
        rcases h1 k b hk with rfl | h
        · rw [hz]
        · have := i1.freeOk hs _ (List.mem_of_getElem? h); omega
    · intro b hb
      obtain ⟨k, hk⟩ := List.getElem?_of_mem hb
      rcases h1 k b hk with rfl | h
      · right; intro _; omega
      · exact Or.inl (List.mem_of_getElem? h)
  obtain ⟨h3, h4⟩ := hx _ rfl rfl hv1 hv2
  clear hv1 hv2 hx hu e1 e2 e4 e5 e6
  have low : ∀ (F : alloc.vec.Vec core.field.Field), EachR KeepsField s1.view.fields.val F.val →
      Goes q (some 2) (May NoCommand NoSave) self
        { s1 with view := { s1.view with fields := F }, memory := { s1.memory with busy := v, free_at := z, saves := w } } := by
    intro F hF
    have hf : FrameOf True True (still s1) (still { s1 with view := { s1.view with fields := F }, memory := { s1.memory with busy := v, free_at := z, saves := w } }) :=
      { FrameOf.refl True True (still s1) with busy := fun _ => h4, fields := fun _ => hF }
    refine ⟨h3.fields hF, ?_, i3⟩
    rcases i2 with ⟨f, o, t⟩ | ⟨f, o⟩
    · exact Or.inl ⟨f.trans hf, o, t⟩
    · exact Or.inr ⟨f.trans hf, o⟩
  refine T.ok (low _ (set_keeps KeepsField.refl hf ?_))
  keeps_one

theorem core.engine.edit.Engine.resume.sp (q : Prop) (self : core.engine.Engine) (c : core.memory.Carried) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.resume self c) (fun r => Inv q r.2 ∧ Calm True True (some 0) (May NoCommand NoSave) self r.2 ∧ Tidy r.2) := by
  unfold core.engine.edit.Engine.resume
  have k0 : Inv q self ∧ Calm True True (some 0) (May NoCommand NoSave) self self ∧ Tidy self := ⟨h, CalmOf.refl _ _ _ _ _, ht⟩
  refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  rename_i place _ _
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro o1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  split
  · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.field_seen.sp _ _)) ?_
  intro b1 _ _
  split
  swap
  · exact T.ok k0
  refine T.bind (core.engine.edit.Engine.enter.sp q self place h) ?_
  rintro ⟨b2, s1⟩ - ⟨h1, h2, h3, h4⟩
  dsimp only at h1 h2 h3 h4
  simp only [uncurry_any]
  split
  swap
  · refine T.ok ?_
    rw [h3 (by simp_all)]; exact k0
  obtain ⟨h5, h6, h7⟩ := h4 (by simp_all)
  refine T.bind (Q := fun o => o ≠ none → s1.edit ≠ none) ?_ ?_
  · split
    · exact T.ok (fun h => absurd rfl h)
    · rename_i he
      refine T.bind (T.of (core.field.Value.Insts.CoreCloneClone.clone.sp _)) ?_
      intro v _ _
      refine T.ok (fun _ => ?_)
      rw [he]; simp
  intro o2 _ ho
  have h8 : Inv q { s1 with edit := o2 } := { h1 with editOk := fun h => h1.editOk (ho h) }
  refine T.bind (T.of (core.engine.edit.Engine.value_at.sp _ _)) ?_
  intro o3 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro df _ _
  refine T.bind (Q := fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = .Field) ?_ ?_
  · have k1 : Inv q { s1 with edit := o2 } ∧ Calm True True (some 0) (May NoCommand NoSave) self { s1 with edit := o2 } ∧ ({ s1 with edit := o2 } : core.engine.Engine).focus = .Field := ⟨h8, h2, h5⟩
    split
    · split
      · exact T.ok k1
      · refine T.bind (T.of (core.field.Value.Insts.CoreCloneClone.clone.sp _)) ?_
        intro v _ _
        refine T.mono (put_weak q _ place v h8) ?_
        rintro r - ⟨a1, a2, a3, a4, a5⟩
        exact ⟨a1, h2.trans a2 (by simp [Within]), a3.trans h5⟩
    · exact T.ok k1
  clear h1 h2 h3 h4 h5 h6 h7 h8 ho k0
  rintro s2 - ⟨h1, h2, h3⟩
  have low : ∀ (F : alloc.vec.Vec core.field.Field), EachR KeepsField s2.view.fields.val F.val →
      Inv q { s2 with view := { s2.view with fields := F } } ∧
      Calm True True (some 0) (May NoCommand NoSave) self { s2 with view := { s2.view with fields := F } } ∧
      Tidy { s2 with view := { s2.view with fields := F } } := by
    intro F hF
    exact ⟨h1.fields hF, ⟨h2.frame.trans (FrameOf.newFields hF), h2.out, h2.todo⟩, fun hn => absurd h3 hn⟩
  sq_simp
  split
  · refine T.ok (low _ ?_)
    simpa using EachR.refl KeepsField.refl _
  rename_i f hf
  refine T.bind (Q := fun g => KeepsField f g) ?_ ?_
  · split
    · refine T.bind (T.of (core.field.copied.sp _)) ?_
      intro o5 _ _
      exact T.ok (by keeps_one)
    · exact T.ok (KeepsField.refl _)
  intro g _ hg
  refine T.bind (T.of (core.field.Control.hold.sp _ _)) ?_
  intro c1 _ hc
  have k : ∀ d, KeepsControl c1 d → KeepsField f { g with control := d, fresh := c.fresh } := by
    intro d hd
    refine KeepsField.trans _ _ _ hg ?_
    exact ⟨rfl, rfl, rfl, rfl, rfl, hc.trans hd, id⟩
  split
  all_goals (try exact T.ok (low _ (set_keeps KeepsField.refl hf (k _ (keeps_control_refl _)))))
  split
  · exact T.ok (low _ (set_keeps KeepsField.refl hf (k _ (keeps_control_refl _))))
  · refine T.bind (T.of (core.text.Selection.within.sp _ _)) ?_
    intro ch _ _
    refine T.ok (low _ (set_keeps KeepsField.refl hf (k _ ?_)))
    simp [KeepsControl]

theorem core.engine.edit.Engine.resume_or_tell.sp (q : Prop) (self : core.engine.Engine) (c : core.memory.Carried) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.resume_or_tell self c) (fun r => Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r) := by
  unfold core.engine.edit.Engine.resume_or_tell
  refine T.bind (core.engine.edit.Engine.resume.sp q self c h ht) ?_
  rintro ⟨b, s1⟩ - ⟨h1, h2, h3⟩
  dsimp only at h1 h2 h3
  simp only [uncurry_any]
  split
  · exact T.ok ⟨h1, h2, h3⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b1 _ _
  split
  · eng
    exact ⟨by inv, by calm, h3⟩
  · exact T.ok ⟨h1, h2, h3⟩

/-! ## Eng13a -/

theorem hold_shape (self : core.engine.Engine) (place : Std.Usize) (on : Bool) :
    T False (core.engine.command.Engine.hold_command self place on) (fun r => ∃ C, r = { self with view := { self.view with commands := C } } ∧
      EachR KeepsCommand self.view.commands.val C.val) := by
  unfold core.engine.command.Engine.hold_command
  sq_simp
  split
  · exact T.ok ⟨_, rfl, EachR.refl KeepsCommand.refl _⟩
  · rename_i c hc
    split
    · exact T.ok ⟨_, rfl, set_got_command⟩
    · exact T.ok ⟨_, rfl, set_keeps_command hc⟩

theorem core.engine.draw.Engine.fill_command.sp (self : core.engine.Engine) (place : Std.Usize) (owner : core.memory.Owner) :
    T False (core.engine.draw.Engine.fill_command self place owner) (fun r => ∃ C, r = { self with view := { self.view with commands := C } } ∧
      EachR KeepsCommand self.view.commands.val C.val) := by
  unfold core.engine.draw.Engine.fill_command
  have k0 : ∃ C, self = { self with view := { self.view with commands := C } } ∧ EachR KeepsCommand self.view.commands.val C.val :=
    ⟨_, rfl, EachR.refl KeepsCommand.refl _⟩
  sq_simp
  split
  · exact T.ok k0
  refine T.bind (T.of (core.memory.Memory.is_pressed.sp _ _ _)) ?_
  intro o1 _ _
  split
  · exact T.ok k0
  · exact hold_shape _ _ _

theorem core.engine.draw.Engine.fill_commands.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.fill_commands self) (fun r => ∃ C, r = { self with view := { self.view with commands := C } } ∧
      EachR KeepsCommand self.view.commands.val C.val) := by
  unfold core.engine.draw.Engine.fill_commands core.engine.draw.Engine.fill_commands_loop
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro owner _ _
  refine T.scan2 self.view.commands.val.length (vec_len_le _) (fun x => ∃ C, x = { self with view := { self.view with commands := C } } ∧
      EachR KeepsCommand self.view.commands.val C.val) ⟨_, rfl, EachR.refl KeepsCommand.refl _⟩ ?_
  rintro _ i ⟨C, rfl, h⟩
  unfold core.engine.draw.Engine.fill_commands_loop.body
  dsimp only
  split
  · rename_i hi
    refine T.bind (core.engine.draw.Engine.fill_command.sp _ _ _) ?_
    rintro _ - ⟨C', rfl, h'⟩
    sq_simp
    exact T.ok ⟨⟨_, rfl, h.trans KeepsCommand.trans h'⟩, by simpa using hi, rfl⟩
  · exact T.ok ⟨_, rfl, h⟩

theorem core.engine.draw.Engine.fill_field.sp (self : core.engine.Engine) (place : Std.Usize) (owner : core.memory.Owner) (st : Bool) :
    T False (core.engine.draw.Engine.fill_field self place owner st) (fun r => ∃ F, r = { self with view := { self.view with fields := F } } ∧
      EachR KeepsField self.view.fields.val F.val) := by
  unfold core.engine.draw.Engine.fill_field
  sq_simp
  split
  · exact T.ok ⟨_, rfl, EachR.refl KeepsField.refl _⟩
  rename_i f hf
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro asks _ _
  refine T.bind (T.of (core.engine.draw.Engine.kept.sp _ _ _ _)) ?_
  intro value _ _
  refine T.bind (T.of (core.memory.Memory.busy_place.sp _ _ _)) ?_
  intro o1 _ _
  try sq_simp
  split
  · exact T.ok ⟨_, rfl, set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, keeps_control_refl _, id⟩⟩
  refine T.bind (Q := fun p => KeepsControl f.control p.1) ?_ ?_
  · split
    · exact T.ok (keeps_control_refl _)
    · refine T.bind (T.of (core.field.Control.put.sp _ _)) ?_
      intro c _ hc
      exact T.ok hc
  rintro ⟨c, b⟩ - hc
  dsimp only at hc
  try simp only [uncurry_any]
  split
  · exact T.ok ⟨_, rfl, set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, hc, fun _ _ => rfl⟩⟩
  · exact T.ok ⟨_, rfl, set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, hc, id⟩⟩

theorem core.engine.draw.Engine.fill_fields.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.fill_fields self) (fun r => ∃ F, r = { self with view := { self.view with fields := F } } ∧
      EachR KeepsField self.view.fields.val F.val) := by
  unfold core.engine.draw.Engine.fill_fields core.engine.draw.Engine.fill_fields_loop
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro owner _ _
  refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
  intro st _ _
  refine T.scan2 self.view.fields.val.length (vec_len_le _) (fun x => ∃ C, x = { self with view := { self.view with fields := C } } ∧
      EachR KeepsField self.view.fields.val C.val) ⟨_, rfl, EachR.refl KeepsField.refl _⟩ ?_
  rintro _ i ⟨C, rfl, h⟩
  unfold core.engine.draw.Engine.fill_fields_loop.body
  dsimp only
  split
  · rename_i hi
    refine T.bind (core.engine.draw.Engine.fill_field.sp _ _ _ _) ?_
    rintro _ - ⟨C', rfl, h'⟩
    sq_simp
    exact T.ok ⟨⟨_, rfl, h.trans KeepsField.trans h'⟩, by simpa using hi, rfl⟩
  · exact T.ok ⟨_, rfl, h⟩

theorem core.engine.draw.Engine.draw_service.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.draw_service self) (fun r => ∃ b s t l, r = { self with view := { self.view with bar := b }, memory := { self.memory with service := s }, lent := t, laid := l }) := by
  unfold core.engine.draw.Engine.draw_service
  refine T.bind (Q := fun p => p.1 = self.panel) ?_ ?_
  · split
    · exact T.ok rfl
    · dsimp only
      by_cases hg : core.option.Option.is_none self.view.bar.look.goto = true
      · rw [if_pos hg]
        refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
        intro b _ _
        by_cases hb : b = true
        · rw [if_pos hb]; exact T.ok rfl
        · rw [if_neg hb]
          cases hr : self.panel.refresh <;> dsimp only <;> sq_simp <;> refine T.ok ?_ <;> simp [← hr]
      · rw [if_neg hg]; exact T.ok rfl
  rintro ⟨p, l⟩ - hp
  dsimp only at hp
  subst hp
  simp only [uncurry_any]
  refine T.bind (T.of (core.engine.focus.Engine.facts.sp _)) ?_
  intro o _ _
  refine T.bind (Q := fun p => ∃ s, p.2.2.1 = { self.memory with service := s }) ?_ ?_
  · split
    · exact T.ok ⟨self.memory.service, rfl⟩
    · refine T.bind (Q := fun p => ∃ s, p.2.2.1 = { self.memory with service := s }) ?_ ?_
      · split
        · refine T.bind (Q := fun _ => True) ?_ ?_
          · split <;> exact T.ok trivial
          rintro ⟨t2, t3⟩ - -
          exact T.ok ⟨_, rfl⟩
        · exact T.ok ⟨self.memory.service, rfl⟩
      rintro ⟨t1, l2, m1, b1⟩ - ⟨s, hs⟩
      dsimp only at hs
      subst hs
      simp only [uncurry_any]
      split
      · sq_simp
        exact T.ok ⟨_, rfl⟩
      · sq_simp
        exact T.ok ⟨_, rfl⟩
  rintro ⟨t, l1, m, b⟩ - ⟨s, hs⟩
  dsimp only at hs
  subst hs
  simp only [uncurry_any]
  refine T.mono (T.of (core.engine.draw.Engine.lend.sp _)) ?_
  rintro _ - ⟨b', l', rfl⟩
  exact ⟨_, _, _, _, rfl⟩

theorem core.engine.draw.Engine.draw_rows.sp (self : core.engine.Engine) :
    T False (core.engine.draw.Engine.draw_rows self) (fun r => ∃ R s t, r = { self with view := { self.view with rows := R, selected := s }, selected := t } ∧
      SameRows self.view.rows.val R.val ∧ ∀ k, t = some k → ∃ x ∈ R.val, x.id = k) := by
  unfold core.engine.draw.Engine.draw_rows
  try sq_simp
  refine T.bind (T.of (core.find.show_all.sp _)) ?_
  intro s1 _ hs
  refine T.bind (Q := fun p => SameRows self.view.rows.val p.1.val ∧ ∀ k, p.2.2 = some k → ∃ x ∈ p.1.val, x.id = k) ?_ ?_
  · split
    · exact T.ok ⟨by simpa using hs, by simp⟩
    · rename_i id hid
      refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
      intro o2 _ ho
      refine T.bind (Q := fun r => ∀ k, r = some k → ∃ x ∈ s1.val, x.id = k) ?_ ?_
      · split
        · rename_i h2
          refine T.ok ?_
          intro k hk
          rw [hid] at hk; cases hk
          cases o2 with
          | none => simp [core.option.Option.is_some] at h2
          | some j =>
            obtain ⟨x, h3, h4⟩ := ho j rfl
            exact ⟨x, by simpa using List.mem_of_getElem? h3, h4⟩
        · exact T.ok (by simp)
      intro o3 _ h3
      exact T.ok ⟨by simpa using hs, by simpa using h3⟩
  rintro ⟨v, o, o1⟩ - ⟨h1, h2⟩
  dsimp only at h1 h2
  simp only [uncurry_any]
  have k : ∀ (P : core.engine.Engine → Prop), P = P := fun _ => rfl
  have fr : ∀ (e : core.engine.Engine), e.view.rows = v → T False (do
      let o2 ← core.engine.focus.Engine.first_row e
      let o3 ← core.engine.focus.Engine.row_id e o2
      ok { self with view := { self.view with rows := v, selected := o }, selected := o3 })
      (fun r => ∃ R s t, r = { self with view := { self.view with rows := R, selected := s }, selected := t } ∧
      SameRows self.view.rows.val R.val ∧ ∀ k, t = some k → ∃ x ∈ R.val, x.id = k) := by
    intro e he
    refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
    intro o2 _ _
    refine T.bind (T.of (core.engine.focus.Engine.row_id.sp _ _)) ?_
    intro o3 _ h3
    rw [he] at h3
    exact T.ok ⟨_, _, _, rfl, h1, h3⟩
  split
  · split
    · exact T.ok ⟨_, _, _, rfl, h1, h2⟩
    · split
      · exact fr _ rfl
      · rename_i id hid
        refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
        intro o2 _ ho
        try sq_simp
        split
        · rename_i h2
          refine T.ok ⟨_, _, _, rfl, h1, ?_⟩
          intro k hk
          rw [hid] at hk; cases hk
          cases o2 with
          | none => simp [core.option.Option.is_some] at h2
          | some j =>
            obtain ⟨x, h3, h4⟩ := ho j rfl
            exact ⟨x, by simpa using List.mem_of_getElem? h3, h4⟩
        · exact fr _ rfl
  · exact T.ok ⟨_, _, _, rfl, h1, h2⟩

theorem core.engine.draw.Engine.draw_shape.sp (self : core.engine.Engine) (asks : Bool) :
    T False (core.engine.draw.Engine.draw_shape self asks) (fun r => ∃ s m, r = { self with shut := s, memory := { self.memory with shut := m } } ∧
      (s = true → self.view.shape = .Open ∨ self.view.shape = .Narrow)) := by
  unfold core.engine.draw.Engine.draw_shape
  refine T.bind (T.of (core.view.Shape.Insts.CoreCmpPartialEqShape.eq.sp _ _)) ?_
  intro nr _ hn
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split <;> exact T.ok trivial
  intro o _ _
  refine T.bind (Q := fun b => b = true → self.view.shape = .Open ∨ self.view.shape = .Narrow) ?_ ?_
  · split
    · split
      · exact T.ok (fun _ => Or.inr (by simp_all))
      · refine T.mono (T.of (core.view.Shape.Insts.CoreCmpPartialEqShape.eq.sp _ _)) ?_
        intro b _ hb h; left; simp_all
    · exact T.ok (by simp)
  intro cf _ hc
  split
  · rename_i h1
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b1 _ _
    split
    · split
      · exact T.ok ⟨_, _, rfl, by simp⟩
      · refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
        intro b2 _ _
        exact T.ok ⟨_, _, rfl, fun _ => hc h1⟩
    · exact T.ok ⟨_, _, rfl, by simp⟩
  · exact T.ok ⟨_, _, rfl, fun h => Or.inr (by simp_all)⟩

theorem core.engine.draw.Engine.tell_refused.sp (self : core.engine.Engine) (R : Slice core.ids.FieldId) :
    T True (core.engine.draw.Engine.tell_refused self R) (fun r => ∃ O xs, r = { self with out := O } ∧ O.val = self.out.val ++ xs ∧
      ∀ x ∈ xs, ∃ id, x = .DraftLost id) := by
  unfold core.engine.draw.Engine.tell_refused core.engine.draw.Engine.tell_refused_loop
  refine T.scan2 R.val.length (slice_len_le _) (fun r => ∃ O xs, r = { self with out := O } ∧ O.val = self.out.val ++ xs ∧
      ∀ x ∈ xs, ∃ id, x = .DraftLost id) ⟨_, [], rfl, by simp, by simp⟩ ?_
  rintro _ i ⟨O, xs, rfl, h1, h2⟩
  unfold core.engine.draw.Engine.tell_refused_loop.body
  sq_simp
  split
  · rename_i hi
    refine T.bind (Q := fun r => ∃ O xs, r = { self with out := O } ∧ O.val = self.out.val ++ xs ∧
      ∀ x ∈ xs, ∃ id, x = .DraftLost id) ?_ ?_
    · split
      · exact T.ok ⟨_, xs, rfl, h1, h2⟩
      · refine T.mono (core.engine.Engine.tell.sp _ _) ?_
        rintro _ - ⟨v, rfl, h3⟩
        refine ⟨_, _, rfl, by rw [h3]; dsimp only; rw [h1, List.append_assoc], ?_⟩
        intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact h2 x hx
        · simp at hx; exact ⟨_, hx⟩
    rintro r - hr
    try sq_simp
    exact T.ok ⟨hr, by simpa using hi, rfl⟩
  · exact T.ok ⟨_, xs, rfl, h1, h2⟩

theorem core.engine.draw.Engine.put_behind.sp (self : core.engine.Engine) (a b : Option core.memory.Carried) :
    T False (core.engine.draw.Engine.put_behind self a b) (fun r => ∃ x, r = { self with behind := x }) := by
  unfold core.engine.draw.Engine.put_behind
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split <;> exact T.ok trivial
  intro o1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split
    · refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
      intro owner _ _
      exact T.ok trivial
    · exact T.ok trivial
  rintro ⟨o2, owner⟩ - -
  simp only [uncurry_any]
  eng
  exact ⟨_, rfl⟩

/-! ## Stop -/

theorem stops_full (self : core.engine.Engine) :
    T False (core.engine.focus.Engine.stops self)
      (fun r => ∀ k : Std.Usize, core.engine.focus.Engine.is_stop self k = ok true → k ∈ r.val) := by
  unfold core.engine.focus.Engine.stops core.engine.focus.Engine.stops_loop
  have hn := vec_len_le self.view.fields
  refine T.loop (fun x => self.view.fields.val.length - x.2.val)
    (fun x => x.1.val.length ≤ x.2.val ∧ ∀ k : Std.Usize, k.val < x.2.val →
        core.engine.focus.Engine.is_stop self k = ok true → k ∈ x.1.val) _ (by simp) ?_
  rintro ⟨out, i⟩ ⟨h1, h2⟩
  dsimp only at h1 h2 ⊢
  unfold core.engine.focus.Engine.stops_loop.body
  dsimp only
  split
  · rename_i hi
    have hi' := lt_vec hi
    refine T.bind (core.engine.focus.Engine.is_stop.sp self i) ?_
    intro b hb hb'
    refine T.bind (Q := fun o => o.val.length ≤ i.val + 1 ∧ ∀ k : Std.Usize, k.val < i.val + 1 →
        core.engine.focus.Engine.is_stop self k = ok true → k ∈ o.val) ?_ ?_
    · split
      · refine T.mono (push_room out i (by omega)) ?_
        intro w _ hw
        rw [hw]
        refine ⟨by simp; omega, ?_⟩
        intro k hk hs
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with h | h
        · exact List.mem_append_left _ (h2 k h hs)
        · have : k = i := UScalar.eq_of_val_eq h
          subst this; simp
      · rename_i ht
        refine T.ok ⟨by omega, ?_⟩
        intro k hk hs
        rcases Nat.lt_succ_iff_lt_or_eq.1 hk with h | h
        · exact h2 k h hs
        · have : k = i := UScalar.eq_of_val_eq h
          subst this; rw [hb] at hs; simp only [Result.ok.injEq] at hs; exact absurd hs ht
    intro o _ ⟨h3, h4⟩
    have hx := next_place hi' hn
    sq_simp
    refine T.ok ⟨⟨by dsimp only; omega, fun k hk => h4 k (by dsimp only at hk; omega)⟩, ?_⟩
    dsimp only; omega
  · rename_i hi
    refine T.ok ?_
    intro k hs
    have hl := (core.engine.focus.Engine.is_stop.sp self k).get hs rfl
    refine h2 k ?_ hs
    have : ¬ i.val < self.view.fields.val.length := by
      intro h; apply hi; simp [UScalar.lt_equiv]; exact h
    omega

/-- The place `t` steps from `b` on a ring of `n`. -/
def ringTo (b n t : Nat) (fwd : Bool) : Nat :=
  if fwd then (if b + t < n then b + t else b + t - n) else (if t ≤ b then b - t else b + n - t)
/-- Where the walk around the ring begins. -/
def ringFrom (o : Option Std.Usize) (n : Nat) (fwd : Bool) : Nat :=
  match o with | some i => i.val | none => if fwd then n - 1 else 0

theorem around_first (o : Option Std.Usize) (n : Std.Usize) (fwd : Bool) (hn : 0 < n.val) (ho : ∀ i, o = some i → i.val < n.val) :
    T False (core.plain.around o n fwd) (fun r => r.val = ringTo (ringFrom o n.val fwd) n.val 1 fwd) := by
  have h1 : (core.num.Usize.saturating_sub n 1#usize).val = n.val - 1 := by
    have := usat_sub_val n 1#usize; simpa [core.num.Usize.saturating_sub] using this
  have hz : (0#usize).val = 0 := by simp
  have hm : n.val ≤ Usize.max := by scalar_tac
  have fin : ∀ (a : Std.Usize) (b : Nat), a.val = (if fwd then (if b + 1 < n.val then b + 1 else b + 1 - n.val) else (if 1 ≤ b then b - 1 else b + n.val - 1)) → a.val = ringTo b n.val 1 fwd := fun _ _ h => h
  unfold core.plain.around
  sq_simp
  split
  · split
    · rename_i h5
      refine T.ok (fin _ _ ?_)
      subst h5
      show _ = if True then (if n.val - 1 + 1 < n.val then n.val - 1 + 1 else n.val - 1 + 1 - n.val) else (if 1 ≤ n.val - 1 then n.val - 1 - 1 else n.val - 1 + n.val - 1)
      rw [if_pos trivial, hz]; split <;> omega
    · rename_i h5
      refine T.ok (fin _ _ ?_)
      have h5 : fwd = false := by simpa using h5
      subst h5
      rw [h1]
      show _ = 0 + n.val - 1
      omega
  · rename_i i
    have hi := ho i rfl
    have h2 := usize_add_one i
    have h3 : (core.num.Usize.saturating_sub i 1#usize).val = i.val - 1 := by
      have := usat_sub_val i 1#usize; simpa [core.num.Usize.saturating_sub] using this
    split
    · rename_i h5
      subst h5
      split
      · rename_i h6
        refine T.ok (fin _ _ ?_)
        have : n.val - 1 ≤ i.val := by rw [← h1]; simpa [UScalar.le_equiv] using h6
        show _ = if True then (if i.val + 1 < n.val then i.val + 1 else i.val + 1 - n.val) else (if 1 ≤ i.val then i.val - 1 else i.val + n.val - 1)
        rw [if_pos trivial, hz]; split <;> omega
      · rename_i h6
        refine T.ok (fin _ _ ?_)
        have : ¬ n.val - 1 ≤ i.val := by rw [← h1]; simpa [UScalar.le_equiv] using h6
        show _ = if True then (if i.val + 1 < n.val then i.val + 1 else i.val + 1 - n.val) else (if 1 ≤ i.val then i.val - 1 else i.val + n.val - 1)
        rw [if_pos trivial, h2]; split <;> omega
    · rename_i h5
      have h5 : fwd = false := by simpa using h5
      subst h5
      split
      · rename_i h6
        refine T.ok (fin _ _ ?_)
        show _ = if False then (if i.val + 1 < n.val then i.val + 1 else i.val + 1 - n.val) else (if 1 ≤ i.val then i.val - 1 else i.val + n.val - 1)
        rw [if_neg not_false, h1]; split <;> omega
      · rename_i h6
        refine T.ok (fin _ _ ?_)
        have h7 : i.val ≠ 0 := by simpa using h6
        show _ = if False then (if i.val + 1 < n.val then i.val + 1 else i.val + 1 - n.val) else (if 1 ≤ i.val then i.val - 1 else i.val + n.val - 1)
        rw [if_neg not_false, h3]; split <;> omega

theorem saving_is (self : core.engine.Engine) (place : Std.Usize) :
    T False (core.engine.focus.Engine.is_saving self place)
      (fun r => ∀ f, self.view.fields.val[place.val]? = some f → r = f.saving) := by
  unfold core.engine.focus.Engine.is_saving
  sq_simp
  split
  · refine T.ok ?_
    intro f hf; simp_all
  · refine T.ok ?_
    intro f hf; simp_all

theorem ring_step {b n t : Nat} {fwd : Bool} (hb : b < n) (ht : t < n) :
    ringTo (ringTo b n t fwd) n 1 fwd = ringTo b n (t + 1) fwd := by
  unfold ringTo; cases fwd <;> simp only [if_true, if_false, Bool.false_eq_true] <;> split_ifs <;> omega
theorem ring_in {b n t : Nat} {fwd : Bool} (hb : b < n) (ht : t ≤ n) : ringTo b n t fwd < n := by
  unfold ringTo; split_ifs <;> omega
theorem ring_all {b n j : Nat} {fwd : Bool} (hb : b < n) (hj : j < n) : ∃ t, 1 ≤ t ∧ t ≤ n ∧ ringTo b n t fwd = j := by
  unfold ringTo
  cases fwd <;> simp only [if_true, if_false, Bool.false_eq_true]
  · by_cases h : j < b
    · exact ⟨b - j, by omega, by omega, by split_ifs <;> omega⟩
    · exact ⟨b + n - j, by omega, by omega, by split_ifs <;> omega⟩
  · by_cases h : b < j
    · exact ⟨j - b, by omega, by omega, by split_ifs <;> omega⟩
    · exact ⟨j + n - b, by omega, by omega, by split_ifs <;> omega⟩

/-- Where Tab leads. -/
theorem core.engine.focus.Engine.step.sp (self : core.engine.Engine) (fwd : Bool) :
    T False (core.engine.focus.Engine.step self fwd) (fun r =>
      (∀ k, r = some k → core.engine.focus.Engine.is_stop self k = ok true ∧ k.val < self.view.fields.val.length ∧
        ((∀ f, self.view.fields.val[k.val]? = some f → f.saving = false) ∨ self.field = some k)) ∧
      (r = none → ∀ k f, core.engine.focus.Engine.is_stop self k = ok true → self.view.fields.val[k.val]? = some f → f.saving = true)) := by
  unfold core.engine.focus.Engine.step core.engine.focus.Engine.step_loop
  refine T.bind (Q := fun r => (∀ k ∈ r.val, k.val < self.view.fields.val.length ∧
        core.engine.focus.Engine.is_stop self k = ok true) ∧ ∀ k : Std.Usize, core.engine.focus.Engine.is_stop self k = ok true → k ∈ r.val) ?_ ?_
  · refine T.mono (core.engine.focus.Engine.stops.sp self) ?_
    intro r hr h
    exact ⟨h, (stops_full self).get hr⟩
  rintro L - ⟨hL, hF⟩
  refine T.bind (Q := fun p => p.1 = self.field ∧ ∀ i, p.2 = some i → i.val < L.val.length) ?_ ?_
  · split
    · rename_i h; exact T.ok ⟨h.symm, by simp⟩
    · refine T.bind (T.of (core.plain.place_in.sp _ _)) ?_
      intro o _ ho
      exact T.ok ⟨rfl, fun i hi => lt_got (l := L.val) (by simpa using ho i hi)⟩
  rintro ⟨o, nw⟩ - ⟨h1, h2⟩
  dsimp only at h1 h2
  subst h1
  simp only [uncurry_any]
  have hl := vec_len_le L
  generalize hb : ringFrom nw L.val.length fwd = b
  have hb' : 0 < L.val.length → b < L.val.length := by
    intro h
    rw [← hb]; unfold ringFrom
    split
    · exact h2 _ rfl
    · split <;> omega
  refine T.loop (fun x => L.val.length - x.2.val) (fun x =>
      ((x.1 = nw ∧ x.2.val = 0) ∨ (∃ i, x.1 = some i ∧ i.val = ringTo b L.val.length x.2.val fwd)) ∧
      ∀ t, 1 ≤ t → t ≤ x.2.val → ∀ (k : Std.Usize) f, L.val[ringTo b L.val.length t fwd]? = some k → self.view.fields.val[k.val]? = some f → f.saving = true)
      _ ⟨Or.inl ⟨rfl, rfl⟩, by intro t h1 h2; simp at h2; omega⟩ ?_
  rintro ⟨x, i⟩ ⟨h3, h4⟩
  dsimp only at h3 h4 ⊢
  unfold core.engine.focus.Engine.step_loop.body
  sq_simp
  split
  swap
  · rename_i hi
    have hi' : ¬ i.val < L.val.length := by intro h; apply hi; simp [UScalar.lt_equiv]; exact h
    refine T.ok ⟨by simp, ?_⟩
    intro _ k f hk hf
    obtain ⟨j, hj⟩ := List.getElem?_of_mem (hF k hk)
    have hj' := lt_got hj
    obtain ⟨t, t1, t2, t3⟩ := ring_all (fwd := fwd) (hb' (by omega)) hj'
    exact h4 t t1 (by omega) k f (by rw [t3]; exact hj) hf
  rename_i hi
  have hi' : i.val < L.val.length := by simpa [UScalar.lt_equiv] using hi
  have hp : 0 < L.val.length := by omega
  replace hb' := hb' hp
  refine T.bind (Q := fun r => r.val = ringTo b L.val.length (i.val + 1) fwd) ?_ ?_
  · refine T.mono (around_first x L.len fwd (by simpa using hp) ?_) ?_
    · intro j hj
      rcases h3 with ⟨h3, -⟩ | ⟨j', h3, h5⟩
      · subst h3; simpa using h2 j hj
      · rw [h3] at hj; cases hj
        simpa [h5] using ring_in (fwd := fwd) hb' (by omega)
    · intro r _ hr
      simp only [alloc.vec.Vec.len_val] at hr
      rw [hr]
      rcases h3 with ⟨h3, h5⟩ | ⟨j', h3, h5⟩
      · subst h3; rw [hb, h5]
      · subst h3
        simp only [ringFrom, h5]
        exact ring_step hb' hi'
  intro nx _ hx
  have hn := next_place hi' hl
  try sq_simp
  have hin := ring_in (b := b) (t := i.val + 1) (fwd := fwd) hb' (by omega)
  have more : (∀ (k : Std.Usize) f, L.val[nx.val]? = some k → self.view.fields.val[k.val]? = some f → f.saving = true) →
      ∀ t, 1 ≤ t → t ≤ i.val + 1 → ∀ (k : Std.Usize) f, L.val[ringTo b L.val.length t fwd]? = some k → self.view.fields.val[k.val]? = some f → f.saving = true := by
    intro h t t1 t2
    by_cases ht : t ≤ i.val
    · exact h4 t t1 ht
    · have : t = i.val + 1 := by omega
      subst this; rw [← hx]; exact h
  split
  · rename_i hg
    have : L.val.length ≤ nx.val := by simpa using hg
    omega
  rename_i k hk
  have hks := hL k (List.mem_of_getElem? hk)
  refine T.bind (T.of (saving_is self k)) ?_
  intro s1 _ hs
  split
  · rename_i hs1
    refine T.bind (T.of (core.plain.is.sp _ _ _ _ (by eqs))) ?_
    intro b3 _ h3
    split
    · rename_i h5
      refine T.ok ⟨?_, fun h => (by rw [hk] at h; cases h)⟩
      intro j hj; rw [hk] at hj; cases hj
      exact ⟨hks.2, hks.1, Or.inr (h3.1 h5)⟩
    · refine T.ok ⟨⟨Or.inr ⟨nx, rfl, by rw [hx, hn]⟩, ?_⟩, by dsimp only; omega⟩
      dsimp only
      rw [hn]
      refine more ?_
      intro k' f hk' hf
      rw [hk] at hk'; cases hk'
      rw [← hs f hf]; exact hs1
  · rename_i hs1
    refine T.ok ⟨?_, fun h => (by rw [hk] at h; cases h)⟩
    intro j hj; rw [hk] at hj; cases hj
    refine ⟨hks.2, hks.1, Or.inl ?_⟩
    intro f hf; rw [← hs f hf]; simpa using hs1

/-! ## Eng13b -/

/-- Nothing but the fields and what was told changes; the marker stays. -/
def Stays (q : Prop) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit
theorem Stays.refl {q : Prop} {self : core.engine.Engine} (h : Inv q self) : Stays q self self :=
  ⟨h, CalmOf.refl _ _ _ _ _, rfl, rfl, rfl⟩
theorem Stays.goes {q : Prop} {self r : core.engine.Engine} (h : Stays q self r) (ht : Tidy self) : Goes q (some 0) (May NoCommand NoSave) self r :=
  ⟨h.1, Or.inl h.2.1, by obtain ⟨-, -, h1, h2, h3⟩ := h; intro hn; rw [h1] at hn; rw [h2, h3]; exact ht hn⟩
theorem Stays.fields {q : Prop} {self : core.engine.Engine} (h : Inv q self) {F : alloc.vec.Vec core.field.Field}
    (hF : EachR KeepsField self.view.fields.val F.val) : Stays q self { self with view := { self.view with fields := F } } :=
  ⟨h.fields hF, by calm, rfl, rfl, rfl⟩
theorem Stays.told {q : Prop} {self : core.engine.Engine} (h : Inv q self) {F : alloc.vec.Vec core.field.Field} {O : alloc.vec.Vec core.input.Effect} {i v}
    (hF : EachR KeepsField self.view.fields.val F.val) (hO : O.val = self.out.val ++ [.Changed i v]) :
    Stays q self { self with view := { self.view with fields := F }, out := O } :=
  ⟨h.fields hF, by calm, rfl, rfl, rfl⟩
theorem set_got_field {C : alloc.vec.Vec core.field.Field} {i : Std.Usize} :
    EachR KeepsField C.val (alloc.vec.Vec.mk (C.slice.set_opt i C.val[i.val]?)).val := by
  cases h : C.val[i.val]? with
  | none => rw [slice_set_none]; exact EachR.refl KeepsField.refl _
  | some c => exact set_keeps KeepsField.refl h (KeepsField.refl _)

theorem core.engine.edit.Engine.next_field.sp (q : Prop) (self : core.engine.Engine) (fr : Std.Usize) (n : Std.U32) (f : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.next_field self fr n f) (Goes q (some 0) (May NoCommand NoSave) self) := by
  unfold core.engine.edit.Engine.next_field
  have k0 : Goes q (some 0) (May NoCommand NoSave) self self := ⟨h, Or.inl (CalmOf.refl _ _ _ _ _), ht⟩
  have k1 : ∀ p, T True (do let (_, self1) ← core.engine.edit.Engine.enter self p; ok self1) (Goes q (some 0) (May NoCommand NoSave) self) := by
    intro p
    refine T.bind (enter_goes q self p h ht) ?_
    rintro ⟨_, r⟩ - ⟨h1, h2, h3⟩
    exact T.ok ⟨h1, Or.inl h2, h3⟩
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  split
  · exact T.ok k0
  dsimp only
  split
  · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.step.sp _ _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  split
  · exact k1 _
  split
  · exact k1 _
  · exact T.ok k0

theorem core.engine.edit.Engine.edit_key.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (k : core.field.FieldKey) (sh : Bool) (h : Inv q self) :
    T True (core.engine.edit.Engine.edit_key self place k sh) (fun r => Stays q self r.2) := by
  unfold core.engine.edit.Engine.edit_key
  sq_simp
  split
  · refine T.ok ?_
    simpa using Stays.refl h
  rename_i f hf
  refine T.bind (T.of (core.field.Control.key.sp _ _ _ _)) ?_
  rintro ⟨took, c, fresh⟩ - hc
  dsimp only at hc
  have kf : ∀ m, KeepsField f { f with control := c, mixed := m, fresh := fresh } := fun m => ⟨rfl, rfl, rfl, rfl, rfl, hc, id⟩
  simp only [uncurry_any]
  split
  · refine T.bind (T.of (core.field.Control.value.sp _)) ?_
    intro v _ _
    refine T.bind (push_sp _ _) ?_
    intro O _ hO
    exact T.ok (Stays.told h (set_keeps KeepsField.refl hf (kf _)) hO)
  · exact T.ok (Stays.fields h (set_keeps KeepsField.refl hf (kf _)))
  · exact T.ok (Stays.fields h (set_keeps KeepsField.refl hf (kf _)))

theorem core.engine.edit.Engine.typed.sp (q : Prop) (self : core.engine.Engine) (new : alloc.vec.Vec Std.U32) (p : core.text.Selection) (h : Inv q self) :
    T True (core.engine.edit.Engine.typed self new p) (Stays q self) := by
  unfold core.engine.edit.Engine.typed
  dsimp only
  split
  · exact T.ok (Stays.refl h)
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b1 _ _
  split
  · exact T.ok (Stays.refl h)
  split
  · exact T.ok (Stays.refl h)
  sq_simp
  split
  · refine T.ok ?_
    simpa using Stays.refl h
  rename_i f hf
  split
  all_goals (try exact T.ok (Stays.fields h set_got_field))
  all_goals (try (rw [← hf]; exact T.ok (Stays.fields h set_got_field)))
  rename_i hc
  refine T.bind (T.of (core.text.Selection.within.sp _ _)) ?_
  intro ch _ _
  refine T.bind (T.of (core.field.Control.value.sp _)) ?_
  intro v _ _
  refine T.bind (push_sp _ _) ?_
  intro O _ hO
  refine T.ok (Stays.told h (set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, ?_, id⟩) hO)
  dsimp only; rw [hc]; simp [KeepsControl]

theorem core.engine.edit.Engine.caret_moved.sp (q : Prop) (self : core.engine.Engine) (p : core.text.Selection) (h : Inv q self) :
    T True (core.engine.edit.Engine.caret_moved self p) (Stays q self) := by
  unfold core.engine.edit.Engine.caret_moved
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b1 _ _
  split
  · refine T.bind (T.of (core.text.Selection.within.sp _ _)) ?_
    intro ch _ _
    exact T.ok ⟨by inv, by calm, rfl, rfl, rfl⟩
  dsimp only
  split
  · exact T.ok (Stays.refl h)
  split
  · exact T.ok (Stays.refl h)
  sq_simp
  split
  · refine T.ok ?_
    simpa using Stays.refl h
  rename_i f hf
  split
  all_goals (try exact T.ok (Stays.fields h set_got_field))
  all_goals (try (rw [← hf]; exact T.ok (Stays.fields h set_got_field)))
  rename_i hc
  refine T.bind (T.of (core.text.Selection.within.sp _ _)) ?_
  intro ch _ _
  refine T.ok (Stays.fields h (set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, ?_, id⟩))
  dsimp only; rw [hc]; simp [KeepsControl]

theorem core.engine.edit.Engine.choose_all.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.edit.Engine.choose_all self) (fun r => Stays q self r ∧ (self.edit = none → r = self)) := by
  unfold core.engine.edit.Engine.choose_all
  dsimp only
  split
  · exact T.ok ⟨Stays.refl h, fun _ => rfl⟩
  rename_i he
  have hn : self.edit ≠ none := by intro h; apply he; rw [h]; rfl
  refine T.mono (Q := Stays q self) ?_ (fun _ _ h => ⟨h, fun h => absurd h hn⟩)
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b1 _ _
  split
  · exact T.ok (Stays.refl h)
  split
  · exact T.ok (Stays.refl h)
  sq_simp
  split
  · refine T.ok ?_
    simpa using Stays.refl h
  rename_i f hf
  split
  swap
  · first | exact T.ok (Stays.fields h set_got_field) | (rw [← hf]; exact T.ok (Stays.fields h set_got_field))
  split
  all_goals (try exact T.ok (Stays.fields h set_got_field))
  all_goals (try (rw [← hf]; exact T.ok (Stays.fields h set_got_field)))
  rename_i hc
  split
  · first | exact T.ok (Stays.fields h set_got_field) | (rw [← hf]; exact T.ok (Stays.fields h set_got_field))
  refine T.bind (T.of (core.text.Selection.all.sp _)) ?_
  intro ch _ _
  refine T.ok (Stays.fields h (set_keeps KeepsField.refl hf ⟨rfl, rfl, rfl, rfl, rfl, ?_, id⟩))
  dsimp only; rw [hc]; simp [KeepsControl]

/-! ## Eng13c -/

/-- The same question, and a search box in both or in neither. -/
def Looks (v w : core.view.View) : Prop := w.search.isSome = v.search.isSome ∧ w.question = v.question
theorem Looks.refl (v : core.view.View) : Looks v v := ⟨rfl, rfl⟩
theorem Looks.trans {u v w : core.view.View} (h1 : Looks u v) (h2 : Looks v w) : Looks u w := ⟨h2.1.trans h1.1, h2.2.trans h1.2⟩
theorem Looks.frame {k t : Prop} {a b : core.engine.Engine} (h : Frame k t a b) (hk : k) : Looks a.view b.view :=
  ⟨(h.view hk).2.2.1, (h.view hk).2.2.2.1⟩
theorem Looks.did {t n C} {a b : core.engine.Engine} (h : Did True t n C a b) : Looks a.view b.view := by
  rcases h with h | h
  · exact Looks.frame h.frame trivial
  · exact Looks.frame h.frame trivial
/-- What drawing brings about: a new view, the marker in one place, nothing asked. -/
def Drew (q : Prop) (v : core.view.View) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Calm False True none (May NoCommand NoSave) self r ∧ Tidy r ∧ Looks v r.view
theorem Drew.step {q : Prop} {v} {a b c : core.engine.Engine} {n} (h1 : Drew q v a b) (h : Inv q c)
    (h2 : Calm True True n (May NoCommand NoSave) b c) (ht : Tidy c) : Drew q v a c :=
  ⟨h, h1.2.1.trans_any (h2.mono (fun h => h.elim) id (fun _ h => h) (fun _ h => h)), ht, h1.2.2.2.trans (Looks.frame h2.frame trivial)⟩
theorem Drew.same {q : Prop} {v} {a b c : core.engine.Engine} (h1 : Drew q v a b) (h : Inv q c) (h2 : seen c = seen b) (ht : Tidy c) : Drew q v a c :=
  ⟨h, by have := h1.2.1; unfold Calm at *; rw [h2]; exact this, ht,
    h1.2.2.2.trans ⟨congrArg (fun s => s.still.search) h2, congrArg (fun s => s.still.question) h2⟩⟩

def behindRest (self : core.engine.Engine) (o : Option core.memory.Carried) (wa : core.memory.WasAt) (same shut : Bool) :
    Result (core.engine.Engine × Option core.memory.Carried) := do
  let self11 ←
    match o with
    | none => ok self
    | some c =>
      do
      let b6 ←
        core.cmp.PartialEq.ne.trait_default
          core.field.Value.Insts.CoreCmpPartialEqValue
          c.draft c.before
      if b6
      then
        core.engine.Engine.tell
          self
          (core.input.Effect.DraftLost c.field)
      else ok self
  let e1 ←
    match wa with
    | core.memory.WasAt.Search => ok self11
    | core.memory.WasAt.List => ok self11
    | core.memory.WasAt.Field o8 =>
      match o8 with
      | none => ok self11
      | some id =>
        if same
        then
          if shut
          then ok self11
          else
            do
            let o9 ←
              core.view.View.any_field self11.view id
            match o9 with
            | none => ok self11
            | some _ =>
              core.engine.focus.Engine.focus_field self11
                o9
        else ok self11
  ok (e1, none)
theorem behindRest.sp (q : Prop) {v0} (a self : core.engine.Engine) (o : Option core.memory.Carried) (wa : core.memory.WasAt) (same shut : Bool)
    (h : Drew q v0 a self) : T True (behindRest self o wa same shut) (fun r => Drew q v0 a r.1) := by
  unfold behindRest
  refine T.bind (Q := Drew q v0 a) ?_ ?_
  · split
    · exact T.ok h
    · refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro b6 _ _
      split
      · refine T.mono (core.engine.Engine.tell.sp _ _) ?_
        rintro _ - ⟨v, rfl, h3⟩
        obtain ⟨h1, h2, h4, h5⟩ := h
        exact Drew.step (n := some 0) ⟨h1, h2, h4, h5⟩ (by inv) (by clear h2; calm) h4
      · exact T.ok h
  clear h
  rintro s1 - h
  refine T.bind (Q := Drew q v0 a) ?_ ?_
  · split
    · exact T.ok h
    · exact T.ok h
    · split
      · exact T.ok h
      split
      · split
        · exact T.ok h
        · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
          intro o9 _ h9
          split
          · exact T.ok h
          · rename_i k _
            obtain ⟨x, h5, -⟩ := h9 k rfl
            refine T.ok (h.same ?_ rfl (fun hn => absurd rfl hn))
            obtain ⟨h1, -, -⟩ := h
            exact { h1 with fieldIn := by intro j hj; cases hj; exact lt_got h5, editOk := fun h => absurd rfl h, searchOk := by intro h; cases h }
      · exact T.ok h
  rintro s2 - h2
  exact T.ok h2

theorem core.engine.draw.Engine.drawn.sp (q : Prop) (self : core.engine.Engine) (state : core.ids.StateId) (view : core.view.View)
    (h : Inv q self) (hq : q → ∀ f ∈ view.fields.val, f.waits = true → f.saving = true) :
    T True (core.engine.draw.Engine.drawn self state view) (fun r => Inv q r ∧ Did False True none (May NoCommand NoSave) self r ∧ Tidy r ∧ Looks view r.view) := by
  unfold core.engine.draw.Engine.drawn
  simp only [uncurry_any]
  refine T.bind (T.of (core.engine.edit.Engine.grab.sp _)) ?_
  intro «open» _ _
  refine T.bind (core.engine.draw.Engine.refused_values.sp _) ?_
  intro refused _ _
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro o1 _ _
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro asked _ _
  try dsimp only
  generalize ha : core.option.Option.is_some view.question = asks
  generalize (core.option.Option.take self.in_hand).2 = ih
  refine T.bind (Q := fun p => ∃ bh, p.1 = { self with search_before := o1, in_hand := ih, behind := bh }) ?_ ?_
  · split
    · split
      · exact T.ok ⟨_, rfl⟩
      · split
        · refine T.bind (T.of (core.engine.draw.Engine.put_behind.sp _ _ _)) ?_
          rintro _ - ⟨x, rfl⟩
          exact T.ok ⟨_, rfl⟩
        · exact T.ok ⟨_, rfl⟩
    · exact T.ok ⟨_, rfl⟩
  rintro ⟨s1, open1⟩ - ⟨bh, h1⟩
  dsimp only at h1
  subst h1
  try sq_simp
  try dsimp only
  generalize core.num.U32.wrapping_add self.drawing 1#u32 = i
  refine T.bind (T.of (core.engine.draw.Engine.drawn_text.sp _)) ?_
  intro v _ _
  refine T.bind (T.of (core.text.Selection.at.sp _)) ?_
  intro s _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  rintro ⟨o2, o3⟩ - -
  try dsimp only
  refine T.bind (T.of (core.engine.draw.Engine.draw_shape.sp _ _)) ?_
  rintro _ - ⟨sh, ms, rfl, hsh⟩
  dsimp only at hsh
  refine T.bind (T.of (core.engine.draw.Engine.draw_rows.sp _)) ?_
  rintro _ - ⟨R, s4, sl, rfl, hR, hsl⟩
  dsimp only at hR
  refine T.bind (T.of (core.engine.draw.Engine.draw_service.sp _)) ?_
  rintro _ - ⟨br, sv, ln, ld, rfl⟩
  refine T.bind (T.of (core.engine.draw.Engine.fill_fields.sp _)) ?_
  rintro _ - ⟨F, rfl, hF⟩
  dsimp only at hF
  refine T.bind (T.of (core.engine.draw.Engine.fill_commands.sp _)) ?_
  rintro _ - ⟨C, rfl, hC⟩
  try dsimp only
  clear hC
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro owner _ _
  refine T.bind (T.of (core.memory.Memory.tab.sp _ _)) ?_
  intro o4 _ _
  -- What holds as soon as the marker is put somewhere.
  have hA : ∀ (e : core.engine.Engine), e.panel = self.panel → e.now = self.now → e.memory.busy = self.memory.busy →
      e.memory.free_at = self.memory.free_at → e.todo = self.todo → e.after = self.after → e.out = self.out →
      e.view.shape = view.shape → e.view.rows = R → e.view.fields = F → e.view.question = view.question → e.view.search = view.search → e.shut = sh → e.selected = sl →
      (e.focus = .Search → view.question = none) → (∀ k, e.field = some k → k.val < F.val.length) → e.edit = none →
      TidyOf e.focus e.field e.edit → Drew q view self e := by
    intro e h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 h11 hsr h12 h13 h14 h15 h16 h17
    refine ⟨?_, ⟨⟨h1, fun _ => h2, fun _ x hx => Or.inl (by simpa [h3] using hx), fun h => h.elim, fun h => h.elim, fun h => h.elim⟩,
      ⟨[], by simp [h7], by simp⟩, ⟨[], [], by simp [h5], by simp [h6], trivial, nu_nil, nu_nil⟩⟩, h17, by rw [hsr], h11⟩
    constructor
    · rw [h5]; exact h.todoOk
    · rw [h6]; exact h.afterOk
    · rw [h10]; exact h15
    · intro h; exact absurd h16 h
    · rw [h9, h13]; exact hsl
    · rw [h11]; exact h14
    · rw [h12, h8]; exact hsh
    · rw [h10]
      intro hq' g hg hw
      obtain ⟨k, hk1⟩ := List.getElem?_of_mem hg
      obtain ⟨f, hf1, hf2⟩ := hF.back hk1
      exact hf2.2.2.2.2.2.2 (hq hq' f (List.mem_of_getElem? hf1)) hw
    · rw [h1, h3]; exact h.apartOk
    · rw [h1, h3, h4]; exact h.freeOk
  refine T.bind (Q := fun v1 : core.view.View => v1.shape = view.shape ∧ v1.rows = R ∧ v1.fields = F ∧ v1.question = view.question ∧ v1.search = view.search) ?_ ?_
  · split
    · exact T.ok ⟨rfl, rfl, rfl, rfl, rfl⟩
    · refine T.bind (T.of (core.engine.draw.Engine.is_awake_tab.sp _ _)) ?_
      intro b1 _ _
      split
      · exact T.ok ⟨rfl, rfl, rfl, rfl, rfl⟩
      · exact T.ok ⟨rfl, rfl, rfl, rfl, rfl⟩
  rintro v1 - ⟨v2, v3, v4, v5, v6⟩
  refine T.bind (Q := Drew q view self) ?_ ?_
  · split
    · refine T.bind (T.of (core.engine.focus.Engine.focus_field.sp _ _)) ?_
      rintro x - hx
      have k1 : Drew q view self x := by
        rw [hx]
        exact hA _ rfl rfl rfl rfl rfl rfl rfl v2 v3 v4 v5 v6 rfl rfl (by intro h; cases h) (by simp) rfl (fun h => absurd rfl h)
      clear hx
      refine T.bind (T.of (core.engine.draw.Engine.first_of_question.sp _)) ?_
      intro o5 _ _
      split
      · exact T.ok k1
      · refine T.bind (enter_goes q _ _ k1.1 k1.2.2.1) ?_
        rintro ⟨_, r⟩ - ⟨h1, h2, h3⟩
        exact T.ok (k1.step h1 h2 h3)
    · refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
      intro b1 _ _
      have k1 : ∀ e, T True (core.engine.settings.Engine.focus_first_stop e) (fun r => ∃ p, r = { e with focus := .Field, field := p, edit := none } ∧
        ∀ k, p = some k → k.val < e.view.fields.val.length) := fun e => T.of (core.engine.settings.Engine.focus_first_stop.sp _)
      have k2 : ∀ (e : core.engine.Engine), e.focus = .Search ∨ e.focus ≠ .Search := fun e => em _
      have fin : ∀ p : Option Std.Usize, (∀ k, p = some k → k.val < v1.fields.val.length) → ∀ k, p = some k → k.val < F.val.length := by
        intro p hp k hk; rw [← v4]; exact hp k hk
      split
      · refine T.mono (k1 _) ?_
        rintro _ - ⟨p, rfl, hp⟩
        exact hA _ rfl rfl rfl rfl rfl rfl rfl v2 v3 v4 v5 v6 rfl rfl (by intro h; cases h) (fin p hp) rfl (fun h => absurd rfl h)
      · refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
        intro o5 _ _
        try dsimp only
        split
        · refine T.mono (T.of (core.engine.focus.Engine.focus_list.sp _)) ?_
          rintro _ - rfl
          exact hA _ rfl rfl rfl rfl rfl rfl rfl v2 v3 v4 v5 v6 rfl rfl (by intro h; cases h) (by simp) rfl (fun _ => ⟨rfl, rfl⟩)
        · refine T.mono (k1 _) ?_
          rintro _ - ⟨p, rfl, hp⟩
          exact hA _ rfl rfl rfl rfl rfl rfl rfl v2 v3 v4 v5 v6 rfl rfl (by intro h; cases h) (fin p hp) rfl (fun h => absurd rfl h)
  clear hA hsl hR hF hsh v2 v3 v4 v5 v6 ha
  rintro s7 - k7
  refine T.bind (T.of (core.engine.draw.Engine.begins_in_search.sp _)) ?_
  intro b1 _ _
  refine T.bind (Q := Drew q view self) ?_ ?_
  · split
    · split
      · exact T.ok k7
      · refine T.mono (T.of (core.engine.focus.Engine.focus_search.sp _)) ?_
        rintro r - (⟨-, rfl⟩ | ⟨h1, c, rfl⟩)
        · exact k7
        · have k8 := k7.1
          exact k7.same (by inv) rfl (fun _ => ⟨rfl, rfl⟩)
    · exact T.ok k7
  clear k7
  rintro s8 - k8
  refine T.bind (Q := fun p => Drew q view self p.1) ?_ ?_
  · split
    · exact T.ok k8
    refine T.bind (Q := fun p => Drew q view self p.1) ?_ ?_
    · have k8' : ∀ b, Drew q view self { s8 with behind := b } := fun b => ⟨k8.1, k8.2.1, k8.2.2⟩
      split
      · exact T.ok (k8' _)
      split
      swap
      · exact T.ok (k8' _)
      refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro shut _ _
      refine T.bind (T.of (core.engine.focus.Engine.is_behind_same.sp _ _)) ?_
      intro same _ _
      refine T.bind (Q := fun _ => True) ?_ ?_
      · split <;> exact T.ok trivial
      rintro ⟨wa, b3⟩ - -
      try dsimp only
      try simp only [uncurry_any]
      have k9 : ∀ b o, T True (behindRest { s8 with behind := b } o wa same shut) (fun p => Drew q view self p.1) :=
        fun b o => behindRest.sp q self _ o wa same shut (k8' b)
      have k10 : ∀ b (c : core.memory.Behind), T True (
          let b4 := core.option.Option.is_some c.open
          if b4
          then
            if same
            then
              if shut
              then behindRest { s8 with behind := b } c.open wa same shut
              else ok ({ s8 with behind := b }, c.open)
            else behindRest { s8 with behind := b } c.open wa same shut
          else behindRest { s8 with behind := b } c.open wa same shut) (fun p => Drew q view self p.1) := by
        intro b c
        dsimp only
        split
        · split
          · split
            · exact k9 _ _
            · exact T.ok (k8' _)
          · exact k9 _ _
        · exact k9 _ _
      split
      · refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
        intro b4 _ _
        split
        · try sq_simp
          exact T.ok (k8' _)
        · refine T.bind (Q := fun p : core.engine.Engine × Option core.memory.Carried => Drew q view self p.1) (k10 _ _) ?_
          rintro ⟨e, o7⟩ - h
          exact T.ok h
      · refine T.bind (Q := fun p : core.engine.Engine × Option core.memory.Carried => Drew q view self p.1) (k10 _ _) ?_
        rintro ⟨e, o7⟩ - h
        exact T.ok h
    rintro ⟨s10, res, car⟩ - k10
    dsimp only at k10
    try dsimp only
    have k11 := k10.1
    refine T.bind (Q := fun t => TodoOk t ∧ (todos t = todos s10.after ∨ ∃ a b, todos t = .SayLater a b :: todos s10.after)) ?_ ?_
    · split
      · exact T.ok ⟨k11.afterOk, Or.inl rfl⟩
      · exact T.mono (core.engine.stack.Todo.push.sp _ _ k11.afterOk) (fun t _ h => ⟨h.1, Or.inr ⟨_, _, h.2⟩⟩)
    rintro t - ⟨t1, t2⟩
    refine T.ok ?_
    refine ⟨by inv, ?_, k10.2.2⟩
    obtain ⟨f, o, xs, ys, a1, a2, a3, a4, a5⟩ := k10.2.1
    rcases t2 with t2 | ⟨a, b, t2⟩
    · exact ⟨f, o, xs, ys, a1, t2.trans a2, trivial, a4, a5⟩
    · exact ⟨f, o, xs, .SayLater a b :: ys, a1, t2.trans (congrArg _ a2), trivial, a4, nu_cons rfl a5⟩
  clear k8
  rintro ⟨s9, res, car⟩ - k9
  dsimp only at k9
  try dsimp only
  refine T.bind (core.engine.search.Engine.sift.sp q s9 true k9.1) ?_
  rintro ⟨m, s10⟩ - ⟨m', st, sc, R', af, O, h1, h2, h3, -⟩
  have h1 := congrArg Prod.snd h1
  dsimp only at h1 h2 h3
  have k10 : Drew q view self s10 := k9.step h2 h3 (by have := k9.2.2.1; rw [h1]; exact this)
  clear h1 h2 h3 k9
  try simp only [uncurry_any]
  refine T.bind (Q := Drew q view self) ?_ ?_
  · split
    · exact T.ok k10
    · refine T.mono (T.of (core.engine.focus.Engine.focus_search_at.sp _ _)) ?_
      have k11 := k10.1
      rintro r - (⟨-, c, rfl⟩ | ⟨h1, c, rfl⟩)
      · exact k10.same (by inv) rfl k10.2.2.1
      · exact k10.same (by inv) rfl (fun _ => ⟨rfl, rfl⟩)
  clear k10
  rintro s11 - k11
  refine T.bind (Q := Drew q view self) ?_ ?_
  · split
    · exact T.ok k11
    · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
      intro o5 _ _
      split
      · exact T.ok k11
      · refine T.bind (enter_goes q _ _ k11.1 k11.2.2.1) ?_
        rintro ⟨_, r⟩ - ⟨h1, h2, h3⟩
        exact T.ok (k11.step h1 h2 h3)
  clear k11
  rintro s12 - k12
  have tell : ∀ e x, Drew q view self e → ¬ Asks x → May NoCommand NoSave x → T True (core.engine.Engine.tell e x) (Drew q view self) := by
    intro e x k hx hm
    refine T.mono (core.engine.Engine.tell.sp _ _) ?_
    rintro _ - ⟨O, rfl, h3⟩
    have := k.1
    refine k.step (n := some 0) (by inv) ?_ k.2.2.1
    exact ⟨FrameOf.refl _ _ _, ⟨[x], h3, by simpa using ⟨hx, hm⟩⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩
  have refu : ∀ e r, Drew q view self e → T True (core.engine.draw.Engine.tell_refused e r) (Drew q view self) := by
    intro e r k
    refine T.mono (core.engine.draw.Engine.tell_refused.sp _ _) ?_
    rintro _ - ⟨O, xs, rfl, h3, h4⟩
    have := k.1
    refine k.step (n := some 0) (by inv) ?_ k.2.2.1
    refine ⟨FrameOf.refl _ _ _, ⟨xs, h3, ?_⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩
    intro x hx; obtain ⟨id, rfl⟩ := h4 x hx; exact ⟨fun h => h, trivial⟩
  refine T.bind (T.of (core.engine.draw.Engine.finds_nothing.sp _)) ?_
  intro o5 _ _
  split
  · refine T.bind (Q := Drew q view self) ?_ ?_
    · split
      · exact T.ok k12
      · have k13 := k12.1
        have k14 : Drew q view self { s12 with edit := none } := k12.same (by inv) rfl (fun hn => ⟨(k12.2.2.1 hn).1, rfl⟩)
        refine T.mono (core.engine.edit.Engine.resume_or_tell.sp q _ _ k14.1 k14.2.2.1) ?_
        rintro r - ⟨h1, h2, h3⟩
        exact k14.step h1 h2 h3
    rintro s13 - k13
    refine T.bind (refu _ _ k13) ?_
    rintro s14 - k14
    refine T.mono (tell _ _ k14 id trivial) ?_
    rintro r - ⟨h1, h2, h3, h4⟩
    exact ⟨h1, Or.inl h2, h3, h4⟩
  · refine T.bind (Q := Drew q view self) ?_ ?_
    · split
      · exact T.ok k12
      · refine T.bind (Q := fun _ => True) ?_ ?_
        · eng
          all_goals trivial
        intro b _ _
        split
        · exact tell _ _ k12 id trivial
        · exact T.ok k12
    rintro s13 - k13
    refine T.bind (refu _ _ k13) ?_
    rintro s14 - ⟨h1, h2, h3, h9⟩
    refine T.bind (core.engine.stack.Todo.push.sp _ _ h1.todoOk) ?_
    rintro t - ⟨h4, h5⟩
    refine T.mono (core.engine.draw.Engine.show.sp q _ _ (by inv)) ?_
    have h6 : Calm False True none (May NoCommand NoSave) self { s14 with todo := t } := by
      obtain ⟨f, o, xs, ys, a1, a2, a3, a4, a5⟩ := h2
      exact ⟨f, o, .IntoSearch :: xs, ys, h5.trans (congrArg _ a1), a2, trivial, nu_cons rfl a4, a5⟩
    rintro r - ⟨h7, h8⟩
    rcases h8 with rfl | ⟨t', O', rfl, -, h8⟩
    · exact ⟨h7, Or.inl h6, h3, h9⟩
    · exact ⟨h7, Or.inr (HaltOf.after h6 (h8.mono (fun h => h.elim) id (fun _ h => h))), h3, h9⟩

/-! ## Eng14a -/

/-- What a call that only edits may do. -/
abbrev Edits (q : Prop) (self r : core.engine.Engine) : Prop := Goes q none (May NoCommand (MaySave self.view.fields.val)) self r
/-- Something that is not done at once. -/
def Quiet (q : Prop) (self r : core.engine.Engine) : Prop := Inv q r ∧ Calm True True (some 0) (May NoCommand NoSave) self r ∧ Tidy r
theorem Quiet.refl {q : Prop} {self : core.engine.Engine} (h : Inv q self) (ht : Tidy self) : Quiet q self self := ⟨h, CalmOf.refl _ _ _ _ _, ht⟩
theorem Quiet.edits {q : Prop} {self r : core.engine.Engine} (h : Quiet q self r) : Edits q self r := ⟨h.1, Or.inl h.2.1.any.wide, h.2.2⟩
theorem Quiet.trans {q : Prop} {a b c : core.engine.Engine} (h1 : Quiet q a b) (h2 : Quiet q b c) : Quiet q a c :=
  ⟨h2.1, h1.2.1.trans h2.2.1 (by simp [Within]), h2.2.2⟩
theorem Quiet.then {q : Prop} {a b c : core.engine.Engine} (h1 : Quiet q a b) (h2 : Edits q b c) : Edits q a c := Goes.afterSave h1.2.1 h2
theorem Stays.quiet {q : Prop} {self r : core.engine.Engine} (h : Stays q self r) (ht : Tidy self) : Quiet q self r :=
  ⟨h.1, h.2.1, (h.goes ht).2.2⟩
theorem enter_quiet (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (do let (_, r) ← core.engine.edit.Engine.enter self place; ok r) (Quiet q self) := by
  refine T.bind (enter_goes q self place h ht) ?_
  rintro ⟨b, r⟩ - h1
  exact T.ok h1
theorem put_quiet (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (v : core.field.Value) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.edit.Engine.put self place v) (Quiet q self) :=
  T.mono (put_weak q self place v h) (fun _ _ h => Stays.quiet h ht)
theorem tell_quiet (q : Prop) (self : core.engine.Engine) (x : core.input.Effect) (h : Inv q self) (ht : Tidy self) (hx : ¬ Asks x) (hm : May NoCommand NoSave x) :
    T True (core.engine.Engine.tell self x) (Quiet q self) := by
  refine T.mono (core.engine.Engine.tell.sp _ _) ?_
  rintro _ - ⟨O, rfl, h3⟩
  exact ⟨by inv, ⟨FrameOf.refl _ _ _, ⟨[x], h3, by simpa using ⟨hx, hm⟩⟩, ⟨[], [], rfl, rfl, by simp [Within, cost], nu_nil, nu_nil⟩⟩, ht⟩
theorem say_quiet (q : Prop) (self : core.engine.Engine) (x : core.say.Say) (t : core.say.Tone) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.draw.Engine.say self x t) (Quiet q self) := by
  refine T.mono (T.of (core.engine.draw.Engine.say.sp _ _ _)) ?_
  rintro _ - ⟨w, n, l, rfl⟩
  exact ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩

theorem core.engine.hand.Engine.save_by_hand.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.save_by_hand self) (Edits q self) := by
  unfold core.engine.hand.Engine.save_by_hand
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  split
  · exact T.ok (Goes.refl h ht)
  · exact save_goes q self h ht

theorem core.engine.hand.Engine.enter_again.sp (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (id : core.ids.FieldId) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.enter_again self p id) (Quiet q self) := by
  unfold core.engine.hand.Engine.enter_again
  have k0 := Quiet.refl h ht
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  refine T.bind (Q := Quiet q self) ?_ ?_
  · split
    · refine T.bind (T.of (core.engine.edit.Engine.is_changed.sp _)) ?_
      intro b1 _ _
      split
      · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
        intro b2 _ _
        split
        · exact T.ok k0
        · exact tell_quiet q self _ h ht (fun h => h) trivial
      · exact T.ok k0
    · exact T.ok k0
  rintro s1 - k1
  exact T.mono (enter_quiet q s1 p k1.1 k1.2.2) (fun _ _ h => k1.trans h)

theorem core.engine.hand.Engine.enter_once.sp (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.enter_once self p) (Quiet q self) := by
  unfold core.engine.hand.Engine.enter_once
  dsimp only
  split
  · exact enter_quiet q self p h ht
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  split
  · exact T.ok (Quiet.refl h ht)
  · exact enter_quiet q self p h ht

theorem core.engine.hand.Engine.press_field.sp (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (spot : core.input.Spot) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.press_field self p spot) (Edits q self) := by
  unfold core.engine.hand.Engine.press_field
  have k0 : Edits q self self := Goes.refl h ht
  have k1 : ∀ v, T True (do
      let (_, self1) ← core.engine.edit.Engine.enter self p
      let self2 ← core.engine.edit.Engine.put self1 p v
      core.engine.hand.Engine.save_by_hand self2) (Edits q self) := by
    intro v
    refine T.bind (enter_goes q self p h ht) ?_
    rintro ⟨_, s1⟩ - h1
    replace h1 : Quiet q self s1 := h1
    try sq_simp
    refine T.bind (put_quiet q s1 p v h1.1 h1.2.2) ?_
    rintro s2 - h2
    refine T.mono (core.engine.hand.Engine.save_by_hand.sp q s2 h2.1 h2.2.2) ?_
    rintro r - h3
    exact (h1.trans h2).then h3
  have k2 : ∀ id, T True (core.engine.hand.Engine.enter_again self p id) (Edits q self) := fun id =>
    T.mono (core.engine.hand.Engine.enter_again.sp q self p id h ht) (fun _ _ h => h.edits)
  have k3 : T True (core.engine.hand.Engine.enter_once self p) (Edits q self) :=
    T.mono (core.engine.hand.Engine.enter_once.sp q self p h ht) (fun _ _ h => h.edits)
  refine T.bind (T.of (core.engine.focus.Engine.is_ready.sp _ _)) ?_
  intro b _ _
  split
  swap
  · refine T.bind (T.of (core.engine.hand.Engine.why_not.sp _ _)) ?_
    intro o _ _
    split
    · exact T.ok k0
    · exact T.mono (say_quiet q self _ _ h ht) (fun _ _ h => h.edits)
  sq_simp
  split
  · exact T.ok k0
  rename_i f hf
  split
  · exact core.engine.edit.Engine.flip.sp q self p h ht
  · refine T.bind (T.of (core.engine.hand.option_at.sp _ _)) ?_
    intro o1 _ _
    split
    · exact k2 _
    · exact k1 _
  · exact k3
  · split
    · exact k2 _
    · exact k2 _
    · refine T.bind (T.of (core.ruler.clamp.sp _ _ _)) ?_
      intro to1 _ _
      exact k1 _
    · refine T.bind (T.of (core.ruler.clamp.sp _ _ _)) ?_
      intro to1 _ _
      exact k1 _
    · exact k2 _
  · exact k3
  · refine T.bind (core.engine.hand.Engine.enter_once.sp q self p h ht) ?_
    rintro s1 - h1
    have low : ∀ (F : alloc.vec.Vec core.field.Field), EachR KeepsField s1.view.fields.val F.val →
        Edits q self { s1 with view := { s1.view with fields := F } } :=
      fun F hF => (h1.trans ((Stays.fields h1.1 hF).quiet h1.2.2)).edits
    try sq_simp
    split
    all_goals (try exact T.ok (low _ set_got_field))
    split
    · refine T.ok (low _ ?_)
      simpa using EachR.refl KeepsField.refl _
    rename_i g hg
    refine T.bind (T.of (core.field.Control.hold.sp _ _)) ?_
    intro c _ hc
    exact T.ok (low _ (set_keeps KeepsField.refl hg ⟨rfl, rfl, rfl, rfl, rfl, hc, id⟩))
  · refine T.bind (core.engine.hand.Engine.enter_once.sp q self p h ht) ?_
    rintro s1 - h1
    have low : ∀ (F : alloc.vec.Vec core.field.Field), EachR KeepsField s1.view.fields.val F.val →
        Edits q self { s1 with view := { s1.view with fields := F } } :=
      fun F hF => (h1.trans ((Stays.fields h1.1 hF).quiet h1.2.2)).edits
    try sq_simp
    split
    · refine T.ok (low _ ?_)
      simpa using EachR.refl KeepsField.refl _
    rename_i g hg
    exact T.ok (low _ (set_keeps KeepsField.refl hg ⟨rfl, rfl, rfl, rfl, rfl, keeps_control_refl _, id⟩))
  · exact T.ok k0

/-- An entry of this list that is awake. -/
def Awake (cs : List core.view.Command) (id : core.ids.CommandId) : Prop := ∃ c ∈ cs, c.id = id ∧ c.asleep = false
theorem RunAt.awake {cs p id} (h : RunAt cs p id) : Awake cs id := by
  obtain ⟨c, h1, h2, h3⟩ := h; exact ⟨c, List.mem_of_getElem? h1, h2, h3⟩
theorem Goes.runs {q n K V} {a b : core.engine.Engine} (h : Goes q n (May NoCommand V) a b) (hV : ∀ i v, V i v → MaySave a.view.fields.val i v) : Ran q K a b :=
  h.ran (fun _ h => False.elim h) hV
theorem Goes.runs0 {q n K} {a b : core.engine.Engine} (h : Goes q n (May NoCommand NoSave) a b) : Ran q K a b :=
  h.runs (fun _ _ h => False.elim h)
theorem Goes.runs1 {q n K} {a b : core.engine.Engine} (h : Goes q n (May NoCommand (MaySave a.view.fields.val)) a b) : Ran q K a b :=
  h.runs (fun _ _ h => h)
theorem Quiet.runs {q K} {a b : core.engine.Engine} (h : Quiet q a b) : Ran q K a b := Goes.runs1 h.edits

theorem core.engine.hand.Engine.pressed.sp (q : Prop) (self : core.engine.Engine) (t : core.input.Target) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.pressed self t) (Ran q (Awake self.view.commands.val) self) := by
  unfold core.engine.hand.Engine.pressed
  have k0 : Ran q (Awake self.view.commands.val) self self := (Quiet.refl h ht).runs
  split
  · exact T.ok (Quiet.runs ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro asks _ _
  split
  · refine T.bind (T.of (core.view.View.command_place.sp _ _)) ?_
    intro o _ _
    split
    · exact T.ok k0
    sq_simp
    split
    · exact T.ok k0
    refine T.bind (T.of (core.engine.focus.Engine.in_question.sp _ _)) ?_
    intro b _ _
    split
    · refine T.bind (T.of (core.engine.focus.Engine.command_seen.sp _ _ _)) ?_
      intro b _ _
      split
      · refine T.mono (core.engine.command.Engine.run_command.sp q self _ h ht) ?_
        rintro r - ⟨h1, h2, h3⟩
        exact ⟨h1, h2.mono' (May.mono (fun _ h => h.awake) (fun _ _ h => False.elim h)), h3⟩
      · exact T.ok k0
    · exact T.ok k0
  · split
    · exact T.ok k0
    refine T.bind (T.of (core.engine.focus.Engine.page_seen.sp _)) ?_
    intro b _ _
    have k1 := fun p => T.mono (core.engine.command.Engine.open_tab.sp q self p h ht) (fun _ _ h => Goes.runs0 (K := Awake self.view.commands.val) h)
    split
    · refine T.bind (T.of (core.view.View.tab_place.sp _ _)) ?_
      intro o _ _
      split
      · exact T.ok k0
      sq_simp
      split
      · exact T.ok k0
      try dsimp only
      split
      · exact k1 _
      refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro b _ _
      split
      · exact k1 _
      · exact T.ok k0
    · exact T.ok k0
  · split
    · exact T.ok k0
    · refine T.mono (core.engine.search.Engine.pick_row.sp q self _ _ h) ?_
      rintro r - ⟨h1, rfl | ⟨h2, h3, h4, h5⟩⟩
      · exact k0
      · exact Goes.runs0 (n := none) ⟨h1, Or.inr h2, by intro hn; rw [h4] at hn; exact ⟨h5.trans (ht hn).1, h3⟩⟩
  · split
    · exact T.ok k0
    · exact T.mono (tell_quiet q self _ h ht (fun h => h) trivial) (fun _ _ h => h.runs)
  · refine T.bind (T.of (core.view.View.field_place.sp _ _ _)) ?_
    intro o _ _
    split
    · exact T.ok k0
    refine T.bind (T.of (core.engine.focus.Engine.field_seen.sp _ _)) ?_
    intro b _ _
    split
    · exact T.mono (core.engine.hand.Engine.press_field.sp q self _ _ h ht) (fun _ _ h => Goes.runs1 h)
    · exact T.ok k0
  · refine T.mono (core.engine.draw.Engine.go.sp q _ _ h) ?_
    rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
    exact Goes.runs0 ⟨h6, h7, ht⟩
  · exact T.ok k0

theorem core.engine.hand.Engine.point.sp (q : Prop) (self : core.engine.Engine) (x : Option core.input.Pointed) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.point self x) (Quiet q self) := by
  unfold core.engine.hand.Engine.point
  dsimp only
  split
  · exact T.ok (Quiet.refl h ht)
  refine T.bind (Q := fun p => p.1 = self.view) ?_ ?_
  · sq
    all_goals first | exact rfl | trivial
  rintro ⟨v, sy⟩ - hv
  dsimp only at hv
  subst hv
  simp only [uncurry_any]
  split
  · exact T.ok ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  · exact T.ok ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩

theorem core.engine.hand.Engine.hold_mark.sp (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (m : core.field.Mark) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.hold_mark self p m) (Quiet q self) := by
  unfold core.engine.hand.Engine.hold_mark
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split <;> exact T.ok trivial
  intro o _ _
  have low : ∀ (F : alloc.vec.Vec core.field.Field), EachR KeepsField self.view.fields.val F.val →
        Quiet q self { self with view := { self.view with fields := F }, gesture := o } :=
      fun F hF => (Stays.fields h hF).quiet ht
  sq_simp
  split
  · refine T.ok (low _ ?_)
    simpa using EachR.refl KeepsField.refl _
  rename_i g hg
  split
  all_goals
    refine T.bind (T.of (core.field.Control.hold.sp _ _)) ?_
    intro c _ hc
    exact T.ok (low _ (set_keeps KeepsField.refl hg ⟨rfl, rfl, rfl, rfl, rfl, hc, id⟩))

theorem core.engine.hand.Engine.hold_away.sp (q : Prop) (self : core.engine.Engine) (a : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.hold_away self a) (Quiet q self) := by
  unfold core.engine.hand.Engine.hold_away
  split
  · exact T.ok (Quiet.refl h ht)
  · exact T.ok ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩

theorem core.engine.hand.Engine.drag_move.sp (q : Prop) (self : core.engine.Engine) (g : core.input.Grip) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.drag_move self g) (Quiet q self) := by
  unfold core.engine.hand.Engine.drag_move
  have k0 := Quiet.refl h ht
  split
  · exact T.ok k0
  split
  · exact T.ok k0
  sq_simp
  split
  · exact T.ok k0
  split
  · exact tell_quiet q self _ h ht (fun h => h) trivial
  try dsimp only
  split
  · exact T.ok k0
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  split
  swap
  · exact T.ok k0
  refine T.bind (T.of (core.engine.hand.under_the_hand.sp _ _ _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  try simp only [uncurry_any]
  refine T.bind (Q := Quiet q self) ?_ ?_
  · split
    · exact T.ok k0
    · exact core.engine.hand.Engine.hold_mark.sp q self _ _ h ht
  rintro s1 - h1
  have k2 : ∀ s, Quiet q self s → ∀ p v, T True (core.engine.edit.Engine.put s p v) (Quiet q self) := fun s hs p v =>
    T.mono (put_quiet q s p v hs.1 hs.2.2) (fun _ _ h => hs.trans h)
  refine T.bind (T.of (core.engine.hand.Engine.slides.sp _ _)) ?_
  intro b2 _ _
  split
  · refine T.bind (core.engine.hand.Engine.hold_away.sp q s1 _ h1.1 h1.2.2) ?_
    rintro s2 - h2
    refine T.bind (T.of (core.engine.hand.Engine.value_before.sp _)) ?_
    intro o2 _ _
    split
    · split
      · exact k2 _ (h1.trans h2) _ _
      · exact k2 _ (h1.trans h2) _ _
    · exact k2 _ (h1.trans h2) _ _
  · exact k2 _ h1 _ _

theorem core.engine.hand.Engine.drag_start.sp (q : Prop) (self : core.engine.Engine) (id : core.ids.FieldId) (g : core.input.Grip) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.drag_start self id g) (Quiet q self) := by
  unfold core.engine.hand.Engine.drag_start
  have k0 : Quiet q self { self with gesture := none, spent_until := 0#u64 } := ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  refine T.bind (T.of (core.view.View.field_place.sp _ _ _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.field_seen.sp _ _)) ?_
  intro b _ _
  split
  swap
  · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.is_ready.sp _ _)) ?_
  intro b _ _
  split
  swap
  · exact T.ok k0
  refine T.bind (T.of (core.engine.hand.Engine.reads_itself.sp _ _ _)) ?_
  intro o1 _ _
  split
  · exact T.ok k0
  refine T.bind (core.engine.hand.Engine.enter_once.sp q _ _ k0.1 k0.2.2) ?_
  rintro s1 - h1
  have h2 := h1.1
  split
  · refine T.mono (tell_quiet q _ _ (by inv) h1.2.2 (fun h => h) trivial) ?_
    rintro r - h3
    exact (k0.trans h1).trans h3
  · refine T.mono (core.engine.hand.Engine.drag_move.sp q _ _ (by inv) h1.2.2) ?_
    rintro r - h3
    exact (k0.trans h1).trans h3

theorem core.engine.hand.Engine.drag_end.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.hand.Engine.drag_end self) (Edits q self) := by
  unfold core.engine.hand.Engine.drag_end
  simp only [uncurry_any]
  generalize (core.option.Option.take self.gesture).2 = o1
  split
  · exact T.ok (Quiet.edits ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  try sq_simp
  generalize core.num.U64.saturating_add self.now core.engine.SPENT_MS = i
  have k0 : Quiet q self { self with gesture := o1, spent_until := i } := ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  have k1 : T True (core.engine.edit.Engine.save { self with gesture := o1, spent_until := i }) (Edits q self) :=
    T.mono (save_goes q _ k0.1 k0.2.2) (fun _ _ h => k0.then h)
  split
  · exact T.ok k0.edits
  split
  · exact T.ok k0.edits
  try dsimp only
  split
  · exact T.ok k0.edits
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro b _ _
  split
  swap
  · exact T.ok k0.edits
  have k2 : ∀ p, T True (do
      let o2 ← core.engine.edit.Engine.zone_at { self with gesture := o1, spent_until := i } p
      let b2 ← core.plain.is core.field.Zone.Insts.CoreCmpPartialEqZone core.field.Zone.Insts.CoreMarkerCopy o2 core.field.Zone.Question
      if b2 then ok { self with gesture := o1, spent_until := i } else core.engine.edit.Engine.save { self with gesture := o1, spent_until := i }) (Edits q self) := by
    intro p
    refine T.bind (T.of (core.engine.edit.Engine.zone_at.sp _ _)) ?_
    intro o2 _ _
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b _ _
    split
    · exact T.ok k0.edits
    · exact k1
  split
  · refine T.mono (core.engine.edit.Engine.drop_edit.sp _) ?_
    rintro r - ⟨F, O, G, rfl, h1, h2⟩
    have h3 := k0.1
    exact (k0.trans ⟨h3.fields h1 |> fun h => by inv, h2, fun hn => ⟨(ht hn).1, rfl⟩⟩).edits
  split
  · refine T.bind (T.of (core.engine.focus.Engine.acts_at.sp _ _)) ?_
    intro b _ _
    split
    · exact k2 _
    · refine T.bind (T.of (core.engine.edit.Engine.is_changed.sp _)) ?_
      intro b _ _
      split
      · exact k2 _
      · exact T.ok (Quiet.edits ⟨by inv, CalmOf.refl _ _ _ _ _, fun hn => ⟨(ht hn).1, rfl⟩⟩)
  · exact k2 _

/-! ## Eng15a -/

/-- The command stands on the page or on one of its tabs. -/
def Paged : core.view.Place → Prop
  | .Page | .Tab _ => True
  | _ => False
/-- A command a key may run: it is awake, and it is in the question if there is one. -/
def Fit0 (self : core.engine.Engine) (id : core.ids.CommandId) : Prop :=
  ∃ c ∈ self.view.commands.val, c.id = id ∧ c.asleep = false ∧ (self.view.question ≠ none → c.place = .Question)
/-- The same, and one press runs what is only on the folded page if Enter does so too or the panel marked it. -/
def Fit (self : core.engine.Engine) (id : core.ids.CommandId) : Prop :=
  ∃ c ∈ self.view.commands.val, c.id = id ∧ c.asleep = false ∧ (self.view.question ≠ none → c.place = .Question) ∧
    (self.view.question = none → core.engine.focus.Engine.page_seen self = ok false → Paged c.place → c.primary = true ∨ c.direct = true)
theorem Fit.fit0 {self id} (h : Fit self id) : Fit0 self id := by
  obtain ⟨c, h1, h2, h3, h4, -⟩ := h; exact ⟨c, h1, h2, h3, h4⟩

theorem seen_fit {self : core.engine.Engine} {c : core.view.Command} (h : core.engine.focus.Engine.command_seen self c false = ok true)
    (hp : core.engine.focus.Engine.page_seen self = ok false) (hc : Paged c.place) : False := by
  unfold core.engine.focus.Engine.command_seen at h
  rw [if_neg (by decide), hp] at h
  cases hq : c.place <;> rw [hq] at hc h <;> simp [Paged] at hc h

theorem find_command_fit (self : core.engine.Engine) (key : core.view.Chord) (bar inq : Bool) :
    T False (core.engine.command.Engine.find_command self key bar inq) (fun r => ∀ i, r = some i → ∃ c, self.view.commands.val[i.val]? = some c ∧
      (c.place = .Question ↔ inq = true) ∧ core.engine.focus.Engine.command_seen self c false = ok true) := by
  unfold core.engine.command.Engine.find_command core.engine.command.Engine.find_command_loop
  refine T.scan self.view.commands.val.length (vec_len_le _) ?_
  intro i
  unfold core.engine.command.Engine.find_command_loop.body
  sq_simp
  split
  swap
  · exact T.ok (by simp)
  rename_i hi
  have hi' := lt_vec hi
  split
  · exact T.ok ⟨hi', rfl⟩
  rename_i c hc
  refine T.bind (T.of (core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp _ _)) ?_
  intro b _ _
  split
  swap
  · exact T.ok ⟨hi', rfl⟩
  refine T.bind (Q := fun b => (b = true ↔ c.place = .Question)) ?_ ?_
  · unfold core.engine.focus.Engine.in_question
    exact T.of (core.view.Place.Insts.CoreCmpPartialEqPlace.eq.sp _ _)
  intro b1 _ h1
  split
  swap
  · exact T.ok ⟨hi', rfl⟩
  rename_i h2
  refine T.bind (T.of (core.view.Place.Insts.CoreCmpPartialEqPlace.eq.sp _ _)) ?_
  intro b2 _ _
  split
  swap
  · exact T.ok ⟨hi', rfl⟩
  refine T.bind (T.of (core.engine.focus.Engine.command_seen.sp _ _ _)) ?_
  intro b3 h3 _
  split
  swap
  · exact T.ok ⟨hi', rfl⟩
  rename_i h4
  refine T.ok ?_
  intro j hj; cases hj
  exact ⟨c, hc, by rw [← h1, h2], by rw [h3, h4]⟩

theorem find_key_fit (self : core.engine.Engine) (key : core.view.Chord) :
    T False (core.engine.command.Engine.find_key self key) (fun r => ∀ i, r = some (.Command i) → ∀ id, RunAt self.view.commands.val i id → Fit self id) := by
  unfold core.engine.command.Engine.find_key
  refine T.bind (T.of (core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp _ _)) ?_
  intro b _ _
  split
  · exact T.ok (by simp)
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro asks _ ha
  have fin : ∀ (bar inq : Bool), (self.view.question ≠ none → inq = true) → ∀ i, (∃ c, self.view.commands.val[i.val]? = some c ∧
      (c.place = .Question ↔ inq = true) ∧ core.engine.focus.Engine.command_seen self c false = ok true) →
      ∀ id, RunAt self.view.commands.val i id → Fit self id := by
    rintro bar inq hq i ⟨c, h1, h2, h3⟩ id ⟨d, h4, h5, h6⟩
    rw [h1] at h4; cases h4
    exact ⟨c, List.mem_of_getElem? h1, h5, h6, fun h => h2.2 (hq h), fun _ hp hc => (seen_fit h3 hp hc).elim⟩
  refine T.bind (T.of (find_command_fit _ _ _ _)) ?_
  intro o _ ho
  split
  swap
  · refine T.ok ?_
    intro j hj; cases hj
    refine fin false asks ?_ _ (ho _ rfl)
    intro h; rw [ha]; cases hq : self.view.question <;> simp_all
  split
  · exact T.ok (by simp)
  rename_i hna
  have hq : self.view.question = none := by
    cases hq : self.view.question <;> simp_all
  have rest : T False (do
          let o2 ← core.engine.command.Engine.find_command self key true false
          match o2 with
          | none =>
            match key with
            | core.view.Chord.Alt c =>
              let b2 ← core.engine.speak.Engine.offers_retry self
              if b2
              then
                if c = self.panel.retry
                then ok (some core.engine.command.Hit.Retry)
                else
                  if c = core.engine.command.DROP
                  then ok (some core.engine.command.Hit.Drop)
                  else ok none
              else ok none
            | core.view.Chord.Ctrl _ => ok none
            | core.view.Chord.F i =>
              match i with
              | 1#uscalar => ok (some core.engine.command.Hit.Log)
              | 5#uscalar => ok (some core.engine.command.Hit.Look)
              | _ => ok none
            | core.view.Chord.Del => ok none
            | core.view.Chord.Enter => ok none
            | core.view.Chord.Esc => ok none
            | core.view.Chord.AltEnter => ok none
            | core.view.Chord.None => ok none
          | some i => ok (some (core.engine.command.Hit.Command i))) (fun r => ∀ i, r = some (.Command i) → ∀ id, RunAt self.view.commands.val i id → Fit self id) := by
    refine T.bind (T.of (find_command_fit _ _ _ _)) ?_
    intro o2 _ ho2
    split
    · split
      · refine T.bind (T.of (core.engine.speak.Engine.offers_retry.sp _)) ?_
        intro b2 _ _
        split
        · split
          · exact T.ok (by simp)
          · split <;> exact T.ok (by simp)
        · exact T.ok (by simp)
      · exact T.ok (by simp)
      · split <;> exact T.ok (by simp)
      all_goals exact T.ok (by simp)
    · refine T.ok ?_
      intro j hj; cases hj
      exact fin true false (fun h => absurd hq h) _ (ho2 _ rfl)
  refine T.bind (T.of (core.engine.focus.Engine.page_seen.sp _)) ?_
  intro b1 _ _
  split
  · refine T.bind (T.of (core.engine.command.Engine.find_tab.sp _ _)) ?_
    intro o1 _ _
    split
    · exact rest
    · exact T.ok (by simp)
  · exact rest

/-- What a key press brings about. -/
def Keyed (q : Prop) (K : core.ids.CommandId → Prop) (self : core.engine.Engine) (r : core.input.Handled × core.engine.Engine) : Prop :=
  r.1 ≠ .NotNow ∧ Ran q K self r.2
/-- What a key press brings about if it is taken; otherwise nothing changed. -/
def KeyedIf (q : Prop) (K : core.ids.CommandId → Prop) (self : core.engine.Engine) (r : Option core.input.Handled × core.engine.Engine) : Prop :=
  (r.1 = none → r.2 = self) ∧ ∀ h, r.1 = some h → h ≠ .NotNow ∧ Ran q K self r.2
theorem Ran.mono {q K K'} {a b : core.engine.Engine} (h : Ran q K a b) (hK : ∀ i, K i → K' i) : Ran q K' a b :=
  ⟨h.1, h.2.1.mono' (May.mono hK (fun _ _ h => h)), h.2.2⟩
theorem Ran.refl {q K} {a : core.engine.Engine} (h : Inv q a) (ht : Tidy a) : Ran q K a a := (Quiet.refl h ht).runs

theorem core.engine.keys.Engine.name_folded.sp (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.name_folded self p) (Quiet q self) := by
  unfold core.engine.keys.Engine.name_folded
  sq_simp
  split
  · exact T.ok (Quiet.refl h ht)
  refine T.bind (T.of (core.engine.draw.Engine.fold.sp q self _ h)) ?_
  rintro _ - ⟨h1, b, o, rfl⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · sq
    all_goals trivial
  intro sy _ _
  refine T.mono (say_quiet q _ _ _ h1 ht) ?_
  rintro r - ⟨h2, h3, h4⟩
  exact ⟨h2, h3, h4⟩

theorem core.engine.keys.Engine.ctrl_key.sp (q : Prop) (self : core.engine.Engine) (c : Std.U32) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.ctrl_key self c) (Keyed q (Fit self) self) := by
  unfold core.engine.keys.Engine.ctrl_key
  have k0 : ∀ K, Ran q K self self := fun K => Ran.refl h ht
  refine T.bind (T.of (find_key_fit _ _)) ?_
  intro o _ ho
  split
  · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
    intro b _ _
    split
    · exact T.ok ⟨by simp, k0 _⟩
    refine T.bind (T.of (core.engine.focus.Engine.is_narrow.sp _)) ?_
    intro b _ _
    split
    · refine T.bind (T.of (core.engine.command.Engine.find_folded.sp _ _)) ?_
      intro o1 _ _
      split
      · exact T.ok ⟨by simp, k0 _⟩
      · refine T.bind (core.engine.keys.Engine.name_folded.sp q self _ h ht) ?_
        rintro r - h1
        exact T.ok ⟨by simp, h1.runs⟩
    · exact T.ok ⟨by simp, k0 _⟩
  · rename_i hit _
    refine T.bind (core.engine.command.Engine.run.sp q self hit h ht) ?_
    rintro r - h1
    refine T.ok ⟨by simp, h1.mono ?_⟩
    intro id hr
    cases hit with
    | Command i => exact ho i rfl id hr
    | _ => exact hr.elim

theorem core.engine.keys.Engine.key_of_a_command.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key_of_a_command self p) (KeyedIf q (Fit self) self) := by
  unfold core.engine.keys.Engine.key_of_a_command
  have k0 : ∀ K, Ran q K self self := fun K => Ran.refl h ht
  refine T.bind (T.of (core.engine.keys.Engine.function_key.sp _ _)) ?_
  intro o _ _
  split
  · split
    · split
      · refine T.bind (Q := fun _ => True) ?_ ?_
        · eng
          all_goals trivial
        intro i _ _
        refine T.bind (core.engine.keys.Engine.ctrl_key.sp q self i h ht) ?_
        rintro ⟨hd, r⟩ - h1
        refine T.ok ⟨by simp, ?_⟩
        intro h' hh; cases hh; exact h1
      all_goals exact T.ok ⟨fun _ => rfl, by simp⟩
    · exact T.ok ⟨fun _ => rfl, by simp⟩
  · refine T.bind (T.of (find_key_fit _ _)) ?_
    intro o1 _ ho
    split
    · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
      intro b _ _
      split
      · refine T.ok ⟨by simp, ?_⟩
        intro h' hh; cases hh; exact ⟨by simp, k0 _⟩
      · refine T.ok ⟨by simp, ?_⟩
        intro h' hh; cases hh; exact ⟨by simp, k0 _⟩
    · rename_i hit _
      refine T.bind (core.engine.command.Engine.run.sp q self hit h ht) ?_
      rintro r - h1
      refine T.ok ⟨by simp, ?_⟩
      intro h' hh; cases hh
      refine ⟨by simp, h1.mono ?_⟩
      intro id hr
      cases hit with
      | Command i => exact ho i rfl id hr
      | _ => exact hr.elim

theorem core.engine.keys.Engine.key_of_the_log.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key_of_the_log self p) (KeyedIf q (Fit self) self) := by
  unfold core.engine.keys.Engine.key_of_the_log
  have k0 : KeyedIf q (Fit self) self (none, self) := ⟨fun _ => rfl, by simp⟩
  have k1 : ∀ r, Ran q (Fit self) self r → KeyedIf q (Fit self) self (some .Used, r) := by
    intro r hr
    exact ⟨by simp, by intro h' hh; cases hh; exact ⟨by simp, hr⟩⟩
  have k2 : T True (do
      let b4 ← core.engine.keys.Engine.is_on_the_log_tab self
      if b4
      then
        let self1 ← core.engine.settings.Engine.settings self none
        ok (some core.input.Handled.Used, self1)
      else ok (none, self)) (KeyedIf q (Fit self) self) := by
    refine T.bind (T.of (core.engine.keys.Engine.is_on_the_log_tab.sp _)) ?_
    intro b _ _
    split
    · refine T.bind (core.engine.settings.Engine.settings.sp q self _ h ht) ?_
      rintro r - h1
      exact T.ok (k1 _ h1.runs0)
    · exact T.ok k0
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  split
  · exact T.ok k0
  refine T.bind (T.of (core.engine.keys.Engine.log_is_open.sp _)) ?_
  intro b _ _
  split
  · refine T.bind (Q := fun _ => True) ?_ ?_
    · sq
      all_goals trivial
    rintro ⟨k, b2⟩ - -
    try simp only [uncurry_any]
    split
    · refine T.bind (core.engine.settings.Engine.close_log.sp q self h ht) ?_
      rintro r - h1
      exact T.ok (k1 _ h1.runs0)
    refine T.bind (Q := fun _ => True) ?_ ?_
    · sq
      all_goals trivial
    intro b3 _ _
    split
    · exact k2
    · exact T.ok k0
  · refine T.bind (Q := fun _ => True) ?_ ?_
    · sq
      all_goals trivial
    intro b3 _ _
    split
    · exact k2
    · exact T.ok k0

theorem core.engine.keys.Engine.alt_key.sp (q : Prop) (self : core.engine.Engine) (key : core.input.Key) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.alt_key self key) (Ran q (Fit self) self) := by
  unfold core.engine.keys.Engine.alt_key
  have k0 : ∀ K, Ran q K self self := fun K => Ran.refl h ht
  refine T.bind (T.of (core.engine.keys.with_alt.sp _)) ?_
  intro chord _ _
  refine T.bind (T.of (find_key_fit _ _)) ?_
  intro o _ ho
  split
  · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
    intro b _ hb
    split
    · exact T.ok (k0 _)
    rename_i hnb
    have hq : self.view.question = none := by cases hq : self.view.question <;> simp_all
    refine T.bind (T.of (core.engine.focus.Engine.is_narrow.sp _)) ?_
    intro b _ _
    split
    swap
    · exact T.ok (k0 _)
    refine T.bind (T.of (core.view.Chord.Insts.CoreCmpPartialEqChord.eq.sp _ _)) ?_
    intro b _ _
    split
    · exact T.ok (k0 _)
    refine T.bind (T.of (core.engine.command.Engine.find_folded.sp _ _)) ?_
    intro o1 _ _
    split
    · exact T.ok (k0 _)
    sq_simp
    split
    · exact T.ok (k0 _)
    rename_i place _ _ c hc
    have k1 : (c.primary = true ∨ c.direct = true) → T True (core.engine.command.Engine.run self (.Command place)) (Ran q (Fit self) self) := by
      intro hp
      refine T.mono (core.engine.command.Engine.run.sp q self _ h ht) ?_
      rintro r - h1
      refine h1.mono ?_
      rintro id ⟨d, h2, h3, h4⟩
      rw [hc] at h2; cases h2
      exact ⟨c, List.mem_of_getElem? hc, h3, h4, fun h => absurd hq h, fun _ _ _ => hp⟩
    split
    · rename_i hp; exact k1 (Or.inl hp)
    split
    · rename_i hp; exact k1 (Or.inr hp)
    · exact T.mono (core.engine.keys.Engine.name_folded.sp q self _ h ht) (fun _ _ h => h.runs)
  · rename_i hit _
    refine T.mono (core.engine.command.Engine.run.sp q self hit h ht) ?_
    rintro r - h1
    refine h1.mono ?_
    intro id hr
    cases hit with
    | Command i => exact ho i rfl id hr
    | _ => exact hr.elim

/-- Only the fold changed. -/
def Folds (self r : core.engine.Engine) : Prop := ∃ b o, r = { self with shut := b, memory := { self.memory with shut := o } }
theorem fold_folds (q : Prop) (self : core.engine.Engine) (b : Bool) (h : Inv q self) (ht : Tidy self) :
    T False (core.engine.draw.Engine.fold self b) (fun r => Quiet q self r ∧ Folds self r) := by
  refine T.mono (core.engine.draw.Engine.fold.sp q self b h) ?_
  rintro _ - ⟨h1, b, o, rfl⟩
  exact ⟨⟨h1, CalmOf.refl _ _ _ _ _, ht⟩, b, o, rfl⟩

theorem core.engine.keys.Engine.open_page_on_tab.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.open_page_on_tab self) (Quiet q self) := by
  unfold core.engine.keys.Engine.open_page_on_tab
  refine T.bind (T.of (fold_folds q self _ h ht)) ?_
  rintro s1 - ⟨h1, -⟩
  split
  · exact T.ok h1
  refine T.bind (T.of (core.view.View.tab_place.sp _ _)) ?_
  intro o _ _
  split
  · exact T.ok h1
  sq_simp
  split
  · exact T.ok h1
  try dsimp only
  split
  · exact T.mono (say_quiet q s1 _ _ h1.1 h1.2.2) (fun _ _ h => h1.trans h)
  · exact T.ok h1

theorem core.engine.clock.Engine.alt.sp (q : Prop) (self : core.engine.Engine) (d : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.clock.Engine.alt self d) (Quiet q self) := by
  unfold core.engine.clock.Engine.alt
  dsimp only
  split
  · split
    · exact T.ok ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
    · exact T.ok (Quiet.refl h ht)
  · exact T.ok ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩

/-! ## Eng15b -/

theorem Ran.awake {q} {a b : core.engine.Engine} {p : Std.Usize} (hq : a.view.question = none) (h : Ran q (RunAt a.view.commands.val p) a b) : Ran q (Fit0 a) a b := by
  refine h.mono ?_
  rintro id ⟨c, h1, h2, h3⟩
  exact ⟨c, List.mem_of_getElem? h1, h2, h3, fun h => absurd hq h⟩
theorem run_command_ran (q : Prop) (self : core.engine.Engine) (p : Std.Usize) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run_command self p) (Ran q (RunAt self.view.commands.val p) self) := by
  refine T.mono (core.engine.command.Engine.run_command.sp q self p h ht) ?_
  rintro r - ⟨h1, h2, h3⟩
  exact ⟨h1, h2.mono' (May.mono (fun _ h => h) (fun _ _ h => False.elim h)), h3⟩
theorem pick_row_ran (q K) (self : core.engine.Engine) (r : core.ids.RowId) (t : core.engine.Focus) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.pick_row self r t) (Ran q K self) := by
  refine T.mono (core.engine.search.Engine.pick_row.sp q self _ _ h) ?_
  rintro r - ⟨h1, rfl | ⟨h2, h3, h4, h5⟩⟩
  · exact Ran.refl h ht
  · exact Goes.runs0 (n := none) ⟨h1, Or.inr h2, by intro hn; rw [h4] at hn; exact ⟨h5.trans (ht hn).1, h3⟩⟩
theorem go_ran (q K) (self : core.engine.Engine) (g : core.view.Goto) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.draw.Engine.go self g) (Ran q K self) := by
  refine T.mono (core.engine.draw.Engine.go.sp q _ _ h) ?_
  rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
  exact Goes.runs0 ⟨h6, h7, ht⟩
theorem focus_search_quiet (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.focus.Engine.focus_search self) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_search.sp _)) ?_
  rintro r - (⟨-, rfl⟩ | ⟨h1, c, rfl⟩)
  · exact Quiet.refl h ht
  · exact ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
theorem focus_list_quiet (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.focus.Engine.focus_list self) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_list.sp _)) ?_
  rintro r - rfl
  exact ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
theorem focus_field_quiet (q : Prop) (self : core.engine.Engine) (o : Option Std.Usize) (h : Inv q self) (ho : ∀ k, o = some k → k.val < self.view.fields.val.length) :
    T True (core.engine.focus.Engine.focus_field self o) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_field.sp _ _)) ?_
  rintro r - rfl
  refine ⟨{ h with fieldIn := ho, editOk := fun h => absurd rfl h, searchOk := by intro h; cases h }, CalmOf.refl _ _ _ _ _, fun h => absurd rfl h⟩
theorem fold_quiet (q : Prop) (self : core.engine.Engine) (b : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.draw.Engine.fold self b) (Quiet q self) := T.mono (T.of (fold_folds q self b h ht)) (fun _ _ h => h.1)

theorem core.engine.keys.Engine.walk.sp (q K) (self : core.engine.Engine) (d : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.walk self d) (Ran q K self) := by
  unfold core.engine.keys.Engine.walk
  have k0 : Ran q K self self := Ran.refl h ht
  refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
  intro o _ _
  split
  · exact T.ok k0
  refine T.bind (Q := fun p => p.1 = self.selected) ?_ ?_
  · split
    · rename_i h; exact T.ok h.symm
    · refine T.bind (T.of (core.engine.focus.Engine.selected_hidden.sp _)) ?_
      intro b _ _
      refine T.bind (Q := fun _ => True) ?_ ?_
      · split
        · exact T.ok trivial
        · refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
          intro o2 _ _
          exact T.mono (T.of (core.plain.is.sp _ _ _ _ (by eqs))) (fun _ _ _ => trivial)
      intro b1 _ _
      exact T.ok rfl
  rintro ⟨o1, first⟩ - ho1
  dsimp only at ho1
  subst ho1
  simp only [uncurry_any]
  have k1 : T True (do
      let o2 ← core.engine.focus.Engine.neighbour self d
      let o3 ← core.engine.focus.Engine.row_id self o2
      match o3 with
      | none => ok self
      | some row => core.engine.search.Engine.pick_row self row core.engine.Focus.List) (Ran q K self) := by
    refine T.bind (T.of (core.engine.focus.Engine.neighbour.sp _ _)) ?_
    intro o2 _ _
    refine T.bind (T.of (core.engine.focus.Engine.row_id.sp _ _)) ?_
    intro o3 _ _
    split
    · exact T.ok k0
    · exact pick_row_ran q K self _ _ h ht
  split
  · exact k1
  split
  · refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
    intro b _ _
    split
    · refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
      intro b _ _
      split
      · exact T.mono (focus_search_quiet q self h ht) (fun _ _ h => h.runs)
      · exact T.ok k0
    · exact k1
  · exact k1

theorem primary_ran (q : Prop) (self : core.engine.Engine) (hq : self.view.question = none) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.command.Engine.run_primary self) (Ran q (Fit0 self) self) := by
  refine T.mono (core.engine.command.Engine.run_primary.sp q self h ht) ?_
  rintro r - h1
  refine h1.mono ?_
  rintro id ⟨-, p, c, h1, h2, h3⟩
  exact ⟨c, List.mem_of_getElem? h1, h2, h3, fun h => absurd hq h⟩

theorem core.engine.keys.Engine.enter_field_or_act.sp (q : Prop) (self : core.engine.Engine) (hq : self.view.question = none) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.enter_field_or_act self) (Ran q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.enter_field_or_act
  have k1 : T True (do
    let (v, o, enter) ←
      match self.selected with
      | none => ok (self.view, none, none)
      | some id =>
        do
        let o1 ← core.view.View.row_place self.view id
        let (v1, o2) ←
          match o1 with
          | none => ok (self.view, none)
          | some i =>
            do
            let s := alloc.vec.Vec.deref self.view.rows
            let o3 ←
              core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice
                core.find.Row) s i
            let o4 ← match o3 with
                       | none => ok none
                       | some r => ok r.enter
            ok (self.view, o4)
        ok (v1, self.selected, o2)
    match enter with
    | none =>
      core.engine.command.Engine.run_primary
        { self with view := v, selected := o }
    | some goto =>
      core.engine.draw.Engine.go { self with view := v, selected := o } goto) (Ran q (Fit0 self) self) := by
    refine T.bind (Q := fun p => p.1 = self.view ∧ p.2.1 = self.selected) ?_ ?_
    · split
      · rename_i h; exact T.ok ⟨rfl, h.symm⟩
      · refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
        intro o1 _ _
        refine T.bind (Q := fun p => p.1 = self.view) ?_ ?_
        · split
          · exact T.ok rfl
          · sq_simp
            refine T.bind (Q := fun _ => True) ?_ ?_
            · split <;> exact T.ok trivial
            intro o4 _ _
            exact T.ok rfl
        rintro ⟨v1, o2⟩ - hv
        dsimp only at hv; subst hv
        exact T.ok ⟨rfl, rfl⟩
    rintro ⟨v, o, en⟩ - ⟨h1, h2⟩
    dsimp only at h1 h2; subst h1 h2
    simp only [uncurry_any]
    split
    · exact primary_ran q self hq h ht
    · exact go_ran q _ self _ h ht
  split
  · exact k1
  · exact k1
  · split
    · exact k1
    · refine T.bind (T.of (core.engine.keys.Engine.on_switch.sp _)) ?_
      intro o _ _
      try dsimp only
      split
      · exact T.mono (core.engine.edit.Engine.flip.sp q self _ h ht) (fun _ _ h => h.runs1)
      · exact T.mono (enter_quiet q self _ h ht) (fun _ _ h => h.runs)

theorem core.engine.keys.Engine.run_marked.sp (q : Prop) (self : core.engine.Engine) (esc : Bool) (hq : self.view.question = none) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.run_marked self esc) (fun r => Keyed q (Fit0 self) self r ∧ (r.1 ≠ .Used → r.2 = self)) := by
  unfold core.engine.keys.Engine.run_marked core.engine.keys.Engine.run_marked_loop
  have hl := vec_len_le self.view.commands
  refine T.loop (fun i => self.view.commands.val.length - i.val) (fun _ => True) _ trivial ?_
  rintro i -
  unfold core.engine.keys.Engine.run_marked_loop.body
  sq_simp
  split
  swap
  · exact T.ok ⟨⟨by simp, Ran.refl h ht⟩, fun _ => rfl⟩
  rename_i hi
  have hi' := lt_vec hi
  have hn := next_place hi' hl
  have k1' : T True (ok (cont (core.num.Usize.saturating_add i 1#usize))) (Going (fun _ : Std.Usize => True) (fun i : Std.Usize => self.view.commands.val.length - i.val)
      (fun r : core.input.Handled × core.engine.Engine => Keyed q (Fit0 self) self r ∧ (r.1 ≠ .Used → r.2 = self)) i) := by
    refine T.ok ⟨trivial, ?_⟩
    show self.view.commands.val.length - (core.num.Usize.saturating_add i 1#usize).val < self.view.commands.val.length - i.val
    omega
  have k2 : T True (do
      let self1 ← core.engine.command.Engine.run_command self i
      ok (done (core.input.Handled.Used, self1))) (Going (fun _ : Std.Usize => True) (fun i : Std.Usize => self.view.commands.val.length - i.val)
      (fun r : core.input.Handled × core.engine.Engine => Keyed q (Fit0 self) self r ∧ (r.1 ≠ .Used → r.2 = self)) i) := by
    refine T.bind (run_command_ran q self i h ht) ?_
    rintro r - h1
    exact T.ok ⟨⟨by simp, Ran.awake hq h1⟩, by simp⟩
  repeat' (first | exact k1' | exact k2 | split)

theorem core.engine.keys.Engine.key_in_field.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (inq : Bool) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key_in_field self p inq) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.key_in_field
  have k0 : ∀ x, x ≠ .NotNow → Keyed q (Fit0 self) self (x, self) := fun x hx => ⟨hx, Ran.refl h ht⟩
  split
  · exact T.ok (k0 _ (by simp))
  sq_simp
  split
  · exact T.ok (k0 _ (by simp))
  refine T.bind (T.of (core.field.Control.is_words.sp _)) ?_
  intro b _ _
  split
  · split
    · refine T.bind (T.of (core.engine.keys.is_up_or_down.sp _)) ?_
      intro b _ _
      split
      · refine T.bind (T.of (core.field.Control.is_note.sp _)) ?_
        intro b _ _
        split <;> exact T.ok (k0 _ (by simp))
      · exact T.ok (k0 _ (by simp))
    · exact T.ok (k0 _ (by simp))
  refine T.bind (T.of (core.field.Control.is_own.sp _)) ?_
  intro b _ _
  split
  · refine T.bind (tell_quiet q self _ h ht (fun h => h) trivial) ?_
    rintro r - h1
    exact T.ok ⟨by simp, h1.runs⟩
  · refine T.bind (T.of (core.engine.focus.Engine.field_key.sp _)) ?_
    intro o _ _
    split
    · exact T.ok (k0 _ (by simp))
    · refine T.bind (core.engine.edit.Engine.edit_key.sp q self _ _ _ h) ?_
      rintro ⟨b, r⟩ - h1
      exact T.ok ⟨by simp, (Stays.quiet h1 ht).runs⟩

theorem core.engine.keys.Engine.editing_key.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.editing_key self p) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.editing_key
  have k0 : ∀ x, x ≠ .NotNow → Keyed q (Fit0 self) self (x, self) := fun x hx => ⟨hx, Ran.refl h ht⟩
  have k1 := core.engine.keys.Engine.key_in_field.sp q self p false h ht
  have drop : ∀ (e : core.engine.Engine), Inv q e → Tidy e → T True (core.engine.edit.Engine.drop_edit e) (Quiet q e) := by
    intro e h ht
    refine T.mono (core.engine.edit.Engine.drop_edit.sp e) ?_
    rintro r - ⟨F, O, G, rfl, h1, h2⟩
    exact ⟨h.fields h1 |> fun h => by inv, h2, fun hn => ⟨(ht hn).1, rfl⟩⟩
  split
  · exact T.ok (k0 _ (by simp))
  split
  all_goals (try exact k1)
  · split
    · exact k1
    · refine T.bind (save_goes q self h ht) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1.runs1⟩
  · refine T.bind (drop self h ht) ?_
    rintro r - h1
    exact T.ok ⟨by simp, h1.runs⟩
  · refine T.bind (T.of (core.engine.focus.Engine.acts_at.sp _ _)) ?_
    intro acts _ _
    refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
    rintro t - ⟨t1, t2⟩
    have h2 : Inv q { self with todo := t } := by inv
    have h3 : Calm True True none (May NoCommand NoSave) self { self with todo := t } :=
      ⟨FrameOf.refl _ _ _, ⟨[], by simp, by simp⟩, ⟨[_], [], t2, rfl, trivial, nu_cons rfl nu_nil, nu_nil⟩⟩
    split
    · refine T.bind (drop _ h2 ht) ?_
      rintro r - ⟨h4, h5, h6⟩
      exact T.ok ⟨by simp, Goes.runs0 (n := none) ⟨h4, Or.inl (h3.trans_any h5), h6⟩⟩
    · refine T.bind (save_goes q _ h2 ht) ?_
      rintro r - h4
      exact T.ok ⟨by simp, Goes.runs1 (Goes.afterSave h3 h4)⟩

theorem core.engine.keys.Engine.search_key.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (hq : self.view.question = none) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.search_key self p) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.search_key
  have k0 : ∀ x, x ≠ .NotNow → Keyed q (Fit0 self) self (x, self) := fun x hx => ⟨hx, Ran.refl h ht⟩
  split
  all_goals (try exact T.ok (k0 _ (by simp)))
  · refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
    intro b _ _
    split
    · refine T.bind (core.engine.settings.Engine.settings.sp q self _ h ht) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1.runs0⟩
    · refine T.bind (primary_ran q self hq h ht) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1⟩
  · try dsimp only
    refine T.bind (Q := fun p => p.1 = self.panel) ?_ ?_
    · split
      · refine T.bind (Q := fun _ => True) ?_ ?_
        · eng
          all_goals trivial
        intro f _ _
        exact T.ok rfl
      · exact T.ok rfl
    rintro ⟨p1, f⟩ - hp
    dsimp only at hp; subst hp
    simp only [uncurry_any]
    have k1 : T True (do
        let self1 ← core.engine.search.Engine.clear_search self
        ok (core.input.Handled.Used, self1)) (Keyed q (Fit0 self) self) := by
      refine T.bind (core.engine.search.Engine.clear_search.sp q self h ht) ?_
      rintro r - ⟨h1, h2, h3⟩
      exact T.ok ⟨by simp, h1, h2.mono' (fun _ h => h.any), h3⟩
    refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
    intro b _ _
    split
    · refine T.bind (T.of (alloc.vec.Vec.is_empty.sp _)) ?_
      intro b _ _
      split
      · split
        · exact k1
        · exact T.mono (core.engine.keys.Engine.run_marked.sp q self true hq h ht) (fun _ _ h => h.1)
      · exact k1
    · exact k1
  · refine T.bind (T.of (core.engine.focus.Engine.step.sp _ _)) ?_
    intro next _ hn
    refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
    intro o _ _
    try dsimp only
    split
    · refine T.bind (focus_list_quiet q self h) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1.runs⟩
    split
    · refine T.bind (focus_field_quiet q self next h (fun k hk => (hn.1 k hk).2.1)) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1.runs⟩
    · exact T.ok (k0 _ (by simp))
  · refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
    intro o _ _
    refine T.bind (T.of (core.engine.focus.Engine.row_id.sp _ _)) ?_
    intro o1 _ _
    split
    · exact T.ok (k0 _ (by simp))
    · refine T.bind (pick_row_ran q (Fit0 self) self _ _ h ht) ?_
      rintro r - h1
      exact T.ok ⟨by simp, h1⟩

/-! ## Eng15c -/

theorem keyed_ran {q K} {self : core.engine.Engine} {m : Result core.engine.Engine} {x : core.input.Handled} (h : T True m (Ran q K self)) (hx : x ≠ .NotNow) :
    T True (Std.bind m (fun r => ok (x, r))) (Keyed q K self) :=
  T.bind h (fun r _ h1 => T.ok ⟨hx, h1⟩)
theorem keyed_quiet {q K} {self : core.engine.Engine} {m : Result core.engine.Engine} {x : core.input.Handled} (h : T True m (Quiet q self)) (hx : x ≠ .NotNow) :
    T True (Std.bind m (fun r => ok (x, r))) (Keyed q K self) := keyed_ran (T.mono h (fun _ _ h => h.runs)) hx
theorem keyed_goes {q K n} {self : core.engine.Engine} {m : Result core.engine.Engine} {x : core.input.Handled} (h : T True m (Goes q n (May NoCommand NoSave) self)) (hx : x ≠ .NotNow) :
    T True (Std.bind m (fun r => ok (x, r))) (Keyed q K self) := keyed_ran (T.mono h (fun _ _ h => h.runs0)) hx

theorem core.engine.keys.Engine.browsing_key.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (hq : self.view.question = none) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.browsing_key self p) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.browsing_key
  have k0 : ∀ x : core.input.Handled, x ≠ .NotNow → T True (ok (x, self)) (Keyed q (Fit0 self) self) := fun x hx => T.ok ⟨hx, Ran.refl h ht⟩
  have kf : ∀ b, T True (do let s ← core.engine.draw.Engine.fold self b; ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    fun b => keyed_quiet (fold_quiet q self b h ht) (by simp)
  have kl : T True (do let s ← core.engine.focus.Engine.focus_list self; ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    keyed_quiet (focus_list_quiet q self h) (by simp)
  have ks : T True (do let s ← core.engine.settings.Engine.settings self none; ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    keyed_goes (core.engine.settings.Engine.settings.sp q self _ h ht) (by simp)
  have ke : T True (do let s ← core.engine.keys.Engine.enter_field_or_act self; ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    keyed_ran (core.engine.keys.Engine.enter_field_or_act.sp q self hq h ht) (by simp)
  have kt : T True (do let s ← core.engine.focus.Engine.focus_search self; ok (core.input.Handled.ToText, s)) (Keyed q (Fit0 self) self) :=
    keyed_quiet (focus_search_quiet q self h ht) (by simp)
  have kw : ∀ b, T True (do let s ← core.engine.keys.Engine.walk self b; ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    fun b => keyed_ran (core.engine.keys.Engine.walk.sp q _ self b h ht) (by simp)
  have kp : ∀ b, T True (do let s ← core.engine.Engine.tell self (core.input.Effect.ScrollPage b); ok (core.input.Handled.Used, s)) (Keyed q (Fit0 self) self) :=
    fun b => keyed_quiet (tell_quiet q self _ h ht (fun h => h) trivial) (by simp)
  have kr : ∀ (esc : Bool) (P : core.input.Handled × core.engine.Engine → Result (core.input.Handled × core.engine.Engine)),
      (∀ hd s1, Keyed q (Fit0 self) self (hd, s1) → (hd ≠ .Used → s1 = self) → T True (P (hd, s1)) (Keyed q (Fit0 self) self)) →
      T True (Std.bind (core.engine.keys.Engine.run_marked self esc) P) (Keyed q (Fit0 self) self) := by
    intro esc P hP
    refine T.bind (core.engine.keys.Engine.run_marked.sp q self esc hq h ht) ?_
    rintro ⟨hd, s1⟩ - ⟨h1, h2⟩
    exact hP hd s1 h1 h2
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro onf _ _
  have search : T True (do
          let b1 ← core.engine.focus.Engine.search_open self
          if p.meta
          then ok (core.input.Handled.ToShell, self)
          else
            if b1
            then
              let self1 ← core.engine.focus.Engine.focus_search self
              ok (core.input.Handled.ToText, self1)
            else ok (core.input.Handled.ToShell, self)) (Keyed q (Fit0 self) self) := by
    refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
    intro b _ _
    split
    · exact k0 _ (by simp)
    split
    · exact kt
    · exact k0 _ (by simp)
  have marked : T True (do
          let (h, self1) ← core.engine.keys.Engine.run_marked self false
          let b ←
            core.input.Handled.Insts.CoreCmpPartialEqHandled.eq h
              core.input.Handled.Used
          if b
          then ok (core.input.Handled.Used, self1)
          else
            let b1 ← core.engine.focus.Engine.search_open self1
            if p.meta
            then ok (core.input.Handled.ToShell, self1)
            else
              if b1
              then
                let self2 ← core.engine.focus.Engine.focus_search self1
                ok (core.input.Handled.ToText, self2)
              else ok (core.input.Handled.ToShell, self1)) (Keyed q (Fit0 self) self) := by
    refine kr false _ ?_
    intro hd s1 h1 h2
    try sq_simp
    refine T.bind (T.of (core.input.Handled.Insts.CoreCmpPartialEqHandled.eq.sp _ _)) ?_
    intro b _ hb
    split
    · exact T.ok ⟨by simp, h1.2⟩
    · rename_i hnb
      rw [h2 (fun h => hnb (hb.2 h))]
      exact search
  have nothing : ∀ x : core.input.Handled, x ≠ .NotNow → T True (do let _ ← core.engine.focus.Engine.search_open self; ok (x, self)) (Keyed q (Fit0 self) self) := by
    intro x hx
    refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
    intro b _ _
    exact k0 _ hx
  have esc1 : ∀ x : core.input.Handled, x ≠ .NotNow → T True (do
      let o ← core.engine.focus.Engine.first_row self
      let b1 := core.option.Option.is_some o
      if b1
      then
        let self1 ← core.engine.draw.Engine.fold self true
        ok (core.input.Handled.Used, self1)
      else ok (x, self)) (Keyed q (Fit0 self) self) := by
    intro x hx
    refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
    intro o _ _
    try dsimp only
    split
    · exact kf _
    · exact k0 _ hx
  have esc2 : T True (do
        let o ← core.engine.focus.Engine.first_row self
        let b1 := core.option.Option.is_some o
        if b1
        then
          let self1 ← core.engine.focus.Engine.focus_list self
          ok (core.input.Handled.Used, self1)
        else
          let b2 := core.option.Option.is_some o
          if b2
          then
            let self1 ← core.engine.draw.Engine.fold self true
            ok (core.input.Handled.Used, self1)
          else ok (core.input.Handled.ToShell, self)) (Keyed q (Fit0 self) self) := by
    refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
    intro o _ _
    try dsimp only
    cases core.option.Option.is_some o
    · exact k0 _ (by simp)
    · exact kl
  have tt : (true = true) = True := by simp
  split
  · split
    · cases onf <;> simp only [Bool.false_eq_true, if_true, if_false]
      · exact marked
      · refine T.bind (T.of (core.engine.keys.Engine.on_switch.sp _)) ?_
        intro o _ _
        try dsimp only
        cases core.option.Option.is_some o <;> simp only [Bool.false_eq_true, if_true, if_false]
        · exact search
        · exact ke
    · exact search
  · exact ke
  · -- Escape
    cases onf <;> simp only [Bool.false_eq_true, if_true, if_false]
    · refine kr true _ ?_
      intro hd s1 h1 h2
      try sq_simp
      refine T.bind (T.of (core.input.Handled.Insts.CoreCmpPartialEqHandled.eq.sp _ _)) ?_
      intro b _ hb
      cases b <;> simp only [Bool.false_eq_true, if_true, if_false]
      · rw [h2 (fun h => by simpa using hb.2 h)]
        refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
        intro b _ _
        cases b <;> simp only [Bool.false_eq_true, if_true, if_false]
        · exact esc1 _ (by simp)
        · exact ks
      · exact T.ok ⟨by simp, h1.2⟩
    · refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
      intro b _ _
      cases b <;> simp only [Bool.false_eq_true, if_true, if_false]
      · exact esc2
      · exact ks
  · -- Tab
    split
    · exact keyed_quiet (say_quiet q self _ _ h ht) (by simp)
    refine T.bind (T.of (core.engine.focus.Engine.step.sp _ _)) ?_
    intro o _ ho
    split
    · refine T.bind (T.of (core.engine.keys.Engine.why_no_field.sp _)) ?_
      intro sy _ _
      exact keyed_quiet (say_quiet q self _ _ h ht) (by simp)
    · refine T.bind (focus_field_quiet q self _ h (fun k hk => (ho.1 k hk).2.1)) ?_
      rintro r - ⟨h1, h2, h3⟩
      refine T.ok ⟨by simp, Quiet.runs ⟨by inv, h2, h3⟩⟩
  · exact nothing _ (by simp)
  · exact nothing _ (by simp)
  · exact kw _
  · exact kw _
  · -- Left
    refine T.bind (T.of (core.engine.focus.Engine.in_settings.sp _)) ?_
    intro b _ _
    cases b <;> simp only [Bool.false_eq_true, if_true, if_false]
    swap
    · exact ks
    cases onf <;> simp only [Bool.false_eq_true, if_true, if_false]
    · exact esc1 _ (by simp)
    · refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
      intro o _ _
      try dsimp only
      cases core.option.Option.is_some o <;> simp only [Bool.false_eq_true, if_true, if_false]
      · exact k0 _ (by simp)
      · exact kl
  · exact kf _
  · exact nothing _ (by simp)
  · exact nothing _ (by simp)
  · exact kp _
  · exact kp _
  · exact nothing _ (by simp)
  · exact nothing _ (by simp)
  · exact nothing _ (by simp)

theorem question_primary_fit (self : core.engine.Engine) :
    T False (core.engine.keys.Engine.question_primary self) (fun r => ∀ i, r = some i → ∃ c, self.view.commands.val[i.val]? = some c ∧ c.place = .Question) := by
  unfold core.engine.keys.Engine.question_primary core.engine.keys.Engine.question_primary_loop
  refine T.scan self.view.commands.val.length (vec_len_le _) ?_
  intro i
  unfold core.engine.keys.Engine.question_primary_loop.body
  sq_simp
  split
  swap
  · exact T.ok (by simp)
  rename_i hi
  have hi' := lt_vec hi
  split
  · exact T.ok ⟨hi', rfl⟩
  rename_i c hc
  split
  swap
  · exact T.ok ⟨hi', rfl⟩
  refine T.bind (T.of (core.view.Place.Insts.CoreCmpPartialEqPlace.eq.sp _ _)) ?_
  intro b _ hb
  split
  · refine T.ok ?_
    intro j hj; cases hj
    exact ⟨c, hc, hb.1 (by assumption)⟩
  · exact T.ok ⟨hi', rfl⟩

theorem core.engine.keys.Engine.submit.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.submit self) (Ran q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.submit
  refine T.bind (core.engine.command.Engine.refuse.sp q self h ht) ?_
  rintro ⟨b, s1⟩ - ⟨h1, h2, h3, h4⟩
  dsimp only at h1 h2 h3 h4
  simp only [uncurry_any]
  split
  · exact T.ok (Quiet.runs ⟨h1, h2, h3⟩)
  rw [h4 (by simp_all)]
  have k0 : Ran q (Fit0 self) self self := Ran.refl h ht
  refine T.bind (T.of (question_primary_fit _)) ?_
  intro o _ ho
  split
  · exact T.ok k0
  sq_simp
  split
  · exact T.ok k0
  rename_i c hc
  split
  · split
    · exact T.ok k0
    · exact T.mono (say_quiet q self _ _ h ht) (fun _ _ h => h.runs)
  · rename_i place _ hw
    obtain ⟨d, h5, h6⟩ := ho _ rfl
    have h7 : Inv q { self with edit := none, calm_until := core.num.U64.saturating_add self.now core.engine.CALM_MS } := by inv
    refine T.mono (run_command_ran q _ _ h7 (fun hn => ⟨(ht hn).1, rfl⟩)) ?_
    rintro r - ⟨h8, h9, h10⟩
    refine Ran.mono (K := RunAt self.view.commands.val _) ⟨h8, h9, h10⟩ ?_
    rintro id ⟨e, he, hi, hs⟩
    rw [h5] at he; cases he
    exact ⟨d, List.mem_of_getElem? h5, hi, hs, fun _ => h6⟩

theorem core.engine.keys.Engine.question_key.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.question_key self p) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.question_key
  have k0 : ∀ x : core.input.Handled, x ≠ .NotNow → T True (ok (x, self)) (Keyed q (Fit0 self) self) := fun x hx => T.ok ⟨hx, Ran.refl h ht⟩
  have kf := core.engine.keys.Engine.key_in_field.sp q self p true h ht
  have ks := keyed_ran (x := .Used) (core.engine.keys.Engine.submit.sp q self h ht) (by simp)
  have kd : T True (do
      let _ ← core.engine.keys.Engine.on_switch self
      let b := core.option.Option.is_some self.edit
      if b
      then core.engine.keys.Engine.key_in_field self p true
      else ok (core.input.Handled.Used, self)) (Keyed q (Fit0 self) self) := by
    refine T.bind (T.of (core.engine.keys.Engine.on_switch.sp _)) ?_
    intro o _ _
    try dsimp only
    split
    · exact kf
    · exact k0 _ (by simp)
  split
  · exact k0 _ (by simp)
  split
  all_goals (try exact kd)
  · refine T.bind (T.of (core.engine.keys.Engine.on_switch.sp _)) ?_
    intro o _ _
    try dsimp only
    split
    · split
      · exact kf
      · exact k0 _ (by simp)
    · split
      · exact keyed_ran (T.mono (core.engine.edit.Engine.flip.sp q self _ h ht) (fun _ _ h => h.runs1)) (by simp)
      · split
        · exact kf
        · exact k0 _ (by simp)
  · split
    · exact ks
    refine T.bind (T.of (core.engine.keys.Engine.on_switch.sp _)) ?_
    intro o _ _
    try dsimp only
    split
    · split
      · exact kf
      · exact k0 _ (by simp)
    split
    · exact ks
    · exact keyed_quiet (say_quiet q self _ _ h ht) (by simp)
  · refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
    rintro t - ⟨t1, t2⟩
    refine T.bind (core.engine.stack.Todo.push.sp _ _ t1) ?_
    rintro t' - ⟨t3, t4⟩
    refine T.bind (core.engine.Engine.tell.sp _ _) ?_
    rintro r - ⟨O, rfl, hO⟩
    refine T.ok ⟨by simp, Goes.runs0 (n := none) ⟨by inv, Or.inr ?_, fun hn => ⟨(ht hn).1, rfl⟩⟩⟩
    halt
  · refine T.bind (T.of (core.engine.focus.Engine.step.sp _ _)) ?_
    intro o _ _
    split
    · exact k0 _ (by simp)
    · have h2 : Inv q { self with edit := none } := by inv
      refine T.bind (enter_goes q _ _ h2 (fun hn => ⟨(ht hn).1, rfl⟩)) ?_
      rintro ⟨b, r⟩ - h1
      exact T.ok ⟨by simp, Quiet.runs h1⟩

theorem core.engine.keys.Engine.key_at_the_marker.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key_at_the_marker self p) (Keyed q (Fit0 self) self) := by
  unfold core.engine.keys.Engine.key_at_the_marker
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ hb
  split
  · exact core.engine.keys.Engine.question_key.sp q self p h ht
  rename_i hnb
  have hq : self.view.question = none := by cases hq : self.view.question <;> simp_all
  split
  · exact core.engine.keys.Engine.search_key.sp q self p hq h ht
  · exact core.engine.keys.Engine.browsing_key.sp q self p hq h ht
  · try dsimp only
    split
    · exact core.engine.keys.Engine.editing_key.sp q self p h ht
    · exact core.engine.keys.Engine.browsing_key.sp q self p hq h ht

/-! ## Eng15d -/

theorem core.engine.keys.Engine.is_second_enter.sp (self : core.engine.Engine) (p : core.input.Press) :
    T False (core.engine.keys.Engine.is_second_enter self p) (fun r => ∃ c, r.2 = { self with calm_until := c }) := by
  unfold core.engine.keys.Engine.is_second_enter
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split <;> exact T.ok trivial
  intro b _ _
  split
  · refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
    intro b _ _
    split
    · exact T.ok ⟨_, rfl⟩
    split
    · exact T.ok ⟨_, rfl⟩
    · exact T.ok ⟨_, rfl⟩
  · exact T.ok ⟨_, rfl⟩

/-- What the keys of the panel as a whole bring about. Only a function key opens the page before it is looked at. -/
def KeyedPanel (q : Prop) (p : core.input.Press) (self : core.engine.Engine) (r : Option core.input.Handled × core.engine.Engine) : Prop :=
  (r.1 = none → (p.alt = true → p.ctrl = true) ∧ Quiet q self r.2 ∧ (r.2 = self ∨ (Folds self r.2 ∧ ∃ n, p.key = core.input.Key.F n))) ∧
  ∀ h, r.1 = some h → h ≠ .NotNow ∧ Ran q (fun id => Fit0 self id ∧ ((∀ n, p.key ≠ core.input.Key.F n) → Fit self id)) self r.2

theorem core.engine.keys.Engine.key_of_the_panel.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key_of_the_panel self p) (KeyedPanel q p self) := by
  unfold core.engine.keys.Engine.key_of_the_panel
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split
    · exact T.ok trivial
    · refine T.bind (T.of (core.engine.focus.Engine.is_narrow.sp _)) ?_
      intro b _ _
      split
      · exact T.of (core.engine.keys.Engine.has_awake_tab.sp _)
      · exact T.ok trivial
  intro nt _ _
  refine T.bind (Q := fun r => ∀ n, r.1 = .F n → p.key = .F n) ?_ ?_
  · split <;> exact T.ok (by simp_all)
  have used : ∀ {m : Result core.engine.Engine}, T True m (Quiet q self) → T True (Std.bind m (fun s => ok (some core.input.Handled.Used, s))) (KeyedPanel q p self) := by
    intro m hm
    refine T.bind hm ?_
    rintro r - h1
    refine T.ok ⟨by simp, ?_⟩
    intro hh hs; cases hs
    exact ⟨by simp, h1.runs⟩
  have rest : ∀ k, (∀ n, k = core.input.Key.F n → p.key = core.input.Key.F n) → T True (do
      let self1 ←
        if nt
        then
          match k with
          | core.input.Key.Char _ => ok self
          | core.input.Key.Enter => ok self
          | core.input.Key.Escape => ok self
          | core.input.Key.Tab => ok self
          | core.input.Key.Backspace => ok self
          | core.input.Key.Delete => ok self
          | core.input.Key.Up => ok self
          | core.input.Key.Down => ok self
          | core.input.Key.Left => ok self
          | core.input.Key.Right => ok self
          | core.input.Key.Home => ok self
          | core.input.Key.End => ok self
          | core.input.Key.PageUp => ok self
          | core.input.Key.PageDown => ok self
          | core.input.Key.F n =>
            do
            let b2 ←
              core.engine.command.Engine.folded_tab self (core.view.Chord.F n)
            if b2
            then core.engine.draw.Engine.fold self false
            else ok self
          | core.input.Key.Modifier => ok self
          | core.input.Key.Other => ok self
        else ok self
      if p.alt
      then
        if p.ctrl
        then ok (none, self1)
        else
          let self2 ← core.engine.keys.Engine.alt_key self1 k
          ok (some core.input.Handled.Used, self2)
      else ok (none, self1)) (KeyedPanel q p self) := by
    intro k hk
    refine T.bind (Q := fun r => Quiet q self r ∧ (r = self ∨ (Folds self r ∧ ∃ n, p.key = core.input.Key.F n))) ?_ ?_
    · have k0 : Quiet q self self ∧ (self = self ∨ (Folds self self ∧ ∃ n, p.key = core.input.Key.F n)) := ⟨Quiet.refl h ht, Or.inl rfl⟩
      split
      · split
        all_goals (try exact T.ok k0)
        refine T.bind (T.of (core.engine.command.Engine.folded_tab.sp _ _)) ?_
        intro b2 _ _
        split
        · refine T.mono (T.of (fold_folds q self _ h ht)) ?_
          rintro r - ⟨h1, h2⟩
          exact ⟨h1, Or.inr ⟨h2, _, hk _ rfl⟩⟩
        · exact T.ok k0
      · exact T.ok k0
    rintro s1 - ⟨h1, h2⟩
    have none' : (p.alt = true → p.ctrl = true) → KeyedPanel q p self (none, s1) := fun h => ⟨fun _ => ⟨h, h1, h2⟩, by simp⟩
    split
    · split
      · exact T.ok (none' (by simp_all))
      · refine T.bind (core.engine.keys.Engine.alt_key.sp q s1 k h1.1 h1.2.2) ?_
        rintro r - h3
        refine T.ok ⟨by simp, ?_⟩
        intro hh hs; cases hs
        refine ⟨by simp, ?_⟩
        rcases h2 with rfl | ⟨⟨b, o, h2⟩, n, hn⟩
        · exact h3.mono (fun _ h => ⟨h.fit0, fun _ => h⟩)
        · subst h2
          exact Ran.mono (K := Fit _) h3 (fun _ h => ⟨h.fit0, fun h => absurd hn (h n)⟩)
    · exact T.ok (none' (by simp_all))
  rintro ⟨k, b1⟩ - hk
  dsimp only at hk
  simp only [uncurry_any]
  split
  · split
    · split
      · exact used (core.engine.keys.Engine.open_page_on_tab.sp q self h ht)
      split
      · refine T.ok ⟨by simp, ?_⟩
        intro hh hs; cases hs
        exact ⟨by simp, Ran.refl h ht⟩
      · refine T.bind (core.engine.command.Engine.next_tab.sp q self _ h ht) ?_
        rintro r - h1
        refine T.ok ⟨by simp, ?_⟩
        intro hh hs; cases hs
        exact ⟨by simp, h1.runs0⟩
    · rename_i hc
      have hr := rest k hk
      simp only [if_neg hc] at hr
      exact hr
  · exact rest k hk

/-- What a key press leads to, and which command it may run. -/
def KeyMay (self : core.engine.Engine) (p : core.input.Press) (id : core.ids.CommandId) : Prop :=
  Fit0 self id ∧ ((p.alt = true ∨ p.ctrl = true) → (∃ c, p.key = .Char c) → Fit self id)

theorem Ran.after {q K} {a b c : core.engine.Engine} (h1 : Quiet q a b) (h2 : Ran q K b c) : Ran q K a c := by
  obtain ⟨h3, h4, h5⟩ := h2
  refine ⟨h3, ?_, h5⟩
  have hf := h1.2.1.frame.fields trivial
  rcases h4 with h4 | h4
  · exact Or.inl (h1.2.1.any.wide.trans_any (h4.mono id id (fun _ h => h) (fun _ h => h.save hf)))
  · exact Or.inr (HaltOf.after h1.2.1.any.wide (h4.mono id id (fun _ h => h.save hf)))

theorem core.engine.keys.Engine.key.sp (q : Prop) (self : core.engine.Engine) (p : core.input.Press) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.keys.Engine.key self p) (Keyed q (KeyMay self p) self) := by
  unfold core.engine.keys.Engine.key
  refine T.bind (Q := fun r => r.1 = p.key) ?_ ?_
  · split <;> exact T.ok (by simp_all)
  rintro ⟨k, b⟩ - hk
  dsimp only at hk
  subst hk
  simp only [uncurry_any]
  split
  · exact T.ok ⟨by simp, Ran.refl h ht⟩
  refine T.bind (T.of (core.engine.keys.Engine.is_second_enter.sp _ _)) ?_
  rintro ⟨b1, s1⟩ - ⟨c, hs⟩
  dsimp only at hs
  subst hs
  have h1 : Quiet q self { self with pointed := none, alt_since := none, calm_until := c } := ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  try simp only [uncurry_any]
  split
  · exact T.ok ⟨by simp, h1.runs⟩
  -- Which command may run is the same question as before.
  have back : ∀ {r}, Keyed q (KeyMay { self with pointed := none, alt_since := none, calm_until := c } p) { self with pointed := none, alt_since := none, calm_until := c } r → Keyed q (KeyMay self p) self r :=
    fun h => ⟨h.1, Ran.after h1 h.2⟩
  refine T.mono (Q := Keyed q (KeyMay { self with pointed := none, alt_since := none, calm_until := c } p) { self with pointed := none, alt_since := none, calm_until := c }) ?_ (fun _ _ h => back h)
  generalize hs : ({ self with pointed := none, alt_since := none, calm_until := c } : core.engine.Engine) = s at h1 ⊢
  clear back hs h ht
  obtain ⟨h, -, ht⟩ := h1
  have nx : ∀ P : core.input.Press, P = p → T True (core.engine.keys.Engine.key_of_the_panel s P) (KeyedPanel q p s) := by
    rintro P rfl; exact core.engine.keys.Engine.key_of_the_panel.sp q s P h ht
  refine T.bind (nx _ rfl) ?_
  rintro ⟨o, s2⟩ - ⟨h2, h3⟩
  dsimp only at h2 h3
  try simp only [uncurry_any]
  split
  swap
  · rename_i hd
    obtain ⟨h4, h5⟩ := h3 hd rfl
    refine T.ok ⟨h4, h5.mono ?_⟩
    rintro id ⟨h6, h7⟩
    exact ⟨h6, fun _ ⟨c, hc⟩ => h7 (by intro n; rw [hc]; simp)⟩
  obtain ⟨halt, h4, h5⟩ := h2 rfl
  clear h2 h3
  -- What the other keys may run, seen from before the page was opened.
  have fit : ∀ {id}, Fit s2 id → KeyMay s p id := by
    intro id h6
    rcases h5 with rfl | ⟨⟨b, o, h5⟩, n, hn⟩
    · exact ⟨h6.fit0, fun _ _ => h6⟩
    · subst h5
      exact ⟨h6.fit0, fun _ ⟨c, hc⟩ => by rw [hn] at hc; cases hc⟩
  have fit0 : ∀ {id}, Fit0 s2 id → Fit0 s id := by
    intro id h6
    rcases h5 with rfl | ⟨⟨b, o, h5⟩, n, hn⟩
    · exact h6
    · subst h5; exact h6
  refine T.bind (core.engine.keys.Engine.key_of_the_log.sp q s2 _ h4.1 h4.2.2) ?_
  rintro ⟨o1, s3⟩ - ⟨h6, h7⟩
  dsimp only at h6 h7
  try simp only [uncurry_any]
  split
  swap
  · rename_i hd
    obtain ⟨h8, h9⟩ := h7 hd rfl
    exact T.ok ⟨h8, Ran.after h4 (h9.mono (fun _ => fit))⟩
  rw [h6 rfl]
  clear h6 h7
  refine T.bind (T.mono (core.engine.keys.Engine.key_of_a_command.sp q s2 _ h4.1 h4.2.2) (Q := KeyedIf q (Fit s2) s2)
    (P := fun r => KeyedIf q (Fit s2) s2 r ∧ (r.1 = none → p.ctrl = true → ∀ c, p.key ≠ .Char c)) ?_) ?_
  · intro r hr h
    refine ⟨h, ?_⟩
    intro hn hc c hk
    have : T True (core.engine.keys.Engine.key_of_a_command s2 { p with key := p.key }) (fun r => r.1 ≠ none) := by
      unfold core.engine.keys.Engine.key_of_a_command core.engine.keys.Engine.function_key
      dsimp only
      rw [hk]
      dsimp only
      rw [bind_ok', hc]
      simp only [if_true]
      refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro i _ _
      refine T.bind (core.engine.keys.Engine.ctrl_key.sp q s2 i h4.1 h4.2.2) ?_
      rintro ⟨hd, r⟩ - h1
      exact T.ok (by simp)
    exact this.get hr hn
  rintro ⟨o2, s4⟩ - ⟨⟨h6, h7⟩, h8⟩
  dsimp only at h6 h7 h8
  try simp only [uncurry_any]
  split
  swap
  · rename_i hd
    obtain ⟨h8, h9⟩ := h7 hd rfl
    exact T.ok ⟨h8, Ran.after h4 (h9.mono (fun _ => fit))⟩
  rw [h6 rfl]
  refine T.mono (core.engine.keys.Engine.key_at_the_marker.sp q s2 _ h4.1 h4.2.2) ?_
  rintro r - ⟨h9, h10⟩
  refine ⟨h9, Ran.after h4 (h10.mono ?_)⟩
  intro id h11
  refine ⟨fit0 h11, ?_⟩
  rintro hac ⟨c, hc⟩
  have : p.ctrl = true := by rcases hac with h | h; exacts [halt h, h]
  exact absurd hc (h8 rfl this c)

/-! ## Eng16a -/

/-- What an entry of the list leads to, but for time passing. -/
def Leads (q : Prop) (n : Nat) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Did True True (some n) (May NoCommand NoSave) self r ∧ Loose r
theorem Quiet.leads {q n} {a b : core.engine.Engine} (h : Quiet q a b) : Leads q n a b :=
  ⟨h.1, Or.inl (h.2.1.mono id id (fun x hx => by simp [Within] at *; omega) (fun _ h => h)), Or.inl h.2.2⟩
theorem Goes.leads {q m n} {a b : core.engine.Engine} (h : Goes q (some m) (May NoCommand NoSave) a b) (hn : m ≤ n) : Leads q n a b := by
  refine ⟨h.1, ?_, Or.inl h.2.2⟩
  rcases h.2.1 with h | h
  · exact Or.inl (h.mono id id (fun x hx => by simp [Within] at *; omega) (fun _ h => h))
  · exact Or.inr h
theorem Leads.after {q n} {a b c : core.engine.Engine} (h1 : Quiet q a b) (h2 : Leads q n b c) : Leads q n a c := by
  refine ⟨h2.1, ?_, h2.2.2⟩
  rcases h2.2.1 with h | h
  · exact Or.inl (h1.2.1.trans h (by simp [Within]))
  · exact Or.inr (HaltOf.after h1.2.1 h)
theorem say_left_quiet (q : Prop) (self : core.engine.Engine) (l : core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.say_left self l) (Quiet q self) := by
  unfold core.engine.search.Engine.say_left
  refine T.bind (say_quiet q self _ _ h ht) ?_
  rintro r - ⟨h1, h2, h3⟩
  exact T.ok ⟨by inv, h2, h3⟩
theorem focus_field_q (q : Prop) (self : core.engine.Engine) (o : Option Std.Usize) (h : Inv q self) (ho : ∀ k, o = some k → k.val < self.view.fields.val.length) :
    T True (core.engine.focus.Engine.focus_field self o) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_field.sp _ _)) ?_
  rintro r - rfl
  refine ⟨{ h with fieldIn := ho, editOk := fun h => absurd rfl h, searchOk := by intro h; cases h }, CalmOf.refl _ _ _ _ _, fun h => absurd rfl h⟩
theorem focus_search_q (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self ∨ self.focus = .Search) :
    T True (core.engine.focus.Engine.focus_search self) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_search.sp _)) ?_
  rintro r - (⟨h1, rfl⟩ | ⟨h1, c, rfl⟩)
  · refine Quiet.refl h ?_
    rcases ht with ht | ht
    · exact ht
    · exact absurd (h.searchOk ht) h1
  · exact ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
theorem focus_search_at_q (q : Prop) (self : core.engine.Engine) (c : core.text.Selection) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.focus.Engine.focus_search_at self c) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_search_at.sp _ _)) ?_
  rintro r - (⟨h1, c, rfl⟩ | ⟨h1, c, rfl⟩)
  · exact ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  · exact ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
theorem focus_list_q (q : Prop) (self : core.engine.Engine) (h : Inv q self) :
    T True (core.engine.focus.Engine.focus_list self) (Quiet q self) := by
  refine T.mono (T.of (core.engine.focus.Engine.focus_list.sp _)) ?_
  rintro r - rfl
  exact ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
theorem focus_there_q (q : Prop) (self : core.engine.Engine) (id : core.ids.FieldId) (h : Inv q self) (ht : Tidy self) :
    T True (do
        let o ← core.view.View.any_field self.view id
        match o with
        | none => ok self
        | some _ => core.engine.focus.Engine.focus_field self o) (Quiet q self) := by
  refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
  intro o _ ho
  split
  · exact T.ok (Quiet.refl h ht)
  · refine focus_field_q q self _ h ?_
    intro k hk
    obtain ⟨x, hx, -⟩ := ho k hk
    exact lt_got hx

theorem core.engine.settings.Engine.log_left.sp (q : Prop) (self : core.engine.Engine) (b : Option core.memory.BehindLog) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.settings.Engine.log_left self b) (Quiet q self) := by
  unfold core.engine.settings.Engine.log_left
  split
  · exact T.ok (Quiet.refl h ht)
  split
  · split
    · exact T.ok (Quiet.refl h ht)
    · exact focus_there_q q self _ h ht
  · refine T.bind (core.engine.edit.Engine.resume.sp q self _ h ht) ?_
    rintro ⟨b1, s1⟩ - h1
    replace h1 : Quiet q self s1 := h1
    simp only [uncurry_any]
    split
    · exact T.ok h1
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b2 _ _
    refine T.bind (Q := Quiet q self) ?_ ?_
    · split
      · exact T.mono (tell_quiet q s1 _ h1.1 h1.2.2 (fun h => h) trivial) (fun _ _ h => h1.trans h)
      · exact T.ok h1
    rintro s2 - h2
    split
    · exact T.ok h2
    · exact T.mono (focus_there_q q s2 _ h2.1 h2.2.2) (fun _ _ h => h2.trans h)

theorem core.engine.settings.Engine.settings_left.sp (q : Prop) (self : core.engine.Engine) (l : Option core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.settings.Engine.settings_left self l) (Quiet q self) := by
  unfold core.engine.settings.Engine.settings_left
  simp only [uncurry_any]
  generalize (core.option.Option.take self.memory.settings.open).1 = op
  generalize (core.option.Option.take self.memory.settings.open).2 = o
  generalize (core.option.Option.take self.memory.settings.caret).1 = car
  generalize (core.option.Option.take self.memory.settings.caret).2 = o1
  have k0 : ∀ m : core.memory.BehindSettings, Quiet q self { self with memory := { self.memory with settings := m } } := fun m => ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  intro shut _ _
  refine T.bind (Q := fun p => Quiet q self p.1) ?_ ?_
  · split
    · exact T.ok (k0 _)
    split
    · exact T.ok (k0 _)
    · refine T.bind (core.engine.edit.Engine.resume.sp q _ _ (k0 _).1 (k0 _).2.2) ?_
      rintro ⟨b1, s1⟩ - h1
      exact T.ok ((k0 _).trans h1)
  rintro ⟨s1, res⟩ - h1
  dsimp only at h1
  refine T.bind (Q := Quiet q self) ?_ ?_
  · split
    · exact T.ok h1
    split
    · exact T.ok h1
    split
    · refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
      intro b _ _
      split
      · split
        · exact T.mono (focus_search_q q s1 h1.1 (Or.inl h1.2.2)) (fun _ _ h => h1.trans h)
        · exact T.mono (focus_search_at_q q s1 _ h1.1 h1.2.2) (fun _ _ h => h1.trans h)
      · exact T.ok h1
    · exact T.ok h1
    · split
      · exact T.ok h1
      split
      · exact T.ok h1
      refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
      intro o3 _ ho
      split
      · exact T.ok h1
      refine T.bind (T.of (core.engine.focus.Engine.field_seen.sp _ _)) ?_
      intro b _ _
      split
      · refine T.mono (focus_field_q q s1 _ h1.1 ?_) (fun _ _ h => h1.trans h)
        intro k hk
        obtain ⟨x, hx, -⟩ := ho k hk
        exact lt_got hx
      · exact T.ok h1
  rintro s2 - h2
  have left : T True (match l with
      | none => ok s2
      | some l => core.engine.search.Engine.say_left s2 l) (Quiet q self) := by
    split
    · exact T.ok h2
    · exact T.mono (say_left_quiet q s2 _ h2.1 h2.2.2) (fun _ _ h => h2.trans h)
  split
  · exact left
  try dsimp only
  split
  · refine T.bind (say_quiet q s2 _ _ h2.1 h2.2.2) ?_
    rintro s3 - h3
    replace h3 := h2.trans h3
    refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b2 _ _
    split
    · obtain ⟨h4, h5, h6⟩ := h3
      exact T.ok ⟨by inv, h5, h6⟩
    · exact T.ok h3
  · exact left

theorem core.engine.search.Engine.search_again.sp (q : Prop) (self : core.engine.Engine) (had : Bool) (h : Inv q self) (ht : Tidy self ∨ self.focus = .Search) :
    T True (core.engine.search.Engine.search_again self had) (Leads q 1 self) := by
  unfold core.engine.search.Engine.search_again
  refine T.bind (T.of (core.engine.focus.Engine.mark_search.sp _)) ?_
  rintro s1 - ⟨f, c, rfl, h1, h2⟩
  have h3 : Inv q { self with focus := f, search_chosen := c } := by
    refine { h with searchOk := ?_ }
    intro hf
    cases hq : self.view.question with
    | none => rfl
    | some x => rw [h2 (by rw [hq]; simp)] at hf; rw [← hq]; exact h.searchOk hf
  have h4 : TidyOf f self.field self.edit ∨ f = .Search := by
    cases hq : self.view.question with
    | none => exact Or.inr (h1 hq)
    | some x => rw [h2 (by rw [hq]; simp)]; exact ht
  split
  · refine T.mono (core.engine.search.Engine.search_now.sp q _ h3 h4) ?_
    rintro r - ⟨h5, h6, h7, h8⟩
    exact ⟨h5, h6, h8⟩
  · refine T.mono (core.engine.search.Engine.leave_for_search.sp q _ h3) ?_
    rintro r - ⟨h5, h6, h7, h8, h9⟩
    refine Quiet.leads ⟨h5, h6, ?_⟩
    by_cases hf : f = .Search
    · exact fun _ => h8 hf
    · rw [h9 hf]
      rcases h4 with h4 | h4
      · exact h4
      · exact absurd h4 hf

theorem core.engine.search.Engine.row_done.sp (q : Prop) (self : core.engine.Engine) (f : core.engine.Focus) (l : Option core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.row_done self f l) (Quiet q self) := by
  unfold core.engine.search.Engine.row_done
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b _ _
  refine T.bind (Q := Quiet q self) ?_ ?_
  · split
    · have k1 : Quiet q self { self with edit := none } := ⟨by inv, CalmOf.refl _ _ _ _ _, fun hn => ⟨(ht hn).1, rfl⟩⟩
      exact T.mono (focus_search_q q _ k1.1 (Or.inl k1.2.2)) (fun _ _ h => k1.trans h)
    · exact focus_list_q q self h
  rintro s1 - h1
  split
  · exact T.ok h1
  · exact T.mono (say_left_quiet q s1 _ h1.1 h1.2.2) (fun _ _ h => h1.trans h)

theorem core.engine.search.Engine.row_drawn.sp (q : Prop) (self : core.engine.Engine) (row : core.ids.RowId) (f : core.engine.Focus) (l : Option core.say.Left) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.row_drawn self row f l) (Quiet q self) := by
  unfold core.engine.search.Engine.row_drawn
  refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
  intro o _ ho
  try dsimp only
  refine T.bind (Q := fun o1 => ∀ r, o1 = some r → ∃ x ∈ self.view.rows.val, x.id = r) ?_ ?_
  · split
    · rename_i hs
      refine T.ok ?_
      intro r hr; cases hr
      cases o with
      | none => simp [core.option.Option.is_some] at hs
      | some k => obtain ⟨x, h1, h2⟩ := ho k rfl; exact ⟨x, List.mem_of_getElem? h1, h2⟩
    · refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
      intro o2 _ _
      exact T.of (core.engine.focus.Engine.row_id.sp _ _)
  intro o1 _ h1
  exact core.engine.search.Engine.row_done.sp q _ f l { h with rowIn := h1 } ht

theorem core.engine.search.Engine.row_told.sp (q : Prop) (self : core.engine.Engine) (row : core.ids.RowId) (to' : Option core.ids.StateId) (f : core.engine.Focus) (l : Option core.say.Left)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.row_told self row to' f l) (Leads q 1 self) := by
  unfold core.engine.search.Engine.row_told
  split
  · exact T.mono (core.engine.search.Engine.row_done.sp q self f l h ht) (fun _ _ h => h.leads)
  · refine T.bind (core.engine.stack.Todo.push.sp _ _ h.todoOk) ?_
    rintro t - ⟨h4, h5⟩
    have h6 : Calm True True (some 1) (May NoCommand NoSave) self { self with todo := t } :=
      ⟨FrameOf.refl _ _ _, ⟨[], by simp, by simp⟩, ⟨[_], [], h5, rfl, by simp [Within, cost, weight], nu_cons rfl nu_nil, nu_nil⟩⟩
    refine T.mono (core.engine.draw.Engine.show.sp q _ _ (by inv)) ?_
    rintro r - ⟨h7, h8⟩
    rcases h8 with rfl | ⟨t', O', rfl, -, h8⟩
    · exact ⟨h7, Or.inl h6, Or.inl ht⟩
    · exact ⟨h7, Or.inr (HaltOf.after h6.any (h8.mono id id (fun _ h => h))), Or.inl ht⟩

theorem core.engine.search.Engine.reselect.sp (q : Prop) (self : core.engine.Engine) (f : core.engine.Focus) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.reselect self f) (Leads q 0 self) := by
  unfold core.engine.search.Engine.reselect
  have k0 := Quiet.refl h ht
  refine T.bind (T.of (core.engine.focus.Engine.selected_hidden.sp _)) ?_
  intro b _ _
  split
  swap
  · exact T.ok k0.leads
  refine T.bind (T.of (core.engine.focus.Engine.first_row.sp _)) ?_
  intro o _ _
  refine T.bind (T.of (core.engine.focus.Engine.row_id.sp _ _)) ?_
  intro o1 _ _
  split
  · exact T.ok k0.leads
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b1 _ _
  refine T.bind (Q := fun _ => True) ?_ ?_
  · split <;> exact T.ok trivial
  intro to1 _ _
  simp only [uncurry_any]
  have k1 : ∀ o, Quiet q self { self with just_left := o } := fun o => ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  refine T.bind (Q := Quiet q self) ?_ ?_
  · split
    · exact T.ok (k1 _)
    · exact T.mono (tell_quiet q _ _ (k1 _).1 ht (fun h => h) trivial) (fun _ _ h => (k1 _).trans h)
  rintro s1 - h1
  refine T.mono (core.engine.search.Engine.pick_row.sp q s1 _ _ h1.1) ?_
  rintro r - ⟨h2, rfl | ⟨h3, h4, h5, h6⟩⟩
  · exact h1.leads
  · refine Leads.after h1 ⟨h2, Or.inr h3, Or.inl ?_⟩
    intro hn; rw [h5] at hn; exact ⟨h6.trans (h1.2.2 hn).1, h4⟩

/-! ## Eng8b -/

theorem SameRows.set {l : List core.find.Row} {k : Nat} {x y : core.find.Row} (h : l[k]? = some x) (hy : y.id = x.id) :
    SameRows l (l.set k y) := by
  have := same_ids (l := l) (m := l.set k y) (fun j => by
    rw [List.getElem?_set]
    split
    · rename_i hj; subst hj
      rw [h]; simp [lt_got h, hy]
    · rfl)
  exact this

theorem core.engine.act.Engine.follow_row.sp (q : Prop) (self : core.engine.Engine) (new : core.find.Row) (h : Inv q self) :
    T True (core.engine.act.Engine.follow_row self new) (fun r => ∃ R, r.1 = { self with view := { self.view with rows := R } } ∧
      SameRows self.view.rows.val R.val) := by
  unfold core.engine.act.Engine.follow_row
  refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
  intro o _ ho
  cases o with
  | none => exact T.ok ⟨_, rfl, SameRows.refl _⟩
  | some place =>
    obtain ⟨x, hx, hid⟩ := ho place rfl
    sq_simp
    rw [hx]
    refine T.ok ⟨_, rfl, ?_⟩
    simp only [vec_mk_val, slice_set_some, vec_slice_val]
    exact SameRows.set hx hid.symm

theorem core.engine.act.Engine.follow_field.sp (q : Prop) (self : core.engine.Engine) (place : Std.Usize) (new : core.field.Field)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.act.Engine.follow_field self place new) (fun r => ∃ F, r.1 = { self with view := { self.view with fields := F } } ∧
      Inv q r.1) := by
  unfold core.engine.act.Engine.follow_field
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b _ hb
  refine T.bind (Q := fun m => m = false → self.edit ≠ none → self.field ≠ some place) ?_ ?_
  · eng
    · intro h1 h2 h3; simp_all
    · intro _ he
      have : self.focus = .Field := by
        by_cases hf : self.focus = .Field
        · exact hf
        · exact absurd (ht hf).2 he
      simp_all
  intro marked _ hm
  refine T.bind (T.of (core.engine.focus.Engine.owner.sp _)) ?_
  intro o _ _
  refine T.bind (T.of (core.memory.Memory.value.sp _ _ _)) ?_
  intro o1 _ _
  dsimp only
  split
  · exact T.ok ⟨_, rfl, h⟩
  split
  · exact T.ok ⟨_, rfl, h⟩
  replace hm := hm (by simp_all)
  sq_simp
  cases hf : self.view.fields.val[place.val]? with
  | none =>
    eng
    exact ⟨_, rfl, by inv⟩
  | some f =>
    refine T.bind (T.of (core.field.Control.held.sp _)) ?_
    intro held _ _
    (try sq_simp)
    refine T.bind (T.of (core.field.Control.hold.sp _ _)) ?_
    intro c _ hc
    refine T.ok ⟨_, rfl, ?_⟩
    have hset : ∀ g : core.field.Field, (alloc.vec.Vec.mk (self.view.fields.slice.set_opt place (some g))).val = self.view.fields.val.set place.val g := by
      intro g; simp only [vec_mk_val, slice_set_some, vec_slice_val]
    refine { h with fieldIn := ?_, editOk := ?_, waitsOk := ?_ }
    · intro k hk
      have := h.fieldIn k hk
      dsimp only
      rw [hset, List.length_set]
      exact this
    · intro he
      obtain ⟨k, g, h1, h2, h3⟩ := h.editOk he
      refine ⟨k, g, h1, ?_, h3⟩
      dsimp only
      rw [hset, List.getElem?_set_ne, h2]
      intro hh
      exact hm he (h1.trans (congrArg some (by scalar_tac)))
    · intro hq g hg hw
      dsimp only at hg
      rw [hset] at hg
      rcases List.mem_or_eq_of_mem_set hg with hg | rfl
      · exact h.waitsOk hq g hg hw
      · exact h.waitsOk hq f (List.mem_of_getElem? hf) hw

theorem core.engine.act.Engine.follow_command.sp (self : core.engine.Engine) (new : core.view.Command) (bar : Bool) :
    T False (core.engine.act.Engine.follow_command self new bar) (fun r => ∃ C, r = { self with view := { self.view with commands := C } }) := by
  unfold core.engine.act.Engine.follow_command
  refine T.bind (Q := fun _ => True) ?_ ?_
  · eng
    all_goals trivial
  rintro ⟨p, fo⟩ - -
  simp only [uncurry_any]
  eng
  all_goals exact ⟨_, rfl⟩

theorem core.engine.act.Engine.follow_rows.sp (q : Prop) (self : core.engine.Engine) (new : alloc.vec.Vec core.find.Row) (h : Inv q self) :
    T True (core.engine.act.Engine.follow_rows self new) (fun r => ∃ R, r = { self with view := { self.view with rows := R } } ∧
      Inv q r) := by
  unfold core.engine.act.Engine.follow_rows core.engine.act.Engine.follow_rows_loop
  refine T.loop (fun x => Usize.max - x.2.2.val) (fun x => ∃ R, x.1 = { self with view := { self.view with rows := R } } ∧
      Inv q x.1) _ ⟨_, rfl, h⟩ ?_
  rintro ⟨s1, n1, i⟩ ⟨R, hR, hi⟩
  dsimp only at hR hi
  subst hR
  dsimp only
  unfold core.engine.act.Engine.follow_rows_loop.body
  dsimp only
  split
  swap
  · exact T.ok ⟨_, rfl, hi⟩
  have hlt : i.val < Usize.max := by have := vec_len_le n1; scalar_tac
  sq_simp
  refine T.bind (Q := fun r : core.engine.Engine × alloc.vec.Vec core.find.Row => ∃ R, r.1 = { self with view := { self.view with rows := R } } ∧ Inv q r.1) ?_ ?_
  · split
    · exact T.ok ⟨_, rfl, hi⟩
    · refine T.bind (core.engine.act.Engine.follow_row.sp q _ _ hi) ?_
      rintro ⟨r1, r2⟩ - ⟨R', h1, h2⟩
      dsimp only at h1; subst h1
      exact T.ok ⟨_, rfl, by inv⟩
  rintro ⟨r1, r2⟩ - ⟨R', h1, h2⟩
  dsimp only at h1 h2; subst h1
  sq_simp
  refine T.ok ⟨⟨_, rfl, h2⟩, ?_⟩
  dsimp only
  have := usize_add_one i
  omega

theorem core.engine.act.Engine.follow_fields.sp (q : Prop) (self : core.engine.Engine) (new : alloc.vec.Vec core.field.Field)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.act.Engine.follow_fields self new) (fun r => ∃ R, r = { self with view := { self.view with fields := R } } ∧
      Inv q r) := by
  unfold core.engine.act.Engine.follow_fields core.engine.act.Engine.follow_fields_loop
  refine T.loop (fun x => Usize.max - x.2.2.val) (fun x => ∃ R, x.1 = { self with view := { self.view with fields := R } } ∧
      Inv q x.1) _ ⟨_, rfl, h⟩ ?_
  rintro ⟨s1, n1, i⟩ ⟨R, hR, hi⟩
  dsimp only at hR hi
  subst hR
  dsimp only
  unfold core.engine.act.Engine.follow_fields_loop.body
  dsimp only
  split
  swap
  · exact T.ok ⟨_, rfl, hi⟩
  have hlt : i.val < Usize.max := by have := vec_len_le n1; scalar_tac
  sq_simp
  refine T.bind (Q := fun r : core.engine.Engine × alloc.vec.Vec core.field.Field => ∃ R, r.1 = { self with view := { self.view with fields := R } } ∧ Inv q r.1) ?_ ?_
  · split
    · exact T.ok ⟨_, rfl, hi⟩
    · refine T.bind (Q := fun _ => True) ?_ ?_
      · eng
        all_goals trivial
      intro b _ _
      split
      · refine T.bind (T.of (core.view.View.field_place.sp _ _ _)) ?_
        intro o1 _ _
        split
        · exact T.ok ⟨_, rfl, hi⟩
        · refine T.bind (core.engine.act.Engine.follow_field.sp q _ _ _ hi ht) ?_
          rintro ⟨r1, r2⟩ - ⟨R', h1, h2⟩
          dsimp only at h1 h2; subst h1
          exact T.ok ⟨_, rfl, h2⟩
      · exact T.ok ⟨_, rfl, hi⟩
  rintro ⟨r1, r2⟩ - ⟨R', h1, h2⟩
  dsimp only at h1 h2; subst h1
  sq_simp
  refine T.ok ⟨⟨_, rfl, h2⟩, ?_⟩
  dsimp only
  have := usize_add_one i
  omega

theorem core.engine.act.Engine.follow_commands.sp (self : core.engine.Engine) (new : Slice core.view.Command) (bar : Bool) :
    T False (core.engine.act.Engine.follow_commands self new bar) (fun r => ∃ C, r = { self with view := { self.view with commands := C } }) := by
  unfold core.engine.act.Engine.follow_commands core.engine.act.Engine.follow_commands_loop
  refine T.scan2 new.val.length (slice_len_le _) (fun x => ∃ R, x = { self with view := { self.view with commands := R } }) ⟨_, rfl⟩ ?_
  rintro s1 i ⟨R, rfl⟩
  dsimp only
  unfold core.engine.act.Engine.follow_commands_loop.body
  dsimp only
  split
  swap
  · exact T.ok ⟨_, rfl⟩
  sq_simp
  refine T.bind (Q := fun r : core.engine.Engine => ∃ R, r = { self with view := { self.view with commands := R } }) ?_ ?_
  · eng
    all_goals exact ⟨_, rfl⟩
  rintro _ - ⟨R', rfl⟩
  sq_simp
  exact T.ok ⟨⟨_, rfl⟩, lt_sl (by assumption), rfl⟩

theorem core.engine.act.Engine.follow.sp (q : Prop) (self : core.engine.Engine) (new : core.view.View) (bar : Bool)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.act.Engine.follow self new bar) (fun r => ∃ R F C b, r = { self with view := { self.view with rows := R, fields := F, commands := C, bar := b } } ∧
      Inv q r) := by
  unfold core.engine.act.Engine.follow
  refine T.bind (core.engine.act.Engine.follow_rows.sp q self _ h) ?_
  rintro _ - ⟨R, rfl, h1⟩
  refine T.bind (core.engine.act.Engine.follow_fields.sp q _ _ h1 ht) ?_
  rintro _ - ⟨F, rfl, h2⟩
  refine T.bind (T.of (core.engine.act.Engine.follow_commands.sp _ _ _)) ?_
  rintro _ - ⟨C, rfl⟩
  split
  · exact T.ok ⟨_, _, _, _, rfl, by inv⟩
  · exact T.ok ⟨_, _, _, _, rfl, by inv⟩

theorem core.engine.act.Engine.new_rows.sp (q : Prop) (self : core.engine.Engine) (rows : alloc.vec.Vec core.find.Row) (h : Inv q self) :
    T True (core.engine.act.Engine.new_rows self rows) (fun r => Inv q r ∧
      Calm False True (some 2) (May NoCommand NoSave) self r ∧ r.focus = self.focus ∧ r.field = self.field ∧ r.edit = self.edit ∧ r.view.search = self.view.search ∧ r.view.question = self.view.question) := by
  unfold core.engine.act.Engine.new_rows
  sq_simp
  refine T.bind (T.of (core.find.show_all.sp _)) ?_
  intro s1 _ _
  refine T.bind (Q := fun p => p.1.slice = s1 ∧ ∀ r, p.2 = some r → ∃ x ∈ s1.val, x.id = r) ?_ ?_
  · split
    · exact T.ok ⟨rfl, by simp⟩
    · refine T.bind (T.of (core.view.View.row_place.sp _ _)) ?_
      intro o1 _ ho
      refine T.bind (Q := fun p => ∀ r, p = some r → ∃ x ∈ s1.val, x.id = r) ?_ ?_
      · split
        · exact T.ok (by simp)
        · refine T.ok ?_
          intro r hr
          rename_i id1 hs _ hn
          rw [hs] at hr; cases hr
          cases o1 with
          | none => simp [core.option.Option.is_none] at hn
          | some k =>
            obtain ⟨x, h1, h2⟩ := ho k rfl
            exact ⟨x, List.mem_of_getElem? h1, h2⟩
      intro o2 _ h2
      exact T.ok ⟨rfl, h2⟩
  rintro ⟨v, o⟩ - ⟨h1, h2⟩
  dsimp only at h1 h2; subst h1
  simp only [uncurry_any]
  have hi : Inv q { self with view := { self.view with rows := v }, selected := o } := by
    apply Always.mk <;> inv_part
  refine T.bind (core.engine.search.Engine.sift.sp q _ true hi) ?_
  rintro ⟨n, r⟩ - ⟨m, st, sc, R, af, O, he, h3, h4, -⟩
  dsimp only at he h3 h4
  refine T.ok ⟨h3, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · obtain ⟨f, o, t⟩ := h4
    exact ⟨⟨f.panel, f.now, f.busy, fun h => h.elim, fun h => h.elim, fun h => h.elim⟩, o, t⟩
  all_goals (cases he; rfl)

/-! ## Eng16b -/

/-- What an `Act` of the panel may do: change what is drawn, but run no command. -/
def Acted (q : Prop) (self r : core.engine.Engine) : Prop :=
  Inv q r ∧ Did False True none (May NoCommand (fun _ _ => True)) self r ∧ Loose r ∧ Looks self.view r.view
theorem Calm.loosen {t n K V} {a b : core.engine.Engine} (h : Calm True t n (May K V) a b) : Calm False t none (May K (fun _ _ => True)) a b :=
  h.any.mono (fun h => h.elim) id (fun _ h => h) (May.mono (fun _ h => h) (fun _ _ _ => trivial))
theorem Quiet.acted {q} {a b : core.engine.Engine} (h : Quiet q a b) : Acted q a b := ⟨h.1, Or.inl (Calm.loosen h.2.1), Or.inl h.2.2, Looks.frame h.2.1.frame trivial⟩
theorem Goes.acted {q n V} {a b : core.engine.Engine} (h : Goes q n (May NoCommand V) a b) : Acted q a b := by
  refine ⟨h.1, ?_, Or.inl h.2.2, Looks.did h.2.1⟩
  rcases h.2.1 with h | h
  · exact Or.inl (Calm.loosen h)
  · exact Or.inr (h.mono (fun h => h.elim) id (May.mono (fun _ h => h) (fun _ _ _ => trivial)))

/-- A new list of fields of the same length, in which editable fields stay editable and nothing waits that is not saved. -/
theorem Acted.fields {q} {self : core.engine.Engine} (h : Inv q self) (ht : Tidy self) {i : Std.Usize} {f g : core.field.Field}
    (hf : self.view.fields.val[i.val]? = some f) (h1 : isSwitch g.control = isSwitch f.control) (h2 : g.waits = f.waits) (h3 : g.saving = f.saving) :
    Acted q self { self with view := { self.view with fields := alloc.vec.Vec.mk (self.view.fields.slice.set_opt i (some g)) } } := by
  have hv : (alloc.vec.Vec.mk (self.view.fields.slice.set_opt i (some g))).val = self.view.fields.val.set i.val g := by
    simp only [vec_mk_val, slice_set_some, vec_slice_val]
  refine ⟨{ h with fieldIn := ?_, editOk := ?_, waitsOk := ?_ }, Or.inl ⟨⟨rfl, fun _ => rfl, fun _ x hx => Or.inl hx, fun h => h.elim, fun h => h.elim, fun h => h.elim⟩, ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, trivial, nu_nil, nu_nil⟩⟩, Or.inl ht, rfl, rfl⟩
  · dsimp only; rw [hv, List.length_set]; exact h.fieldIn
  · dsimp only; rw [hv]
    intro he
    obtain ⟨k, x, a1, a2, a3⟩ := h.editOk he
    by_cases hk : i.val = k.val
    · refine ⟨k, g, a1, ?_, ?_⟩
      · rw [← hk, List.getElem?_set_self (lt_got hf)]
      · rw [← hk, hf] at a2; cases a2; rw [h1]; exact a3
    · exact ⟨k, x, a1, by rw [List.getElem?_set_ne hk]; exact a2, a3⟩
  · dsimp only; rw [hv]
    intro hq x hx
    rcases List.mem_or_eq_of_mem_set hx with hx | rfl
    · exact h.waitsOk hq x hx
    · rw [h2, h3]; exact h.waitsOk hq f (List.mem_of_getElem? hf)

theorem core.engine.act.Engine.act.sp (q : Prop) (self : core.engine.Engine) (a : core.input.Act) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.act.Engine.act self a) (Acted q self) := by
  have k0 : Acted q self self := (Quiet.refl h ht).acted
  unfold core.engine.act.Engine.act
  split
  · refine T.mono (core.engine.draw.Engine.go.sp q _ _ h) ?_
    rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
    exact Goes.acted ⟨h6, h7, ht⟩
  · refine T.mono (core.engine.draw.Engine.show.sp q _ _ h) ?_
    rintro r - ⟨h7, h8⟩
    rcases h8 with rfl | ⟨t', O', rfl, -, h8⟩
    · exact k0
    · exact Goes.acted (n := none) ⟨h7, Or.inr h8, ht⟩
  · try sq_simp
    refine T.mono (T.of (core.engine.draw.Engine.say_for.sp _ _ _ _)) ?_
    rintro _ - ⟨w, n, l, rfl⟩
    exact Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩
  · refine T.mono (T.of (core.engine.draw.Engine.fold.sp q self _ h)) ?_
    rintro _ - ⟨h1, b, o, rfl⟩
    exact Quiet.acted ⟨h1, CalmOf.refl _ _ _ _ _, ht⟩
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ _
    split
    · exact T.ok k0
    · exact T.mono (put_quiet q self _ _ h ht) (fun _ _ h => h.acted)
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ _
    split
    · exact T.ok k0
    refine T.bind (put_quiet q self _ _ h ht) ?_
    rintro s1 - h1
    refine T.bind (T.of (core.engine.edit.Engine.value_at.sp _ _)) ?_
    intro o1 _ _
    refine T.bind (T.of (core.engine.edit.Engine.zone_at.sp _ _)) ?_
    intro o2 _ _
    split
    · exact T.ok h1.acted
    split
    · exact T.ok h1.acted
    refine T.bind (T.of (core.engine.focus.Engine.owner_of.sp _ _)) ?_
    intro ow _ _
    refine T.bind (core.memory.Memory.keep.sp _ _ _ _) ?_
    rintro _ - ⟨vs, rfl⟩
    obtain ⟨h2, h3, h4⟩ := h1
    exact T.ok (Quiet.acted ⟨by inv, h3, h4⟩)
  · refine T.bind (core.memory.Memory.keep.sp _ _ _ _) ?_
    rintro _ - ⟨vs, rfl⟩
    exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    split
    · exact T.mono (enter_quiet q self _ h ht) (fun _ _ h => h.acted)
    · rename_i p _ _
      obtain ⟨x, hx, -⟩ := ho p rfl
      refine T.mono (core.engine.act.Engine.put_marker.sp q self _ h (lt_got hx)) ?_
      rintro r - ⟨h1, h2, h3, h4⟩
      exact Quiet.acted ⟨h1, h2, fun hn => absurd h3 hn⟩
  · exact T.mono (save_goes q self h ht) (fun _ _ h => h.acted)
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    sq_simp
    split
    · refine T.ok ?_
      simpa using k0
    · rename_i f hf
      exact T.ok (Acted.fields h ht hf rfl rfl rfl)
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    sq_simp
    split
    · refine T.ok ?_
      simpa using k0
    · rename_i f hf
      exact T.ok (Acted.fields h ht hf rfl rfl rfl)
  · refine T.bind (T.of (core.view.View.any_field.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    sq_simp
    split
    · refine T.ok ?_
      simpa using k0
    · rename_i f hf
      refine T.bind (T.of (core.field.Control.hold.sp _ _)) ?_
      intro c _ hc
      exact T.ok (Acted.fields h ht hf hc.switch rfl rfl)
  · refine T.bind (T.of (core.view.View.command_place.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    have k1 : ∀ C, Acted q self { self with view := { self.view with commands := C } } := fun C =>
      ⟨by inv, Or.inl ⟨⟨rfl, fun _ => rfl, fun _ x hx => Or.inl hx, fun h => h.elim, fun h => h.elim, fun h => h.elim⟩, ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, trivial, nu_nil, nu_nil⟩⟩, Or.inl ht, rfl, rfl⟩
    sq_simp
    split
    · exact T.ok (k1 _)
    · exact T.ok (k1 _)
  · refine T.bind (T.of (core.view.View.tab_place.sp _ _)) ?_
    intro o _ ho
    split
    · exact T.ok k0
    sq_simp
    split
    · exact T.ok k0
    try dsimp only
    split
    · exact T.mono (core.engine.command.Engine.open_tab.sp q self _ h ht) (fun _ _ h => h.acted)
    · exact T.ok k0
  · exact T.mono (core.engine.settings.Engine.settings.sp q self _ h ht) (fun _ _ h => h.acted)
  · refine T.mono (core.engine.act.Engine.settle.sp q self _ _ h) ?_
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    exact Quiet.acted ⟨h1, h2, by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht hn⟩
  · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · split
    · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
    · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · refine T.bind (T.of (core.engine.act.Engine.has_good_news.sp _)) ?_
    intro b _ _
    split
    · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
    · exact T.ok k0
  · split
    · exact T.ok k0
    · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · refine T.mono (core.engine.act.Engine.new_rows.sp q self _ h) ?_
    rintro r - ⟨h1, h2, h3, h4, h5, h6, h7⟩
    exact ⟨h1, Or.inl (h2.any.mono id id (fun _ h => h) (fun _ h => h.any)), Or.inl (by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht hn), by rw [h6], h7⟩
  · refine T.mono (core.engine.act.Engine.follow.sp q self _ _ h ht) ?_
    rintro r - ⟨R, F, C, b, rfl, h1⟩
    exact ⟨h1, Or.inl ⟨⟨rfl, fun _ => rfl, fun _ x hx => Or.inl hx, fun h => h.elim, fun h => h.elim, fun h => h.elim⟩, ⟨[], by simp, by simp⟩, ⟨[], [], rfl, rfl, trivial, nu_nil, nu_nil⟩⟩, Or.inl ht, rfl, rfl⟩
  · exact T.ok (Quiet.acted ⟨by inv, CalmOf.refl _ _ _ _ _, ht⟩)
  · refine T.bind (Q := fun _ => True) ?_ ?_
    · eng
      all_goals trivial
    intro b _ _
    split
    · refine T.bind (T.of (core.memory.Memory.searching.sp _)) ?_
      intro b1 _ _
      split
      · refine T.mono (core.engine.search.Engine.look_up.sp q self h ht) ?_
        rintro r - ⟨h1, h2, h3⟩
        refine ⟨h1, ?_, h3, Looks.did h2⟩
        rcases h2 with h2 | h2
        · exact Or.inl (Calm.loosen h2)
        · exact Or.inr (h2.mono (fun h => h.elim) id (May.mono (fun _ h => h) (fun _ _ _ => trivial)))
      · exact T.ok k0
    · exact T.ok k0
  · refine T.mono (core.engine.act.Engine.reset.sp q self h) ?_
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    exact Quiet.acted ⟨h1, h2, by intro hn; rw [h3] at hn; rw [h4, h5]; exact ⟨(ht hn).1, rfl⟩⟩

/-! ## Eng16c -/

/-- The engine waits for the caller at this entry. -/
def Waits : core.engine.Then → Prop
  | .Drawing _ | .Answer => True
  | _ => False
instance : DecidablePred Waits := fun t => by unfold Waits; split <;> infer_instance

/-- What an entry of the list leads to. -/
def Handled (q : Prop) (t : core.engine.Then) (a b : core.engine.Engine) : Prop :=
  match t with
  | .Until time => (Ticks q a b ∧ (a.now.val ≤ time.val → Arrives time b)) ∨ RunsOut q time a b
  | t => Leads q (weight t - 1) a b

theorem core.engine.Engine.then.sp (q : Prop) (self : core.engine.Engine) (t : core.engine.Then) (h : Inv q self)
    (hw : ¬ Waits t) (ht : Tidy self ∨ (self.focus = .Search ∧ Mends t)) :
    T True (core.engine.Engine.then self t) (Handled q t self) := by
  have ht' : ¬ Mends t → Tidy self := fun hm => ht.resolve_right (fun h => hm h.2)
  unfold core.engine.Engine.then
  split
  · exact T.ok (Quiet.refl h (ht' id)).leads
  · exact absurd trivial hw
  · exact absurd trivial hw
  · refine T.mono (T.of (core.engine.focus.Engine.keep_search.sp _ _)) ?_
    rintro r - (rfl | ⟨h1, c, rfl⟩)
    · exact (Quiet.refl h (ht' id)).leads
    · exact Quiet.leads ⟨by inv, CalmOf.refl _ _ _ _ _, fun _ => ⟨rfl, rfl⟩⟩
  · exact T.mono (focus_search_q q self h (ht.imp id And.left)) (fun _ _ h => h.leads)
  · exact core.engine.search.Engine.row_told.sp q self _ _ _ _ h (ht' id)
  · exact T.mono (core.engine.search.Engine.row_drawn.sp q self _ _ _ h (ht' id)) (fun _ _ h => h.leads)
  · exact core.engine.search.Engine.search_home.sp q self _ h (ht' id)
  · exact core.engine.search.Engine.search_again.sp q self _ h (ht.imp id And.left)
  · exact T.mono (core.engine.settings.Engine.settings_left.sp q self _ h (ht' id)) (fun _ _ h => h.leads)
  · refine T.mono (core.engine.settings.Engine.settings_tab.sp q self _ h) ?_
    rintro r - ⟨h1, h2, h3, h4⟩
    exact Quiet.leads ⟨h1, h2, fun hn => absurd h3 hn⟩
  · exact T.mono (core.engine.settings.Engine.log_left.sp q self _ h (ht' id)) (fun _ _ h => h.leads)
  · exact T.mono (core.engine.edit.Engine.saved.sp q self _ _ _ _ h (ht' id)) (fun _ _ h => h.leads (by simp [weight]))
  · refine T.mono (core.engine.draw.Engine.go.sp q _ _ h) ?_
    rintro r - ⟨h6, h7, b, m, t', O', rfl⟩
    exact ⟨h6, h7, Or.inl (ht' id)⟩
  · exact T.mono (core.engine.edit.Engine.next_field.sp q self _ _ _ h (ht' id)) (fun _ _ h => h.leads (by simp [weight]))
  · refine T.mono (core.engine.clock.Engine.time_is_up.sp q self h) ?_
    rintro r - ⟨h1, h2, h3, h4, h5⟩
    exact ⟨h1, h2, Or.inl (by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht' id hn)⟩
  · exact T.mono (core.engine.command.Engine.command_leads.sp q self _ _ _ _ h (ht' id)) (fun _ _ h => h.leads (by simp [weight]))
  · exact T.mono (core.engine.command.Engine.command_led.sp q self _ _ h (ht' id)) (fun _ _ h => h.leads (by simp [weight]))
  · exact T.mono (core.engine.command.Engine.looked.sp q self _ _ _ _ _ h (ht' id)) (fun _ _ h => h.leads (by simp [weight]))
  · exact T.ok (Quiet.leads ⟨by inv, CalmOf.refl _ _ _ _ _, ht' id⟩)
  · exact core.engine.clock.Engine.until.sp q self _ h
  · try dsimp only
    split
    · exact T.mono (say_quiet q self _ _ h (ht' id)) (fun _ _ h => h.leads)
    · exact T.ok (Quiet.refl h (ht' id)).leads
  · exact T.mono (say_quiet q self _ _ h (ht' id)) (fun _ _ h => h.leads)
  · exact T.mono (say_left_quiet q self _ h (ht' id)) (fun _ _ h => h.leads)
  · exact core.engine.search.Engine.reselect.sp q self _ h (ht' id)

theorem core.engine.Engine.put_one_back.sp (self : core.engine.Engine) (h1 : TodoOk self.todo) (h2 : TodoOk self.after) :
    T True (core.engine.Engine.put_one_back self) (fun r => ∃ T A, r.2 = { self with todo := T, after := A } ∧ TodoOk T ∧ TodoOk A ∧
      (r.1 = true → ∃ t ts, todos self.after = t :: ts ∧ todos A = ts ∧ todos T = t :: todos self.todo) ∧
      (r.1 = false → todos self.after = [] ∧ todos A = [] ∧ todos T = todos self.todo)) := by
  unfold core.engine.Engine.put_one_back
  refine T.bind (T.of (core.engine.stack.Todo.pop.sp _ h2)) ?_
  rintro ⟨o, t⟩ - ⟨h3, h4, h5⟩
  dsimp only at h3 h4 h5
  simp only [uncurry_any]
  cases hs : todos self.after with
  | nil =>
    rw [hs] at h4 h5; simp at h4 h5; subst h4
    exact T.ok ⟨self.todo, t, rfl, h1, h3, by simp, by simp [h5]⟩
  | cons x xs =>
    rw [hs] at h4 h5; simp at h4 h5; subst h4
    dsimp only
    refine T.bind (core.engine.stack.Todo.push.sp _ _ h1) ?_
    rintro t1 - ⟨h6, h7⟩
    exact T.ok ⟨t1, t, rfl, h6, h3, by simp [h5, h7], by simp⟩

theorem core.engine.Engine.put_back.sp (self : core.engine.Engine) (h1 : TodoOk self.todo) (h2 : TodoOk self.after) :
    T True (core.engine.Engine.put_back self) (fun r => ∃ T A, r = { self with todo := T, after := A } ∧ TodoOk T ∧ TodoOk A ∧
      todos A = [] ∧ todos T = (todos self.after).reverse ++ todos self.todo) := by
  unfold core.engine.Engine.put_back core.engine.Engine.put_back_loop
  refine T.loop (fun x => (todos x.after).length) (fun x => ∃ T A, x = { self with todo := T, after := A } ∧ TodoOk T ∧ TodoOk A ∧
      (todos A).reverse ++ todos T = (todos self.after).reverse ++ todos self.todo) _ ⟨_, _, rfl, h1, h2, rfl⟩ ?_
  rintro _ ⟨T1, A1, rfl, h3, h4, h5⟩
  unfold core.engine.Engine.put_back_loop.body
  refine T.bind (core.engine.Engine.put_one_back.sp _ h3 h4) ?_
  rintro ⟨b, s⟩ - ⟨T2, A2, h6, h7, h8, h9, h10⟩
  dsimp only at h6 h9 h10
  subst h6
  simp only [uncurry_any]
  cases b with
  | true =>
    obtain ⟨t, ts, h11, h12, h13⟩ := h9 rfl
    refine T.ok ⟨⟨_, _, rfl, h7, h8, ?_⟩, ?_⟩
    · rw [h12, h13, ← h5, h11]; simp
    · dsimp only; rw [h11, h12]; simp
  | false =>
    obtain ⟨h11, h12, h13⟩ := h10 rfl
    refine T.ok ⟨_, _, rfl, h7, h8, h12, ?_⟩
    rw [h13, ← h5, h11]; rfl

/-! ## Eng17a -/

theorem Meets.waits {z : core.input.Effect} {e : core.engine.Then} (h : Meets z e) : Waits e := by
  cases z <;> cases e <;> simp_all [Meets, Waits, Asks]

/-- What has been told since `a`: nothing that asks, or one question at the end, and the engine waits for its answer. -/
def Told (C : core.input.Effect → Prop) (a x : core.engine.Engine) : Prop :=
  ∃ ys, x.out.val = a.out.val ++ ys ∧ ((∀ y ∈ ys, ¬ Asks y ∧ C y) ∨
    ∃ xs z e ts, ys = xs ++ [z] ∧ (∀ y ∈ xs, ¬ Asks y ∧ C y) ∧ Asks z ∧ C z ∧ todos x.todo = e :: ts ∧ Meets z e)
theorem Told.refl (C) (a : core.engine.Engine) : Told C a a := ⟨[], by simp, Or.inl (by simp)⟩
theorem Told.did {C k t n} {a b : core.engine.Engine} (h : Did k t n C a b) : Told C a b := by
  rcases h with ⟨_, ⟨xs, h1, h2⟩, _⟩ | ⟨_, xs, x, h1, h2, h3, h4, e, ts, ys, h5, h6, h7, -⟩
  · exact ⟨xs, h1, Or.inl h2⟩
  · exact ⟨xs ++ [x], h1, Or.inr ⟨xs, x, e, ts ++ todos a.todo, rfl, h2, h3, h4, by simpa using h5, h7⟩⟩
/-- As long as the engine does not wait, more may be told. -/
theorem Told.then {C k t n C'} {a x y r : core.engine.Engine} (h : Told C a x) (hx : ∀ e ts, todos x.todo = e :: ts → ¬ Waits e)
    (ho : y.out = x.out) (hd : Did k t n C' y r) (hC : ∀ e, C' e → C e) : Told C a r := by
  obtain ⟨ys, h1, h2 | ⟨xs, z, e, ts, -, -, -, -, h7, h8⟩⟩ := h
  · obtain ⟨zs, h3, h4⟩ := Told.did hd
    refine ⟨ys ++ zs, by rw [h3, ho, h1, List.append_assoc], ?_⟩
    rcases h4 with h4 | ⟨xs, z, e, ts, rfl, h5, h6, h7, h8, h9⟩
    · left; intro e he; rcases List.mem_append.1 he with he | he
      · exact h2 e he
      · exact ⟨(h4 e he).1, hC e (h4 e he).2⟩
    · right
      refine ⟨ys ++ xs, z, e, ts, by simp, ?_, h6, hC z h7, h8, h9⟩
      intro e he; rcases List.mem_append.1 he with he | he
      · exact h2 e he
      · exact ⟨(h5 e he).1, hC e (h5 e he).2⟩
  · exact absurd h8.waits (hx _ _ h7)
theorem Told.same {C} {a x y : core.engine.Engine} (h : Told C a x) (ho : y.out = x.out) (ht : todos y.todo = todos x.todo) : Told C a y := by
  unfold Told at h ⊢; rw [ho, ht]; exact h
theorem Told.quiet {C} {a x : core.engine.Engine} (h : Told C a x) (hx : ∀ e ts, todos x.todo = e :: ts → ¬ Waits e) :
    ∃ ys, x.out.val = a.out.val ++ ys ∧ ∀ y ∈ ys, ¬ Asks y ∧ C y := by
  obtain ⟨ys, h1, h2 | ⟨xs, z, e, ts, -, -, -, -, h7, h8⟩⟩ := h
  · exact ⟨ys, h1, h2⟩
  · exact absurd h8.waits (hx _ _ h7)

/-- What holds between two parts of a step, seen from its beginning. -/
def Flow (q k : Prop) (C : core.input.Effect → Prop) (a x : core.engine.Engine) : Prop :=
  Inv q x ∧ Loose x ∧ Frame k False a x ∧ Told C a x
/-- The engine has nothing left to do, or it waits. -/
def AtRest (e : core.engine.Engine) : Prop :=
  (todos e.todo = [] ∧ todos e.after = []) ∨ ∃ t ts, todos e.todo = t :: ts ∧ Waits t

/-- What survives everything that is on the list. -/
structure Kept (q : Prop) (J : core.engine.Engine → Prop) : Prop where
  step : ∀ x t T r, Inv q x → J x → todos x.todo = t :: todos T → ¬ Waits t → Handled q t { x with todo := T } r → J r
  same : ∀ x T, J x → todos T = todos x.todo → J { x with todo := T }
  back : ∀ x T A, J x → todos x.todo = [] → todos A = [] → todos T = (todos x.after).reverse → J { x with todo := T, after := A }
  last : ∀ x r, Inv q x → J x → todos x.todo = [] → todos x.after = [] → Stays q x r → (x.edit = none → r = x) → J r
theorem Kept.any (q : Prop) : Kept q (fun _ => True) := ⟨fun _ _ _ _ _ _ _ _ _ => trivial, fun _ _ _ _ => trivial, fun _ _ _ _ _ _ _ => trivial, fun _ _ _ _ _ _ _ _ => trivial⟩

theorem core.engine.stack.Todo.is_empty.sp (t : core.engine.stack.Todo) (h : TodoOk t) :
    T False (core.engine.stack.Todo.is_empty t) (fun b => b = true ↔ todos t = []) := by
  unfold core.engine.stack.Todo.is_empty
  refine T.ok ?_
  unfold todos; unfold TodoOk at h
  simp only [decide_eq_true_eq, List.reverse_eq_nil_iff, List.filterMap_eq_nil_iff, List.take_eq_nil_iff]
  constructor
  · intro h1; left; rw [h1]; rfl
  · rintro (h1 | h1)
    · exact UScalar.eq_of_val_eq h1
    · rw [h1] at h; exact UScalar.eq_of_val_eq (Nat.le_zero.1 h)

def lead (t : core.engine.Then) (a b : core.engine.Engine) : Prop :=
  ∃ n, n < weight t ∧ (Did True False (some n) (May NoCommand NoSave) a b) 
theorem weight_pos (t : core.engine.Then) : 0 < weight t := by cases t <;> simp [weight]
theorem Did.time {k t t' : Prop} {n : Option Nat} {C} {a b : core.engine.Engine} (h : Did k t n C a b) (ht : t' → t) : Did k t' n C a b :=
  h.imp (fun h => CalmOf.mono h id ht (fun _ h => h) (fun _ h => h)) (fun h => HaltOf.mono h id ht (fun _ h => h))
theorem Handled.leads {q t} {a b : core.engine.Engine} (h : Handled q t a b) (hl : Tidy a ∨ (a.focus = .Search ∧ Mends t)) :
    Inv q b ∧ Loose b ∧ lead t a b := by
  have key : Leads q (weight t - 1) a b → Inv q b ∧ Loose b ∧ lead t a b := fun h =>
    ⟨h.1, h.2.2, _, Nat.sub_lt (weight_pos t) Nat.one_pos, h.2.1.time (fun h => h.elim)⟩
  cases t <;> first | exact key h | skip
  have ht : Tidy a := hl.resolve_right (fun h => h.2)
  rcases h with ⟨⟨h1, h2, h3, h4, h5, -⟩, -⟩ | ⟨h1, h2, h3, h4, h5, -⟩
  · exact ⟨h1, Or.inl (by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht hn), 0, Nat.one_pos, Or.inl h2⟩
  · exact ⟨h1, Or.inl (by intro hn; rw [h3] at hn; rw [h4, h5]; exact ht hn), 0, Nat.one_pos, Or.inr h2⟩

/-- How much there is left to do. -/
noncomputable def left (x : core.engine.Engine) : Nat :=
  match todos x.todo with
  | t :: ts => if Waits t then 0 else cost (t :: ts) (todos x.after) + 1
  | [] => cost [] (todos x.after) + 1

theorem core.engine.Engine.go_one_step.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (hl : Loose self) :
    T True (core.engine.Engine.go_one_step self) (fun r =>
      (r.1 = false ∧ ∃ t ts T, todos self.todo = t :: ts ∧ Waits t ∧ TodoOk T ∧ todos T = todos self.todo ∧ r.2 = { self with todo := T }) ∨
      (r.1 = false ∧ todos self.todo = [] ∧ todos self.after = [] ∧ ∃ T, TodoOk T ∧ todos T = [] ∧ Stays q { self with todo := T } r.2 ∧ (self.edit = none → r.2 = { self with todo := T })) ∨
      (r.1 = true ∧ todos self.todo = [] ∧ todos self.after ≠ [] ∧ ∃ T A, TodoOk T ∧ TodoOk A ∧ todos A = [] ∧ todos T = (todos self.after).reverse ∧
        r.2 = { self with todo := T, after := A }) ∨
      (r.1 = true ∧ ∃ t T, TodoOk T ∧ todos self.todo = t :: todos T ∧ ¬ Waits t ∧ Handled q t { self with todo := T } r.2)) := by
  unfold core.engine.Engine.go_one_step
  refine T.bind (T.of (core.engine.stack.Todo.pop.sp _ h.todoOk)) ?_
  rintro ⟨o, t⟩ - ⟨h3, h4, h5⟩
  dsimp only at h3 h4 h5
  simp only [uncurry_any]
  have hi : Inv q { self with todo := t } := by inv
  cases hs : todos self.todo with
  | nil =>
    rw [hs] at h4 h5; simp at h4 h5; subst h4
    dsimp only
    refine T.bind (T.of (core.engine.stack.Todo.is_empty.sp _ h.afterOk)) ?_
    intro b _ hb
    cases b with
    | true =>
      sq_simp
      refine T.bind (core.engine.edit.Engine.choose_all.sp q _ hi) ?_
      rintro r - ⟨h6, h6'⟩
      exact T.ok (Or.inr (Or.inl ⟨by trivial, by trivial, hb.1 rfl, t, h3, h5, h6, h6'⟩))
    | false =>
      sq_simp
      refine T.bind (core.engine.Engine.put_back.sp _ h3 h.afterOk) ?_
      rintro r - ⟨T', A, rfl, h6, h7, h8, h9⟩
      refine T.ok (Or.inr (Or.inr (Or.inl ⟨by trivial, by trivial, fun hn => by simpa using hb.2 hn, T', A, h6, h7, h8, ?_, rfl⟩)))
      rw [h9]; dsimp only; rw [h5, List.append_nil]
  | cons x xs =>
    rw [hs] at h4 h5; simp at h4 h5; subst h4
    have hm : ¬ Mends x → Tidy self := by
      intro hm
      rcases hl with hl | ⟨-, y, ys, hy, hz⟩
      · exact hl
      · rw [hs] at hy; cases hy; exact absurd hz hm
    have ht : Tidy { self with todo := t } ∨ (({ self with todo := t } : core.engine.Engine).focus = .Search ∧ Mends x) := by
      rcases hl with hl | ⟨hf, y, ys, hy, hz⟩
      · exact Or.inl hl
      · rw [hs] at hy; cases hy; exact Or.inr ⟨hf, hz⟩
    by_cases hw : Waits x
    · cases x <;> simp only [Waits] at hw <;> dsimp only
      all_goals
        refine T.bind (core.engine.stack.Todo.push.sp _ _ h3) ?_
        rintro t2 - ⟨h6, h7⟩
        exact T.ok (Or.inl ⟨rfl, _, _, t2, rfl, trivial, h6, by rw [h7, h5], rfl⟩)
    · have key : T True (core.engine.Engine.then { self with todo := t } x >>= fun self1 => ok (true, self1)) (fun r =>
          (r.1 = true ∧ ∃ t' T, TodoOk T ∧ x :: xs = t' :: todos T ∧ ¬ Waits t' ∧ Handled q t' { self with todo := T } r.2)) := by
        refine T.bind (core.engine.Engine.then.sp q _ x hi hw ht) ?_
        intro r _ hr
        exact T.ok ⟨rfl, x, t, h3, by rw [h5], hw, hr⟩
      have key := T.mono key (fun r _ hr => (Or.inr (Or.inr (Or.inr hr)) :
        (r.1 = false ∧ ∃ t ts T, x :: xs = t :: ts ∧ Waits t ∧ TodoOk T ∧ todos T = x :: xs ∧ r.2 = { self with todo := T }) ∨
        (r.1 = false ∧ x :: xs = [] ∧ todos self.after = [] ∧ ∃ T, TodoOk T ∧ todos T = [] ∧ Stays q { self with todo := T } r.2 ∧ (self.edit = none → r.2 = { self with todo := T })) ∨
        (r.1 = true ∧ x :: xs = [] ∧ todos self.after ≠ [] ∧ ∃ T A, TodoOk T ∧ TodoOk A ∧ todos A = [] ∧ todos T = (todos self.after).reverse ∧
          r.2 = { self with todo := T, after := A }) ∨
        (r.1 = true ∧ ∃ t T, TodoOk T ∧ x :: xs = t :: todos T ∧ ¬ Waits t ∧ Handled q t { self with todo := T } r.2)))
      cases x <;> first | exact absurd trivial hw | exact key

theorem left_waits {x : core.engine.Engine} {t ts} (h : todos x.todo = t :: ts) (hw : ¬ Waits t) : left x = cost (t :: ts) (todos x.after) + 1 := by
  unfold left; rw [h]; simp [hw]
theorem left_le (x : core.engine.Engine) : left x ≤ cost (todos x.todo) (todos x.after) + 1 := by
  unfold left; split
  · rename_i h; rw [h]; split <;> omega
  · rename_i h; rw [h]
theorem left_zero {x : core.engine.Engine} {t ts} (h : todos x.todo = t :: ts) (hw : Waits t) : left x = 0 := by
  unfold left; rw [h]; simp [hw]

theorem core.engine.Engine.go_on.sp {q k : Prop} {C : core.input.Effect → Prop} (hC : ∀ e, May NoCommand NoSave e → C e)
    {J : core.engine.Engine → Prop} (hJ : Kept q J) (a self : core.engine.Engine) (h : Flow q k C a self) (h0 : J self) :
    T True (core.engine.Engine.go_on self) (fun r => Flow q k C a r ∧ J r ∧ AtRest r) := by
  unfold core.engine.Engine.go_on core.engine.Engine.go_on_loop
  refine T.loop left (fun x => Flow q k C a x ∧ J x) _ ⟨h, h0⟩ ?_
  rintro x ⟨⟨h1, h2, h3, h4⟩, h5⟩
  unfold core.engine.Engine.go_on_loop.body
  refine T.bind (core.engine.Engine.go_one_step.sp q x h1 h2) ?_
  rintro ⟨b, r⟩ - h6
  simp only [uncurry_any] at h6 ⊢
  rcases h6 with ⟨rfl, t, ts, T', h6, h7, h8, h9, rfl⟩ | ⟨rfl, h6, h7, T', h8, h9, h10, h10'⟩ | ⟨rfl, h6, h7, T', A, h8, h9, h10, h11, rfl⟩ | ⟨rfl, t, T', h7, h8, h9, h10⟩
  · refine T.ok ⟨⟨by inv, ?_, h3, h4.same rfl h9⟩, hJ.same _ _ h5 h9, Or.inr ⟨t, ts, h9.trans h6, h7⟩⟩
    dsimp only [Loose]; rw [h9]; exact h2
  · have hn : ∀ e ts, todos x.todo = e :: ts → ¬ Waits e := fun e ts he => by rw [h6] at he; cases he
    have h5' := hJ.same _ T' h5 (h9.trans h6.symm)
    have ht : Tidy x := h2.resolve_right (by rintro ⟨-, t, ts, he, -⟩; rw [h6] at he; cases he)
    have k0 : Tidy r := by
      obtain ⟨-, -, a1, a2, a3⟩ := h10
      intro hn; rw [a1] at hn; rw [a2, a3]; exact ht hn
    have hc := h10.2.1
    refine T.ok ⟨⟨h10.1, Or.inl k0, h3.trans (hc.frame.mono (fun _ => trivial) (fun h => h.elim)), ?_⟩,
      hJ.last _ _ (by inv) h5' h9 h7 h10 h10', Or.inl ?_⟩
    · exact h4.then hn (y := { x with todo := T' }) rfl (Or.inl hc) hC
    · obtain ⟨xs, ys, a1, a2, a3, -⟩ := hc.todo
      have : xs = [] ∧ ys = [] := by
        constructor
        · cases xs with
          | nil => rfl
          | cons t ts => have := weight_pos t; simp only [cost, Within, List.map_cons, List.sum_cons] at a3; omega
        · cases ys with
          | nil => rfl
          | cons t ts => simp only [cost, Within, List.map_cons, List.sum_cons] at a3; omega
      obtain ⟨rfl, rfl⟩ := this
      exact ⟨by simpa [h9] using a1, by simpa [h7] using a2⟩
  · have hn : ∀ e ts, todos x.todo = e :: ts → ¬ Waits e := fun e ts he => by rw [h6] at he; cases he
    have ht : Tidy x := h2.resolve_right (by rintro ⟨-, t, ts, he, -⟩; rw [h6] at he; cases he)
    refine T.ok ⟨⟨⟨by inv, Or.inl ht, h3, ?_⟩, hJ.back _ _ _ h5 h6 h10 h11⟩, ?_⟩
    · obtain ⟨ys, a1, a2⟩ := h4.quiet hn
      exact ⟨ys, a1, Or.inl a2⟩
    · refine Nat.lt_of_le_of_lt (left_le _) ?_
      dsimp only; rw [h10, h11]
      unfold left; rw [h6]; dsimp only
      cases hz : todos x.after with
      | nil => exact absurd hz h7
      | cons t ts =>
        have : ∀ l : List core.engine.Then, (l.map (fun t => weight t + 1)).sum = (l.map weight).sum + l.length := by
          intro l; induction l with
          | nil => rfl
          | cons a l ih => simp only [List.map_cons, List.sum_cons, List.length_cons, ih]; omega
        simp only [cost, this, List.map_nil, List.sum_nil, List.map_reverse, List.sum_reverse, List.length_cons]; omega
  · have hn : ∀ e ts, todos x.todo = e :: ts → ¬ Waits e := fun e ts he => by rw [h8] at he; cases he; exact h9
    have ht : Tidy { x with todo := T' } ∨ (({ x with todo := T' } : core.engine.Engine).focus = .Search ∧ Mends t) := by
      rcases h2 with hl | ⟨hf, y, ys, hy, hz⟩
      · exact Or.inl hl
      · rw [h8] at hy; cases hy; exact Or.inr ⟨hf, hz⟩
    obtain ⟨a1, a2, n, a3, a4⟩ := Handled.leads h10 ht
    have hf : Frame k False { x with todo := T' } r := by
      rcases a4 with a4 | a4
      · exact a4.frame.mono (fun _ => trivial) id
      · exact a4.frame.mono (fun _ => trivial) id
    refine T.ok ⟨⟨⟨a1, a2, h3.trans hf, h4.then hn (y := { x with todo := T' }) rfl a4 hC⟩, hJ.step _ _ _ _ h1 h5 h8 h9 h10⟩, ?_⟩
    rw [left_waits h8 h9]
    rcases a4 with a4 | a4
    · obtain ⟨xs, ys, b1, b2, b3, -⟩ := a4.todo
      dsimp only [seen] at b1 b2
      refine Nat.lt_of_le_of_lt (left_le _) ?_
      rw [b1, b2, cost_append]
      have : cost (t :: todos T') (todos x.after) = weight t + cost (todos T') (todos x.after) := by
        simp only [cost, List.map_cons, List.sum_cons]; omega
      rw [this]; simp only [Within] at b3; omega
    · obtain ⟨-, xs, z, -, -, -, -, e, ts, ys, b1, -, b3, -⟩ := a4
      rw [left_zero (by simpa using b1) b3.waits]; omega

/-! ## Eng17b -/

theorem Stays.quiet' {q} {a b : core.engine.Engine} (h : Stays q a b) (ht : Tidy a) : Quiet q a b :=
  ⟨h.1, h.2.1, (h.goes ht).2.2⟩
theorem Quiet.keyed {q K} {a b : core.engine.Engine} (h : Quiet q a b) : Keyed q K a (.Used, b) :=
  ⟨by simp, h.1, Or.inl (h.2.1.any.mono id id (fun _ h => h) (May.mono (fun _ h => h.elim) (fun _ _ h => h.elim))), Or.inl h.2.2⟩

theorem core.engine.search.Engine.go_into_search.sp (q : Prop) (self : core.engine.Engine) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.go_into_search self) (Quiet q self) := by
  unfold core.engine.search.Engine.go_into_search
  refine T.bind (T.of (core.engine.Focus.Insts.CoreCmpPartialEqFocus.eq.sp _ _)) ?_
  intro b _ _
  split
  · exact T.ok (Quiet.refl h ht)
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  split
  · exact T.ok (Quiet.refl h ht)
  refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
  intro b _ _
  split
  · refine T.bind (core.engine.edit.Engine.leave.sp _) ?_
    rintro r - ⟨F, O, G, w, n, l, rfl, h1, h2⟩
    have h3 := h.fields h1
    have hi : Inv q { self with view := { self.view with fields := F }, out := O, edit := none, gesture := G, word := w, words := n, later := l } := by
      inv
    have ht' : Tidy { self with view := { self.view with fields := F }, out := O, edit := none, gesture := G, word := w, words := n, later := l } :=
      fun hn => ⟨(ht hn).1, rfl⟩
    refine T.mono (focus_search_q q _ hi (Or.inl ht')) ?_
    intro r _ hr
    exact Quiet.trans ⟨hi, h2, ht'⟩ hr
  · exact T.ok (Quiet.refl h ht)

theorem Quiet.did {q n C} {a b c : core.engine.Engine} (h1 : Quiet q a b) (h2 : Did True True n C b c) (hC : ∀ e, May NoCommand NoSave e → C e) :
    Did True True none C a c := by
  have h3 : Calm True True (some 0) C a b := CalmOf.mono h1.2.1 id id (fun _ h => h) hC
  rcases h2 with h2 | h2
  · exact Or.inl (CalmOf.trans_any h3 h2)
  · exact Or.inr (HaltOf.after h3 h2)

theorem core.engine.search.Engine.search_typed.sp (q : Prop) (self : core.engine.Engine) (a b : alloc.vec.Vec Std.U32) (s : core.text.Selection)
    (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.search.Engine.search_typed self a b s) (Ran q NoCommand self) := by
  unfold core.engine.search.Engine.search_typed
  refine T.bind (T.of (core.engine.focus.Engine.asks.sp _)) ?_
  intro b _ _
  split
  · exact T.ok (Quiet.keyed (Quiet.refl h ht)).2
  refine T.bind (T.of (core.engine.focus.Engine.search_open.sp _)) ?_
  intro b _ _
  split
  · refine T.bind (core.engine.search.Engine.go_into_search.sp q self h ht) ?_
    intro r _ hr
    refine T.bind (T.of (core.text.Selection.within.sp _ _)) ?_
    intro s1 _ _
    dsimp only
    refine T.bind (T.of (core.text.copy.sp _)) ?_
    intro v _ _
    have h1 := hr.1
    refine T.mono (core.engine.search.Engine.look_up.sp q _ (by inv) hr.2.2) ?_
    rintro r' - ⟨h2, h3, h4⟩
    refine ⟨h2, ?_, h4⟩
    exact Quiet.did (b := r) hr (h3.imp (fun h => CalmOf.mono h id id (fun _ h => h) (May.mono (fun _ h => h.elim) (fun _ _ h => h.elim)))
      (fun h => HaltOf.mono h id id (May.mono (fun _ h => h.elim) (fun _ _ h => h.elim)))) (May.mono (fun _ h => h.elim) (fun _ _ h => h.elim))
  · exact T.ok (Quiet.keyed (Quiet.refl h ht)).2

/-- The commands an input of the user may run. -/
def UserMay (self : core.engine.Engine) : core.input.Input → core.ids.CommandId → Prop
  | .Key p => KeyMay self p
  | .Press _ => Awake self.view.commands.val
  | _ => NoCommand

theorem core.engine.Engine.user.sp (q : Prop) (self : core.engine.Engine) (i : core.input.Input) (h : Inv q self) (ht : Tidy self) :
    T True (core.engine.Engine.user self i) (Keyed q (UserMay self i) self) := by
  have key : ∀ {m : Result core.engine.Engine}, T True m (Quiet q self) → T True (m >>= fun s => ok (core.input.Handled.Used, s)) (Keyed q (UserMay self i) self) := by
    intro m hm
    exact T.bind hm (fun r _ hr => T.ok (Quiet.keyed hr))
  unfold core.engine.Engine.user
  have hi : Inv q { self with search_before := none } := by inv
  cases i <;> dsimp only
  · exact core.engine.keys.Engine.key.sp q { self with search_before := none } _ hi ht
  · refine T.bind (core.engine.search.Engine.search_typed.sp q _ _ _ _ h ht) ?_
    intro r _ hr; exact T.ok ⟨by simp, hr⟩
  · exact key (T.mono (core.engine.edit.Engine.typed.sp q self _ _ h) (fun _ _ h => h.quiet' ht))
  · exact key (T.mono (core.engine.edit.Engine.caret_moved.sp q self _ h) (fun _ _ h => h.quiet' ht))
  · exact key (core.engine.search.Engine.go_into_search.sp q self h ht)
  · refine T.bind (core.engine.hand.Engine.pressed.sp q { self with search_before := none } _ hi ht) ?_
    intro r _ hr; exact T.ok ⟨by simp, hr⟩
  · exact key (core.engine.hand.Engine.point.sp q self _ h ht)
  · refine T.bind (core.engine.hand.Engine.drag_start.sp q { self with search_before := none } _ _ hi ht) ?_
    intro r _ hr; exact T.ok (Quiet.keyed (K := NoCommand) hr)
  · exact key (core.engine.hand.Engine.drag_move.sp q self _ h ht)
  · refine T.bind (core.engine.hand.Engine.drag_end.sp q self h ht) ?_
    intro r _ hr; exact T.ok ⟨by simp, Goes.runs1 hr⟩
  · exact key (core.engine.clock.Engine.alt.sp q self _ h ht)
  all_goals exact T.ok (Quiet.keyed (Quiet.refl h ht))

/-! ## Eng17c -/

/-- What the engine waits for, told from the list of what there is to do. -/
def waitsFor : List core.engine.Then → core.input.Awaits
  | .Drawing s :: _ => .Drawing s
  | .Answer :: _ => .Answer
  | _ => .Nothing

theorem core.engine.Engine.awaits.sp (self : core.engine.Engine) (h : TodoOk self.todo) :
    T False (core.engine.Engine.awaits self) (fun r => r = waitsFor (todos self.todo)) := by
  unfold core.engine.Engine.awaits
  rw [todo_next _ h, bind_ok']
  cases todos self.todo with
  | nil => exact T.ok rfl
  | cons t ts => cases t <;> exact T.ok rfl

def Refuses : core.input.Awaits → core.input.Input → Prop
  | .Nothing, _ => False
  | .Drawing _, .Drawn _ => False
  | .Drawing _, _ => True
  | .Answer, .Answered => False
  | .Answer, .Act _ => False
  | .Answer, _ => True

/-- What an input may make the engine tell. -/
def Says (self : core.engine.Engine) : core.input.Input → core.input.Effect → Prop
  | .Act _ => May NoCommand (fun _ _ => True)
  | .Tick | .Drawn _ | .Answered => May NoCommand NoSave
  | i => May (UserMay self i) (MaySave self.view.fields.val)
def KeepsView : core.input.Input → Prop
  | .Act _ | .Drawn _ => False
  | _ => True

/-- Nothing was to do, and nothing happens. -/
def Idle (self : core.engine.Engine) (now : Std.U64) (y : core.engine.Engine) : Prop :=
  ∃ l n, n.val = max self.now.val now.val ∧ todos self.todo = [] ∧ todos self.after = [] ∧ y = { self with just_left := l, now := n }

/-- The first part of a step, before the engine does what is left to do. -/
def Start (q : Prop) (self : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (y : core.engine.Engine) : Prop :=
  match i with
  | .Tick => todos self.todo = [] ∧ todos self.after = [] ∧ ∃ l T, y = { self with just_left := l, todo := T } ∧ todos T = [.Until now]
  | .Drawn v => Idle self now y ∨ ∃ l n T s, n.val = max self.now.val now.val ∧ todos self.todo = .Drawing s :: todos T ∧ Inv q y ∧ Tidy y ∧ Looks v y.view ∧
      Did False True none (May NoCommand NoSave) { self with just_left := l, now := n, todo := T } y
  | .Answered => Idle self now y ∨ ∃ l n T, n.val = max self.now.val now.val ∧ todos self.todo = .Answer :: todos T ∧ y = { self with just_left := l, now := n, todo := T }
  | .Act _ => ∃ l n, n.val = max self.now.val now.val ∧ Acted q { self with just_left := l, now := n } y
  | i => ∃ l n, n.val = max self.now.val now.val ∧ todos self.todo = [] ∧ todos self.after = [] ∧ Ran q (UserMay self i) { self with just_left := l, now := n } y ∧
      ∃ hd, core.engine.Engine.user { self with just_left := l, now := n } i = ok (hd, y)

/-- How the engine is between two steps. -/
structure Ready (q : Prop) (e : core.engine.Engine) : Prop where
  inv : Inv q e
  loose : Loose e
  rest : AtRest e
  out : e.out.val = []

/-- One step. -/
def Hands (q : Prop) (J : core.engine.Engine → Prop) (self : core.engine.Engine) (now : Std.U64) (i : core.input.Input)
    (r : core.engine.Outcome × core.engine.Engine) : Prop :=
  r.1.awaits = waitsFor (todos r.2.todo) ∧
    ((Refuses (waitsFor (todos self.todo)) i ∧ r.1.handled = .NotNow ∧ r.1.effects = self.out ∧
        ∃ n : Std.U64, n.val = max self.now.val now.val ∧ r.2 = { self with now := n, out := alloc.vec.Vec.new _ }) ∨
      (¬ Refuses (waitsFor (todos self.todo)) i ∧ r.1.handled ≠ .NotNow ∧ ∃ x, AtRest x ∧ r.1.effects = x.out ∧
        r.2 = { x with out := alloc.vec.Vec.new _ } ∧ J x ∧ Flow q (KeepsView i) (Says self i) self x))

theorem Frame.base {k : Prop} {a a' b : core.engine.Engine} (h : FrameOf k True (still a') (still b)) (h1 : a'.panel = a.panel) (h2 : a'.view = a.view) :
    Frame k False a b where
  panel := h.panel.trans h1
  now h := h.elim
  busy h := h.elim
  view hk := by have := h.view hk; simp only [still, h2] at this; exact this
  fields hk := by have := h.fields hk; simp only [still, h2] at this; exact this
  commands hk := by have := h.commands hk; simp only [still, h2] at this; exact this

theorem flow_of_did {q k n C} {a a' b : core.engine.Engine} (h1 : Inv q b) (h2 : Loose b) (h3 : Did k True n C a' b)
    (hp : a'.panel = a.panel) (hv : a'.view = a.view) (ho : a'.out = a.out) : Flow q k C a b := by
  refine ⟨h1, h2, ?_, ?_⟩
  · rcases h3 with h3 | h3
    · exact Frame.base h3.frame hp hv
    · exact Frame.base h3.frame hp hv
  · obtain ⟨ys, h4, h5⟩ := Told.did h3
    exact ⟨ys, by rw [h4, ho], h5⟩

theorem waits_nothing {e : core.engine.Engine} (h : AtRest e) (hw : waitsFor (todos e.todo) = .Nothing) : todos e.todo = [] ∧ todos e.after = [] := by
  rcases h with h | ⟨t, ts, h1, h2⟩
  · exact h
  · rw [h1] at hw; cases t <;> simp_all [Waits, waitsFor]
theorem Loose.rests {e : core.engine.Engine} (h : Loose e) (hw : ∀ s, waitsFor (todos e.todo) ≠ .Drawing s) (hr : AtRest e) : Tidy e := by
  rcases h with h | ⟨-, t, ts, h1, h2⟩
  · exact h
  · rcases hr with hr | ⟨t', ts', h3, h4⟩
    · rw [hr.1] at h1; cases h1
    · rw [h1] at h3; cases h3; rw [h1] at hw
      cases t <;> simp_all [Waits, waitsFor, Mends]
      exact absurd rfl (hw _)

theorem core.engine.Engine.handle.sp {q : Prop} {J : core.engine.Engine → Prop} (hJ : Kept q J) (self : core.engine.Engine) (now : Std.U64)
    (i : core.input.Input) (h : Ready q self) (hq : q → ∀ v, i = .Drawn v → ∀ f ∈ v.fields.val, f.waits = true → f.saving = true)
    (h0 : ∀ y, Start q self now i y → J y) :
    T True (core.engine.Engine.handle self now i) (Hands q J self now i) := by
  have hi := h.inv
  -- What follows once the first part of the step is done.
  have over : ∀ (y : core.engine.Engine) (hd : core.input.Handled), hd ≠ .NotNow → ¬ Refuses (waitsFor (todos self.todo)) i → Start q self now i y →
      Flow q (KeepsView i) (Says self i) self y →
      T True (core.engine.Engine.go_on y) (fun x => AtRest x ∧ J x ∧ Flow q (KeepsView i) (Says self i) self x) := by
    intro y hd h1 h2 h3 h4
    refine T.mono (core.engine.Engine.go_on.sp ?_ hJ self y h4 (h0 y h3)) (fun x _ hx => ⟨hx.2.2, hx.2.1, hx.1⟩)
    intro e he
    cases i <;> first | exact he | exact May.mono (fun _ h => h.elim) (fun _ _ h => h.elim) e he
  unfold core.engine.Engine.handle
  have k1 : ∃ n : Std.U64, n.val = max self.now.val now.val ∧ (if now > self.now then ok now else ok self.now : Result Std.U64) = ok n := by
    split
    · exact ⟨now, by scalar_tac, rfl⟩
    · exact ⟨self.now, by scalar_tac, rfl⟩
  obtain ⟨n, hn, k1⟩ := k1
  rw [k1]
  refine T.bind (Q := fun n => n.val = max self.now.val now.val) (T.ok hn) ?_
  clear k1 hn
  rintro n - hn
  refine T.bind (T.of (core.engine.Engine.awaits.sp { self with now := n } hi.todoOk)) ?_
  rintro a - rfl
  dsimp only
  have hrest := h.rest
  have hloose := h.loose
  refine T.bind (Q := fun b => b = true ↔ waitsFor (todos self.todo) = .Nothing) ?_ ?_
  · cases waitsFor (todos self.todo) <;> exact T.ok (by simp)
  rintro b - hb
  refine T.bind (Q := fun l => waitsFor (todos self.todo) ≠ .Nothing → l = self.just_left) ?_ ?_
  · split
    · rename_i h1; exact T.ok (fun h2 => absurd (hb.1 h1) h2)
    · exact T.ok (fun _ => rfl)
  rintro l - hl
  refine T.bind (T.of (core.engine.Engine.awaits.sp { self with just_left := l, now := n } hi.todoOk)) ?_
  rintro a - rfl
  dsimp only
  have hs : Inv q { self with just_left := l, now := n } := by inv
  refine T.bind (Q := fun r : core.engine.Engine × core.input.Handled => TodoOk r.1.todo ∧
      ((Refuses (waitsFor (todos self.todo)) i ∧ r.2 = .NotNow ∧ r.1 = { self with now := n }) ∨
      (¬ Refuses (waitsFor (todos self.todo)) i ∧ r.2 ≠ .NotNow ∧ AtRest r.1 ∧ J r.1 ∧ Flow q (KeepsView i) (Says self i) self r.1))) ?_ ?_
  swap
  · rintro ⟨x, hd⟩ - ⟨h1, h2⟩
    dsimp only at h1 h2
    simp only [uncurry_any, core.mem.swap]
    refine T.bind (T.of (core.engine.Engine.awaits.sp _ h1)) ?_
    rintro a - rfl
    refine T.ok ⟨rfl, ?_⟩
    rcases h2 with ⟨h2, h3, rfl⟩ | ⟨h2, h3, h4, h5, h6⟩
    · exact Or.inl ⟨h2, h3, rfl, n, hn, rfl⟩
    · exact Or.inr ⟨h2, h3, x, h4, rfl, rfl, h5, h6⟩
  have over' : ∀ (y : core.engine.Engine) (hd : core.input.Handled), hd ≠ .NotNow → ¬ Refuses (waitsFor (todos self.todo)) i → Start q self now i y →
      Flow q (KeepsView i) (Says self i) self y → T True (core.engine.Engine.go_on y >>= fun x => ok (x, hd)) (fun r => TodoOk r.1.todo ∧
      ((Refuses (waitsFor (todos self.todo)) i ∧ r.2 = .NotNow ∧ r.1 = { self with now := n }) ∨
      (¬ Refuses (waitsFor (todos self.todo)) i ∧ r.2 ≠ .NotNow ∧ AtRest r.1 ∧ J r.1 ∧ Flow q (KeepsView i) (Says self i) self r.1))) := by
    intro y hd h1 h2 h3 h4
    refine T.bind (over y hd h1 h2 h3 h4) ?_
    rintro x - ⟨h5, h6, h7⟩
    exact T.ok ⟨h7.1.todoOk, Or.inr ⟨h2, h1, h5, h6, h7⟩⟩
  have acts : ∀ a, i = .Act a → ¬ Refuses (waitsFor (todos self.todo)) i → Tidy self →
      T True (core.engine.act.Engine.act { self with just_left := l, now := n } a >>= fun y => core.engine.Engine.go_on y >>= fun x => ok (x, core.input.Handled.Used)) (fun r => TodoOk r.1.todo ∧
      ((Refuses (waitsFor (todos self.todo)) i ∧ r.2 = .NotNow ∧ r.1 = { self with now := n }) ∨
      (¬ Refuses (waitsFor (todos self.todo)) i ∧ r.2 ≠ .NotNow ∧ AtRest r.1 ∧ J r.1 ∧ Flow q (KeepsView i) (Says self i) self r.1))) := by
    rintro a rfl hr ht
    refine T.bind (core.engine.act.Engine.act.sp q _ a hs ht) ?_
    intro y _ hy
    exact over' y _ (by simp) hr ⟨l, n, hn, hy⟩ (flow_of_did hy.1 hy.2.2.1 hy.2.1 rfl rfl rfl)
  cases hw : waitsFor (todos self.todo) with
  | Nothing =>
    obtain ⟨h1, h2⟩ := waits_nothing hrest hw
    have ht : Tidy self := hloose.rests (by simp [hw]) hrest
    rw [hw] at over' acts
    have users : ∀ (hu : ∀ y, Ran q (UserMay self i) { self with just_left := l, now := n } y → (∃ hd, core.engine.Engine.user { self with just_left := l, now := n } i = ok (hd, y)) → Start q self now i y)
        (hsay : Says self i = May (UserMay self i) (MaySave self.view.fields.val)),
        T True (core.engine.Engine.user { self with just_left := l, now := n } i >>= fun p => p |> fun (hd, y) => core.engine.Engine.go_on y >>= fun x => ok (x, hd)) (fun r => TodoOk r.1.todo ∧
        ((Refuses .Nothing i ∧ r.2 = .NotNow ∧ r.1 = { self with now := n }) ∨
        (¬ Refuses .Nothing i ∧ r.2 ≠ .NotNow ∧ AtRest r.1 ∧ J r.1 ∧ Flow q (KeepsView i) (Says self i) self r.1))) := by
      intro hu hsay
      refine T.bind (core.engine.Engine.user.sp q _ i hs ht) ?_
      rintro ⟨hd, y⟩ hu1 ⟨h3, h4⟩
      dsimp only at h3 h4
      have h4 : Ran q (UserMay self i) { self with just_left := l, now := n } y := by
        cases i <;> exact h4
      exact over' y hd h3 (fun h => h) (hu y h4 ⟨hd, hu1⟩) (by
        rw [hsay]
        exact flow_of_did h4.1 h4.2.2 (h4.2.1.imp (fun h => CalmOf.mono h (fun _ => trivial) id (fun _ h => h) (fun _ h => h)) (fun h => HaltOf.mono h (fun _ => trivial) id (fun _ h => h))) rfl rfl rfl)
    cases i
    case Tick =>
      dsimp only
      refine T.bind (core.engine.stack.Todo.push.sp _ _ hi.todoOk) ?_
      rintro T' - ⟨h3, h4⟩
      rw [h1] at h4
      refine over' _ _ (by simp) (fun h => h) ⟨h1, h2, l, T', rfl, h4⟩ ⟨by inv, Or.inl ht, Frame.base (FrameOf.refl _ True (still self)) rfl rfl, Told.refl _ _⟩
    case Act a => exact acts a rfl (fun h => h) ht
    case Drawn v =>
      dsimp only; unfold core.engine.Engine.user; dsimp only; simp only [bind_ok', uncurry_any]
      exact over' _ .Used (by simp) (fun h => h) (Or.inl ⟨l, n, hn, h1, h2, rfl⟩) ⟨hs, Or.inl ht, Frame.base (a' := { self with just_left := l, now := n }) (FrameOf.refl _ True _) rfl rfl, Told.refl _ _⟩
    case Answered =>
      dsimp only; unfold core.engine.Engine.user; dsimp only; simp only [bind_ok', uncurry_any]
      exact over' _ .Used (by simp) (fun h => h) (Or.inl ⟨l, n, hn, h1, h2, rfl⟩) ⟨hs, Or.inl ht, Frame.base (a' := { self with just_left := l, now := n }) (FrameOf.refl _ True _) rfl rfl, Told.refl _ _⟩
    all_goals exact users (fun y hy hu => ⟨l, n, hn, h1, h2, hy, hu⟩) rfl
  | Drawing s =>
    obtain ⟨ts, h1⟩ : ∃ ts, todos self.todo = .Drawing s :: ts := by
      cases h1 : todos self.todo with
      | nil => rw [h1] at hw; cases hw
      | cons t ts => rw [h1] at hw; cases t <;> simp_all [waitsFor]
    have hl := hl (by simp [hw])
    subst hl
    rw [hw] at over'
    cases i
    case Drawn v =>
      dsimp only
      refine T.bind (T.of (core.engine.stack.Todo.pop.sp _ hi.todoOk)) ?_
      rintro ⟨o, T'⟩ - ⟨h3, h4, h5⟩
      dsimp only at h3 h4 h5
      simp only [uncurry_any]
      rw [h1] at h5
      refine T.bind (core.engine.draw.Engine.drawn.sp q { self with just_left := self.just_left, now := n, todo := T' } s v (by inv) (fun hh => hq hh v rfl)) ?_
      rintro y - ⟨h6, h7, h8, h9⟩
      exact over' _ _ (by simp) (fun h => h) (Or.inr ⟨_, n, T', s, hn, by rw [h1, h5]; rfl, h6, h8, h9, h7⟩) (flow_of_did h6 (Or.inl h8) h7 rfl rfl rfl)
    all_goals exact T.ok ⟨hi.todoOk, Or.inl ⟨trivial, rfl, rfl⟩⟩
  | Answer =>
    obtain ⟨ts, h1⟩ : ∃ ts, todos self.todo = .Answer :: ts := by
      cases h1 : todos self.todo with
      | nil => rw [h1] at hw; cases hw
      | cons t ts => rw [h1] at hw; cases t <;> simp_all [waitsFor]
    have hl := hl (by simp [hw])
    subst hl
    have ht : Tidy self := hloose.rests (by simp [hw]) hrest
    rw [hw] at over' acts
    cases i
    case Answered =>
      dsimp only
      refine T.bind (T.of (core.engine.stack.Todo.pop.sp _ hi.todoOk)) ?_
      rintro ⟨o, T'⟩ - ⟨h3, h4, h5⟩
      dsimp only at h3 h4 h5
      simp only [uncurry_any]
      rw [h1] at h5
      exact over' _ _ (by simp) (fun h => h) (Or.inr ⟨_, n, T', hn, by rw [h1, h5]; rfl, rfl⟩) ⟨by inv, Or.inl ht, Frame.base (a' := { self with just_left := self.just_left, now := n, todo := T' }) (FrameOf.refl _ True _) rfl rfl, Told.refl _ _⟩
    case Act a => exact acts a rfl (fun h => h) ht
    all_goals exact T.ok ⟨hi.todoOk, Or.inl ⟨trivial, rfl, rfl⟩⟩

/-! ## Eng18a -/

theorem vec_eq {α : Type} {a b : alloc.vec.Vec α} (h : a.val = b.val) : a = b := alloc.vec.Vec.ext a b h

theorem core.engine.Engine.new.sp (q : Prop) (p : core.view.Panel) :
    T True (core.engine.Engine.new p) (Ready q) := by
  unfold core.engine.Engine.new core.engine.stack.Todo.new core.engine.blank core.memory.Memory.new
  have h0 : TodoOk { slots := alloc.vec.Vec.new core.engine.Then, count := 0#usize } := by simp [TodoOk]
  have h1 : todos { slots := alloc.vec.Vec.new core.engine.Then, count := 0#usize } = [] := by simp [todos]
  refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
  intro o _ _
  simp only [bind_ok', lift_eq]
  refine T.bind (core.engine.stack.Todo.push.sp _ _ h0) ?_
  rintro t - ⟨h2, h3⟩
  rw [h1] at h3
  refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
  intro s _ _
  refine T.ok ?_
  constructor
  · constructor <;> first | exact h2 | exact h0 | simp
  · exact Or.inl (fun _ => ⟨rfl, rfl⟩)
  · exact Or.inr ⟨_, _, h3, trivial⟩
  · rfl

/-- What the caller hands in shows nothing as waiting that is not saved. -/
def Fair (q : Prop) (i : core.input.Input) : Prop := q → ∀ v, i = .Drawn v → ∀ f ∈ v.fields.val, f.waits = true → f.saving = true

theorem Hands.ready {q J self now i r} (h : Ready q self) (hr : Hands q J self now i r) : Ready q r.2 := by
  obtain ⟨-, ⟨-, -, -, n, -, h1⟩ | ⟨-, -, x, h1, -, h2, -, h3, h4, -⟩⟩ := hr
  · rw [h1]; exact ⟨by have := h.inv; inv, h.loose, h.rest, rfl⟩
  · rw [h2]; exact ⟨h3, h4, h1, rfl⟩

theorem step_hands {q self now i r} (h : Ready q self) (hi : Fair q i) (he : core.engine.Engine.handle self now i = ok r) :
    Hands q (fun _ => True) self now i r := by
  rcases core.engine.Engine.handle.sp (Kept.any q) self now i h hi (fun _ _ => trivial) with ⟨v, h1, h2⟩ | ⟨-, h1⟩
  · rw [he] at h1; rw [Result.ok.injEq] at h1; rw [h1]; exact h2
  · rw [he] at h1; exact absurd h1 (by simp)

theorem ReachBy.ready {q : Prop} {fit p e} (hf : ∀ i, fit i → Fair q i) (h : ReachBy fit p e) : Ready q e := by
  induction h with
  | new e h =>
    rcases core.engine.Engine.new.sp q p with ⟨v, h1, h2⟩ | ⟨-, h1⟩
    · rw [h] at h1; rw [Result.ok.injEq] at h1; rw [h1]; exact h2
    · rw [h] at h1; exact absurd h1 (by simp)
  | step e e' now i o h1 h2 h3 ih => exact Hands.ready ih (step_hands ih (hf i h2) h3)
theorem Reach.ready {e} (h : Reach e) : Ready False e := by
  obtain ⟨p, h⟩ := h
  exact h.ready (fun _ _ h => h.elim)
theorem Ready.awaits {q e} (h : Ready q e) : core.engine.Engine.awaits e = ok (waitsFor (todos e.todo)) := by
  rcases core.engine.Engine.awaits.sp e h.inv.todoOk with ⟨v, h1, h2⟩ | ⟨h, -⟩
  · rw [h1, h2]
  · exact h.elim
theorem Rest.ready {e} (h : Rest e) : Ready False e ∧ waitsFor (todos e.todo) = .Nothing ∧ todos e.todo = [] ∧ todos e.after = [] ∧ Tidy e := by
  have h1 := h.1.ready
  have h2 := h.2
  rw [h1.awaits, Result.ok.injEq] at h2; have hh := h2
  obtain ⟨h3, h4⟩ := waits_nothing h1.rest hh
  exact ⟨h1, hh, h3, h4, h1.loose.rests (by simp [hh]) h1.rest⟩

theorem contract_kit_step_total :
    ∀ (e : core.engine.Engine) (now : Std.U64) (i : core.input.Input), Reach e →
      (∃ o e', core.engine.Engine.handle e now i = ok (o, e')) ∨
        core.engine.Engine.handle e now i = fail .maximumSizeExceeded := by
  intro e now i h
  rcases core.engine.Engine.handle.sp (Kept.any False) e now i h.ready (fun h => h.elim) (fun _ _ => trivial) with ⟨v, h1, h2⟩ | ⟨-, h1⟩
  · exact Or.inl ⟨v.1, v.2, h1⟩
  · exact Or.inr h1

theorem contract_kit_step_awaits :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
      core.engine.Engine.handle e now i = ok (o, e') → core.engine.Engine.awaits e' = ok o.awaits := by
  intro e e' now i o h he
  have h1 := step_hands h.ready (fun h => h.elim) he
  rw [(Hands.ready h.ready h1).awaits, h1.1]

theorem contract_kit_step_not_now :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
      core.engine.Engine.handle e now i = ok (o, e') → o.handled = .NotNow →
        o.effects.val = [] ∧ e' = AtTime e now := by
  intro e e' now i o h he hn
  obtain ⟨-, ⟨-, -, h1, n, h2, h3⟩ | ⟨-, h1, -⟩⟩ := step_hands h.ready (fun h => h.elim) he
  · have h0 := h.ready.out
    dsimp only at h1 h3
    refine ⟨by rw [h1]; exact h0, ?_⟩
    rw [h3]; unfold AtTime
    congr 1
    · split <;> exact UScalar.eq_of_val_eq (by scalar_tac)
    · exact vec_eq (by rw [h0]; rfl)
  · exact absurd hn h1

theorem contract_kit_step_when :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
      core.engine.Engine.handle e now i = ok (o, e') →
        (o.handled = .NotNow ↔
          ((∃ s, core.engine.Engine.awaits e = ok (.Drawing s)) ∧ ¬ ∃ view, i = .Drawn view) ∨
          (core.engine.Engine.awaits e = ok .Answer ∧ i ≠ .Answered ∧ ¬ ∃ a, i = .Act a)) := by
  intro e e' now i o h he
  obtain ⟨-, h1⟩ := step_hands h.ready (fun h => h.elim) he
  rw [h.ready.awaits]
  have h2 : o.handled = .NotNow ↔ Refuses (waitsFor (todos e.todo)) i := by
    rcases h1 with ⟨h2, h3, -⟩ | ⟨h2, h3, -⟩
    · exact ⟨fun _ => h2, fun _ => h3⟩
    · exact ⟨fun h => absurd h h3, fun h => absurd h h2⟩
  rw [h2]
  cases waitsFor (todos e.todo) <;> cases i <;> simp [Refuses]

theorem asks_caller (x : core.input.Effect) : AsksCaller x ↔ Asks x := by
  cases x <;> simp [AsksCaller, Asks, core.input.Effect.needs_answer]

theorem contract_kit_step_one_question :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (o : core.engine.Outcome), Reach e →
      core.engine.Engine.handle e now i = ok (o, e') →
        (∀ (k : Nat) (x : core.input.Effect), k + 1 < o.effects.val.length → o.effects.val[k]? = some x → ¬ AsksCaller x) ∧
        (∀ s, o.effects.val.getLast? = some (.Show s) → o.awaits = .Drawing s) ∧
        (∀ x, o.effects.val.getLast? = some x → core.input.Effect.needs_answer x = ok true → o.awaits = .Answer) := by
  intro e e' now i o h he
  obtain ⟨h0, h1⟩ := step_hands h.ready (fun h => h.elim) he
  have ho := h.ready.out
  dsimp only at h0 h1
  rcases h1 with ⟨-, -, h2, -⟩ | ⟨-, -, x, -, h2, h3, -, -, -, -, ys, h4, h5⟩
  · rw [h2, ho]; simp
  · rw [ho, List.nil_append] at h4
    rw [h2, h4, h0, h3]
    rcases h5 with h5 | ⟨xs, z, t, ts, rfl, h5, h6, h7, h8, h9⟩
    · refine ⟨fun k x _ hx hy => (h5 x (List.mem_of_getElem? hx)).1 ((asks_caller x).1 hy), fun s hs => ?_, fun x hs hy => ?_⟩
      · exact absurd trivial (h5 _ (List.mem_of_getLast? hs)).1
      · refine absurd ?_ (h5 _ (List.mem_of_getLast? hs)).1
        cases x <;> simp_all [Asks, core.input.Effect.needs_answer]
    · refine ⟨fun k x hk hx hy => ?_, fun s hs => ?_, fun x hs hy => ?_⟩
      · rw [List.getElem?_append_left (by simp at hk; omega)] at hx
        exact (h5 x (List.mem_of_getElem? hx)).1 ((asks_caller x).1 hy)
      · simp at hs; subst hs; dsimp only; rw [h8]
        cases t <;> simp_all [Meets, waitsFor, Asks]
      · simp at hs; subst hs; dsimp only; rw [h8]
        cases z <;> cases t <;> simp_all [Meets, waitsFor, Asks, core.input.Effect.needs_answer]

/-! ## Eng18b -/

theorem contract_kit_focus_one :
    ∀ (e : core.engine.Engine), Rest e → e.focus ≠ .Field → e.field = none ∧ e.edit = none := by
  intro e h
  exact h.ready.2.2.2.2

theorem contract_kit_focus_exists :
    ∀ (e : core.engine.Engine), Rest e →
      (∀ k, e.field = some k → k.val < e.view.fields.val.length) ∧
      (∀ r, e.selected = some r → ∃ x ∈ e.view.rows.val, x.id = r) := by
  intro e h
  exact ⟨h.ready.1.inv.fieldIn, h.ready.1.inv.rowIn⟩

theorem contract_kit_focus_edit :
    ∀ (e : core.engine.Engine), Rest e → e.edit ≠ none →
      e.focus = .Field ∧ ∃ k f, e.field = some k ∧ e.view.fields.val[k.val]? = some f ∧ ∀ on, f.control ≠ .Switch on := by
  intro e h he
  refine ⟨Classical.byContradiction (fun hn => he (h.ready.2.2.2.2 hn).2), ?_⟩
  obtain ⟨k, f, h1, h2, h3⟩ := h.ready.1.inv.editOk he
  exact ⟨k, f, h1, h2, fun on hon => by rw [hon] at h3; simp [isSwitch] at h3⟩

theorem contract_kit_focus_stop :
    ∀ (e : core.engine.Engine) (forward : Bool), Reach e →
      ∃ r, core.engine.focus.Engine.step e forward = ok r ∧
        (∀ k, r = some k → core.engine.focus.Engine.is_stop e k = ok true ∧
          ∃ f, e.view.fields.val[k.val]? = some f ∧ (f.saving = false ∨ e.field = some k)) ∧
        (r = none → ∀ k f, core.engine.focus.Engine.is_stop e k = ok true → e.view.fields.val[k.val]? = some f →
          f.saving = true) := by
  intro e fwd h
  rcases core.engine.focus.Engine.step.sp e fwd with ⟨r, h1, h2, h3⟩ | ⟨h, -⟩
  · refine ⟨r, h1, fun k hk => ?_, h3⟩
    obtain ⟨h4, h5, h6⟩ := h2 k hk
    refine ⟨h4, e.view.fields.val[k.val], by simp [h5], ?_⟩
    exact h6.imp (fun h => h _ (by simp [h5])) id
  · exact h.elim

theorem contract_kit_save_one_by_one :
    ∀ (e : core.engine.Engine), Rest e → e.panel.single = true →
      ∀ (i j : Nat) (a b : core.memory.OnItsWay), i ≠ j →
        e.memory.busy.val[i]? = some a → e.memory.busy.val[j]? = some b →
          a.until.val ≤ b.queued_until.val ∨ b.until.val ≤ a.queued_until.val := by
  intro e h
  exact h.ready.1.inv.apartOk

theorem contract_kit_save_waits :
    ∀ (p : core.view.Panel) (e : core.engine.Engine), ReachBy DrawnQuiet p e →
      ∀ f ∈ e.view.fields.val, f.waits = true → f.saving = true := by
  intro p e h
  have h1 : Ready True e := h.ready (by
    rintro i hi - v rfl f hf hw
    have := (hi f hf).2; rw [this] at hw; cases hw)
  exact h1.inv.waitsOk trivial

/-- After the first step of what the user did, nothing more is run or saved. -/
theorem Turn.rest {now e i es e'} (h : Turn AnyDrawing NoAct now e i es e') : ∀ {q : Prop}, Ready q e → ¬ q → i = .Answered ∨ (∃ v, i = .Drawn v) →
    ∀ x ∈ es, May NoCommand NoSave x := by
  have first : ∀ {q : Prop} {e e1 : core.engine.Engine} {i o}, Ready q e → ¬ q → i = .Answered ∨ (∃ v, i = .Drawn v) → core.engine.Engine.handle e now i = ok (o, e1) →
      Ready q e1 ∧ ∀ x ∈ o.effects.val, May NoCommand NoSave x := by
    intro q e e1 i o hr hq hi he
    have h1 := step_hands hr (fun h => absurd h hq) he
    refine ⟨Hands.ready hr h1, ?_⟩
    have hs : Says e i = May NoCommand NoSave := by rcases hi with rfl | ⟨v, rfl⟩ <;> rfl
    obtain ⟨-, ⟨-, -, h2, -⟩ | ⟨-, -, x, -, h2, h3, -, -, -, -, ys, h4, h5⟩⟩ := h1
    · dsimp only at h2; rw [h2, hr.out]; simp
    · dsimp only at h2; rw [h2, h4, hr.out, List.nil_append]
      rw [hs] at h5
      rcases h5 with h5 | ⟨xs, z, t, ts, rfl, h5, h6, h7, h8, h9⟩
      · exact fun x hx => (h5 x hx).2
      · intro x hx; rcases List.mem_append.1 hx with hx | hx
        · exact (h5 x hx).2
        · simp at hx; subst hx; exact h7
  induction h with
  | last e e' i o h1 h2 => intro q hr hq hi; exact (first hr hq hi h1).2
  | drawn e e1 e' i o s view es _ h1 h2 h3 ih =>
    intro q hr hq hi x hx
    obtain ⟨h4, h5⟩ := first hr hq hi h1
    rcases List.mem_append.1 hx with hx | hx
    · exact h5 x hx
    · exact ih h4 hq (Or.inr ⟨_, rfl⟩) x hx
  | answered e e1 e' i o es h1 h2 h3 ih =>
    intro q hr hq hi x hx
    obtain ⟨h4, h5⟩ := first hr hq hi h1
    rcases List.mem_append.1 hx with hx | hx
    · exact h5 x hx
    · exact ih h4 hq (Or.inl rfl) x hx
  | acted e e1 e' i o a es h => exact h.elim

/-- What a turn of the user can run and save. -/
theorem Turn.user {now e i es e'} (h : Turn AnyDrawing NoAct now e i es e') (hr : Rest e) (hu : User i) :
    ∀ x ∈ es, May (UserMay e i) (MaySave e.view.fields.val) x := by
  have hs : Says e i = May (UserMay e i) (MaySave e.view.fields.val) := by cases i <;> first | exact hu.elim | rfl
  have hw := hr.ready.1
  have first : ∀ {e1 : core.engine.Engine} {o}, core.engine.Engine.handle e now i = ok (o, e1) →
      Ready False e1 ∧ ∀ x ∈ o.effects.val, May (UserMay e i) (MaySave e.view.fields.val) x := by
    intro e1 o he
    have h1 := step_hands hw (fun h => h.elim) he
    refine ⟨Hands.ready hw h1, ?_⟩
    obtain ⟨-, ⟨-, -, h2, -⟩ | ⟨-, -, x, -, h2, h3, -, -, -, -, ys, h4, h5⟩⟩ := h1
    · dsimp only at h2; rw [h2, hw.out]; simp
    · dsimp only at h2; rw [h2, h4, hw.out, List.nil_append]
      rw [hs] at h5
      rcases h5 with h5 | ⟨xs, z, t, ts, rfl, h5, h6, h7, h8, h9⟩
      · exact fun x hx => (h5 x hx).2
      · intro x hx; rcases List.mem_append.1 hx with hx | hx
        · exact (h5 x hx).2
        · simp at hx; subst hx; exact h7
  have wide : ∀ x, May NoCommand NoSave x → May (UserMay e i) (MaySave e.view.fields.val) x := May.mono (fun _ h => h.elim) (fun _ _ h => h.elim)
  cases h with
  | last _ _ _ o h1 h2 => exact (first h1).2
  | drawn _ e1 _ _ o s view es _ h1 h2 h3 =>
    intro x hx; rcases List.mem_append.1 hx with hx | hx
    · exact (first h1).2 x hx
    · exact wide x (Turn.rest h3 (first h1).1 id (Or.inr ⟨_, rfl⟩) x hx)
  | answered _ e1 _ _ o es h1 h2 h3 =>
    intro x hx; rcases List.mem_append.1 hx with hx | hx
    · exact (first h1).2 x hx
    · exact wide x (Turn.rest h3 (first h1).1 id (Or.inl rfl) x hx)
  | acted _ _ _ _ _ _ _ h => exact h.elim

theorem same_of_nodup {α : Type} {g : α → U32} {l : List α} (h : (l.map g).Nodup) {a b : α} (ha : a ∈ l) (hb : b ∈ l) (he : g a = g b) : a = b := by
  induction l with
  | nil => simp at ha
  | cons c l ih =>
    simp only [List.map_cons, List.nodup_cons, List.mem_map] at h
    rcases List.mem_cons.1 ha with ha1 | ha1 <;> rcases List.mem_cons.1 hb with hb1 | hb1
    · rw [ha1, hb1]
    · exact absurd ⟨b, hb1, by rw [← he, ha1]⟩ h.1
    · exact absurd ⟨a, ha1, by rw [he, hb1]⟩ h.1
    · exact ih h.2 ha1 hb1

theorem contract_kit_command_asleep :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
      CommandsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
        ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
          (∀ d ∈ e.view.commands.val, d.id = id → d.asleep = false) := by
  intro e e' now i es h hd hu ht id on hc
  have h1 : UserMay e i id := ht.user h hu _ hc
  obtain ⟨c, h2, h3, h4⟩ : Awake e.view.commands.val id := by
    cases i <;> first | exact h1.elim | exact h1 | skip
    obtain ⟨c, h2, h3, h4, -⟩ := h1.1
    exact ⟨c, h2, h3, h4⟩
  exact ⟨c, h2, h3, fun d hd1 hd2 => by rw [same_of_nodup hd hd1 h2 (hd2.trans h3.symm)]; exact h4⟩

theorem contract_kit_command_question :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
      CommandsDiffer e → Asking e → Turn AnyDrawing NoAct now e (.Key press) es e' →
        ∀ id on, .Command id on ∈ es → ∃ c ∈ e.view.commands.val, c.id = id ∧
          (∀ d ∈ e.view.commands.val, d.id = id → d.place = .Question) := by
  intro e e' now p es h hd ha ht id on hc
  have h1 : UserMay e (.Key p) id := ht.user h trivial _ hc
  obtain ⟨c, h2, h3, h4, h5⟩ := h1.1
  exact ⟨c, h2, h3, fun d hd1 hd2 => by rw [same_of_nodup hd hd1 h2 (hd2.trans h3.symm)]; exact h5 ha⟩

theorem contract_kit_command_two_presses :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect), Rest e →
      CommandsDiffer e → ¬ Asking e → core.engine.focus.Engine.page_seen e = ok false →
        press.alt = true ∨ press.ctrl = true → (∃ letter, press.key = .Char letter) →
          Turn AnyDrawing NoAct now e (.Key press) es e' →
            ∀ id on, .Command id on ∈ es → ∀ c ∈ e.view.commands.val, c.id = id → OnPage c.place →
              c.primary = true ∨ c.direct = true := by
  intro e e' now p es h hd ha hs hp hk ht id on hc d hd1 hd2 hd3
  have h1 : UserMay e (.Key p) id := ht.user h trivial _ hc
  obtain ⟨c, h2, h3, h4, h5, h6⟩ := h1.2 hp hk
  have h7 := same_of_nodup hd hd1 h2 (hd2.trans h3.symm)
  subst h7
  refine h6 (Classical.byContradiction ha) hs ?_
  cases hh : d.place <;> rw [hh] at hd3 <;> first | exact hd3.elim | trivial

theorem put_right {f g : core.field.Field} {v : core.field.Value} (h1 : KeepsField f g) (h2 : core.field.Control.value g.control = ok v)
    (h3 : core.field.Field.wrong g = ok false) :
    ∃ c, core.field.Control.put f.control v = ok c ∧ core.field.Field.wrong { f with control := c } = ok false := by
  obtain ⟨-, -, -, -, h4, h5, -⟩ := h1
  obtain ⟨c, h6, h7⟩ | ⟨h, -⟩ := core.field.Control.put.sp f.control v
  swap
  · exact h.elim
  refine ⟨c, h6, ?_⟩
  have h8 := h7.switch
  unfold core.field.Field.wrong at h3 ⊢
  dsimp only at h3 ⊢
  have easy : core.field.Control.judges g.control = ok false → core.field.Control.judges c = ok false →
      (do let b ← core.field.Control.judges c; if b = true then core.field.Control.wrong c else ok f.marked_wrong) = ok false := by
    intro a1 a2
    rw [a1] at h3; rw [a2]
    simp only [bind_ok', Bool.false_eq_true, if_false] at h3 ⊢
    rw [← h4]; exact h3
  cases hc : f.control <;> rw [hc] at h5 h6 h7 <;> simp only [KeepsControl] at h5 h7
  case Number a min max step =>
    obtain ⟨x, h5⟩ := h5
    rw [h5] at h2 h3
    simp only [core.field.Control.value, Result.ok.injEq] at h2
    subst h2
    simp only [core.field.Control.put, Result.ok.injEq] at h6
    rw [← h6, ← h4]; exact h3
  case Address a held typed =>
    obtain ⟨x, y, z, h5⟩ := h5
    rw [h5] at h2 h3
    simp only [core.field.Control.value, Result.ok.injEq] at h2
    subst h2
    simp only [core.field.Control.put, Result.ok.injEq] at h6
    rw [← h6, ← h4]; exact h3
  all_goals
    apply easy
    · casesm* Exists _, _ ∧ _
      simp only [*, core.field.Control.judges]
    · casesm* Exists _, _ ∧ _
      simp only [*, core.field.Control.judges]

theorem contract_kit_draft_valid :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (i : core.input.Input) (es : List core.input.Effect), Rest e →
      FieldsDiffer e → User i → Turn AnyDrawing NoAct now e i es e' →
        ∀ id v, .Save id v ∈ es → ∃ f ∈ e.view.fields.val, f.id = id ∧
          ∀ g ∈ e.view.fields.val, g.id = id →
            ∃ c, core.field.Control.put g.control v = ok c ∧ core.field.Field.wrong (WithControl g c) = ok false := by
  intro e e' now i es h hd hu ht id v hc
  obtain ⟨f, h1, h2, g, h3, h4, h5⟩ : MaySave e.view.fields.val id v := ht.user h hu _ hc
  refine ⟨f, h1, h2, fun g' hg1 hg2 => ?_⟩
  rw [same_of_nodup hd hg1 h1 (hg2.trans h2.symm)]
  exact put_right h3 h4 h5

/-! ## Eng18c -/

theorem Handled.looks {q t} {a b : core.engine.Engine} (h : Handled q t a b) : Looks a.view b.view := by
  cases t <;> first | exact Looks.did (h : Leads q _ a b).2.1 | skip
  rcases h with ⟨h, -⟩ | h
  · exact Looks.frame h.2.1.frame trivial
  · exact Looks.frame h.2.1.frame trivial

theorem Kept.looks {q : Prop} (V : core.view.View → Prop) (hV : ∀ v w, Looks v w → V v → V w) : Kept q (fun x => V x.view) where
  step x t T r _ h _ _ hr := hV _ _ (Handled.looks hr) h
  same x T h _ := h
  back x T A h _ _ _ := h
  last x r _ h _ _ hr _ := hV _ _ (Looks.frame hr.2.1.frame trivial) h

/-- What holds for every drawing the panel hands in, and does not depend on more than the search box and the question,
holds for what is shown, unless the engine waits for the next drawing. -/
theorem ReachBy.view {fit : core.input.Input → Prop} (V : core.view.View → Prop) (hV : ∀ v w, Looks v w → V v → V w)
    (hf : ∀ v, fit (.Drawn v) → V v) {p e} (h : ReachBy fit p e) : (∃ s, waitsFor (todos e.todo) = .Drawing s) ∨ V e.view := by
  induction h with
  | new e h =>
    left
    unfold core.engine.Engine.new core.engine.stack.Todo.new at h
    have h0 : TodoOk { slots := alloc.vec.Vec.new core.engine.Then, count := 0#usize } := by simp [TodoOk]
    have key : T True (core.engine.Engine.new p) (fun e => ∃ s, waitsFor (todos e.todo) = .Drawing s) := by
      unfold core.engine.Engine.new core.engine.stack.Todo.new core.engine.blank core.memory.Memory.new
      refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
      intro o _ _
      simp only [bind_ok', lift_eq]
      refine T.bind (core.engine.stack.Todo.push.sp _ _ h0) ?_
      rintro t - ⟨h2, h3⟩
      refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
      intro s _ _
      refine T.ok ?_
      dsimp only; rw [h3]; exact ⟨_, rfl⟩
    exact key.get h
  | step e e' now i o h1 h2 h3 ih =>
    have hr : Ready False e := h1.ready (fun _ _ h => h.elim)
    have h4 : Hands False (fun x => V x.view) e now i (o, e') ∨ (∃ s, waitsFor (todos e'.todo) = .Drawing s) := by
      by_cases hn : Refuses (waitsFor (todos e.todo)) i
      · obtain ⟨-, ⟨-, -, -, n, -, h5⟩ | ⟨h5, -⟩⟩ := step_hands hr (fun h => h.elim) h3
        · rcases ih with ih | ih
          · right; dsimp only at h5; rw [h5]; exact ih
          · left; exact ⟨(step_hands hr (fun h => h.elim) h3).1, Or.inl ⟨hn, by
              obtain ⟨-, ⟨-, a1, a2, a3⟩ | ⟨a1, -⟩⟩ := step_hands hr (fun h => h.elim) h3
              · exact ⟨a1, a2, a3⟩
              · exact absurd hn a1⟩⟩
        · exact absurd hn h5
      · left
        refine (core.engine.Engine.handle.sp (Kept.looks V hV) e now i hr (fun h => h.elim) ?_).get h3
        intro y hy
        have calm : (∃ v, i = .Drawn v ∧ Looks v y.view) ∨ (Looks e.view y.view ∧ ∀ s, waitsFor (todos e.todo) ≠ .Drawing s) := by
          cases i
          case Drawn v =>
            rcases hy with ⟨l, n, -, a1, -, rfl⟩ | ⟨l, n, T', s, -, -, -, -, a1, -⟩
            · exact Or.inr ⟨Looks.refl _, by rw [a1]; intro s h; cases h⟩
            · exact Or.inl ⟨v, rfl, a1⟩
          case Tick =>
            obtain ⟨a1, -, l, T', rfl, -⟩ := hy
            exact Or.inr ⟨Looks.refl _, by rw [a1]; intro s h; cases h⟩
          case Answered =>
            rcases hy with ⟨l, n, -, a1, -, rfl⟩ | ⟨l, n, T', -, a1, rfl⟩
            · exact Or.inr ⟨Looks.refl _, by rw [a1]; intro s h; cases h⟩
            · exact Or.inr ⟨Looks.refl _, by rw [a1]; intro s h; cases h⟩
          case Act a =>
            obtain ⟨l, n, -, -, -, -, a1⟩ := hy
            refine Or.inr ⟨a1, ?_⟩
            intro s h; rw [h] at hn; exact hn trivial
          all_goals
            obtain ⟨l, n, -, a1, -, ⟨-, a2, -⟩, -⟩ := hy
            have a3 := Looks.did a2
            exact Or.inr ⟨a3, by rw [a1]; intro s h; cases h⟩
        rcases calm with ⟨v, rfl, a1⟩ | ⟨a1, a2⟩
        · exact hV _ _ a1 (hf v h2)
        · rcases ih with ⟨s, ih⟩ | ih
          · exact absurd ih (a2 s)
          · exact hV _ _ a1 ih
    rcases h4 with ⟨-, ⟨h5, -, -, n, -, h6⟩ | ⟨-, -, x, -, -, h6, h7, -⟩⟩ | h4
    · dsimp only at h6; rw [h6]; exact ih
    · dsimp only at h6; rw [h6]; exact Or.inr h7
    · exact Or.inl h4

theorem contract_kit_focus_search :
    (∀ (e : core.engine.Engine), Rest e → e.focus = .Search → ¬ Asking e) ∧
    (∀ (p : core.view.Panel) (e : core.engine.Engine), ReachBy DrawnWithSearch p e →
      core.engine.Engine.awaits e = ok .Nothing → e.focus = .Search → e.view.search ≠ none) := by
  constructor
  · intro e h hs ha; exact ha (h.ready.1.inv.searchOk hs)
  · intro p e h hw hs
    have h0 : Ready False e := h.ready (fun _ _ h => h.elim)
    rw [h0.awaits, Result.ok.injEq] at hw
    rcases h.view (fun v => v.question = none → v.search ≠ none) (fun v w hl h hq => by
      have := h (hl.2.symm.trans hq)
      have h3 := hl.1
      cases hv : v.search with
      | none => exact absurd hv this
      | some x => rw [hv] at h3; intro hn; rw [hn] at h3; cases h3) (fun v h => h) with ⟨s, h1⟩ | h1
    · rw [hw] at h1; cases h1
    · exact h1 (h0.inv.searchOk hs)

/-! ## Eng19 -/

theorem bind_got {α β : Type} {m : Result α} {f : α → Result β} {r : β} (h : (m >>= f) = ok r) : ∃ a, m = ok a ∧ f a = ok r := by
  cases m with
  | ret a => exact ⟨a, rfl, by simpa using h⟩
  | div => simp at h
  | vis e k => simp at h

theorem line_says {e : core.engine.Engine} {l : core.say.Line} (h : core.engine.speak.Engine.line e = ok l) :
    core.engine.speak.Engine.said_now e = ok (l.source, l.say, l.tone) := by
  unfold core.engine.speak.Engine.line at h
  obtain ⟨⟨s, t, u⟩, h1, h⟩ := bind_got h
  simp only [uncurry_any] at h
  obtain ⟨o, h2, h⟩ := bind_got h
  obtain ⟨v, h3, h⟩ := bind_got h
  rw [Result.ok.injEq] at h; subst h
  exact h1

theorem asks_false {e : core.engine.Engine} (h : ¬ Asking e) : core.engine.focus.Engine.asks e = ok false := by
  rcases core.engine.focus.Engine.asks.sp e with ⟨v, h1, h2⟩ | ⟨h, -⟩
  · rw [h1, h2]; unfold Asking at h; cases hq : e.view.question <;> simp_all
  · exact h.elim

theorem first_here {s : Sentence} {l} : FirstToSpeak (ok (some s) :: l) s := ⟨[], l, rfl, by simp⟩
theorem first_later {s : Sentence} {l x} (h : x = ok none) (h1 : FirstToSpeak l s) : FirstToSpeak (x :: l) s := by
  obtain ⟨a, b, rfl, h2⟩ := h1
  exact ⟨x :: a, b, rfl, by simpa [h] using h2⟩

theorem spoke_plain {e : core.engine.Engine} {r : Option Sentence} (h1 : ¬ Asking e) (h2 : core.engine.speak.Engine.is_counting_aloud e = ok false)
    (h : core.engine.speak.Engine.spoke e = ok r) (h3 : e.view.bar.holds = false) :
    (∀ s, r = some s → FirstToSpeak (Sentences e) s) ∧ (r = none → ∀ x ∈ Sentences e, x = ok none) := by
  unfold core.engine.speak.Engine.spoke at h
  rw [asks_false h1, bind_ok'] at h
  simp only [Bool.false_eq_true, if_false] at h
  rw [h2, bind_ok'] at h
  simp only [Bool.false_eq_true, if_false, h3] at h
  unfold Sentences
  obtain ⟨o1, a1, h⟩ := bind_got h
  obtain ⟨o2, a2, h⟩ := bind_got h
  obtain ⟨o3, a3, h⟩ := bind_got h
  obtain ⟨o4, a4, h⟩ := bind_got h
  obtain ⟨o5, a5, h⟩ := bind_got h
  obtain ⟨o6, a6, h⟩ := bind_got h
  obtain ⟨⟨e', o7⟩, a7, hz⟩ := bind_got h
  have next : ∀ {x y : Option Sentence} {m : Result (Option Sentence)}, (if core.option.Option.is_none x = true then m else ok x) = ok y →
      (∃ s, x = some s ∧ y = some s) ∨ (x = none ∧ m = ok y) := by
    intro x y m hm
    cases x with
    | none => right; simpa [core.option.Option.is_none] using hm
    | some s => left; exact ⟨s, rfl, by simpa [core.option.Option.is_none] using hm.symm⟩
  have a8 : e' = e ∧ ((∃ s, o6 = some s ∧ o7 = some s) ∨ (o6 = none ∧ core.engine.speak.Engine.says_field e = ok o7)) := by
    cases o6 with
    | none =>
      simp only [core.option.Option.is_none, Option.isNone_none, if_true] at a7
      obtain ⟨y, b1, b2⟩ := bind_got a7
      simp only [Result.ok.injEq, Prod.mk.injEq] at b2
      exact ⟨b2.1.symm, Or.inr ⟨rfl, by rw [b1, b2.2]⟩⟩
    | some s =>
      simp only [core.option.Option.is_none, Option.isNone_some, Bool.false_eq_true, if_false, Result.ok.injEq, Prod.mk.injEq] at a7
      exact ⟨a7.1.symm, Or.inl ⟨s, rfl, a7.2.symm⟩⟩
  obtain ⟨he, a8⟩ := a8
  subst he
  simp only [uncurry_any, h3, Bool.false_eq_true, if_false, Result.ok.injEq] at hz
  subst hz
  clear a7
  -- One after the other: the first that has something to say is heard.
  cases o1 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a2 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a3 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a4 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a5 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a6 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a1]
    exact ⟨fun s hs => by cases hs; exact first_here, fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a2⟩ := next a2
  · cases b1
  cases o2 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a3 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a4 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a5 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a6 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a2]
    exact ⟨fun s hs => by cases hs; exact first_later a1 first_here, fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a3⟩ := next a3
  · cases b1
  cases o3 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a4 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a5 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a6 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a3]
    exact ⟨fun s hs => by cases hs; exact first_later a1 (first_later a2 first_here), fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a4⟩ := next a4
  · cases b1
  cases o4 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a5 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a6 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a4]
    exact ⟨fun s hs => by cases hs; exact first_later a1 (first_later a2 (first_later a3 first_here)), fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a5⟩ := next a5
  · cases b1
  cases o5 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := next a6 <;> cases b1
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a5]
    exact ⟨fun s hs => by cases hs; exact first_later a1 (first_later a2 (first_later a3 (first_later a4 first_here))), fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a6⟩ := next a6
  · cases b1
  cases o6 with
  | some s1 =>
    obtain ⟨_, b1, rfl⟩ | ⟨b1, -⟩ := a8 <;> cases b1
    rw [a6]
    exact ⟨fun s hs => by cases hs; exact first_later a1 (first_later a2 (first_later a3 (first_later a4 (first_later a5 first_here)))), fun h => by cases h⟩
  | none =>
  obtain ⟨_, b1, -⟩ | ⟨-, a7⟩ := a8
  · cases b1
  constructor
  · rintro s rfl; rw [a7]
    exact first_later a1 (first_later a2 (first_later a3 (first_later a4 (first_later a5 (first_later a6 first_here)))))
  · rintro rfl; simp [a1, a2, a3, a4, a5, a6, a7]

theorem contract_kit_bar_order :
    ∀ (e : core.engine.Engine) (l : core.say.Line), ¬ Asking e →
      core.engine.speak.Engine.is_counting_aloud e = ok false → e.view.bar.holds = false →
        core.engine.speak.Engine.line e = ok l →
          FirstToSpeak (Sentences e) (l.source, l.say, l.tone) ∨
          ((∀ x ∈ Sentences e, x = ok none) ∧ core.engine.speak.Engine.at_rest e = ok (l.source, l.say, l.tone)) := by
  intro e l h1 h2 h3 h
  have h4 := line_says h
  unfold core.engine.speak.Engine.said_now at h4
  obtain ⟨o, h5, h6⟩ := bind_got h4
  obtain ⟨h7, h8⟩ := spoke_plain h1 h2 h5 h3
  cases o with
  | none => exact Or.inr ⟨h8 rfl, h6⟩
  | some s => dsimp only at h6; rw [Result.ok.injEq] at h6; subst h6; exact Or.inl (h7 _ rfl)

theorem contract_kit_bar_refusal_first :
    ∀ (e : core.engine.Engine) (l : core.say.Line) (w : core.say.Word), e.word = some w → w.tone = .Why →
      ¬ Asking e → core.engine.speak.Engine.is_counting_aloud e = ok false →
        core.engine.speak.Engine.line e = ok l → l.source = .Refusal ∧ l.say = w.say := by
  intro e l w hw ht h1 h2 h
  have h4 := line_says h
  have hr : core.engine.speak.Engine.refusal e = ok (some (.Refusal, w.say, .Why)) := by
    unfold core.engine.speak.Engine.refusal core.engine.speak.Engine.news
    rw [hw]; dsimp only; rw [ht]
    simp [core.say.Tone.Insts.CoreCmpPartialEqTone.eq]
  unfold core.engine.speak.Engine.said_now core.engine.speak.Engine.spoke at h4
  rw [asks_false h1, bind_ok'] at h4
  simp only [Bool.false_eq_true, if_false] at h4
  rw [h2, bind_ok'] at h4
  simp only [Bool.false_eq_true, if_false, hr, bind_ok', core.option.Option.is_none, Option.isNone_some, uncurry_any] at h4
  have : l.source = .Refusal ∧ l.say = w.say := by
    split at h4
    · split at h4 <;> simp only [bind_ok', Result.ok.injEq, Prod.mk.injEq] at h4 <;> exact ⟨h4.1.symm, h4.2.1.symm⟩
    · simp only [bind_ok', Result.ok.injEq, Prod.mk.injEq] at h4; exact ⟨h4.1.symm, h4.2.1.symm⟩
  exact this

/-! ## Eng20 -/

theorem Meets.noUntil {z : core.input.Effect} {e : core.engine.Then} (h : Meets z e) : isUntil e = false := by
  cases z <;> cases e <;> simp_all [Meets, isUntil]

/-- Time still has to go on to `time`, or it has got there and every save that is on its way ends later. -/
def Due (time : Std.U64) (x : core.engine.Engine) : Prop :=
  NoUntil (todos x.after) ∧
    ((x.now.val ≤ time.val ∧ ∃ l m, todos x.todo = l ++ .Until time :: m ∧ NoUntil l ∧ NoUntil m) ∨
      (x.now.val = time.val ∧ NoUntil (todos x.todo) ∧ ∀ b ∈ x.memory.busy.val, time.val < b.until.val))

theorem Due.did {time : Std.U64} (hm : time.val < U64.max) {k n C} {x r : core.engine.Engine} (h : Due time x) (hd : Did k True n C x r) : Due time r := by
  have key : ∀ xs ys, todos r.todo = xs ++ todos x.todo → todos r.after = ys ++ todos x.after → NoUntil xs → NoUntil ys →
      Frame k True x r → Due time r := by
    intro xs ys h1 h2 h3 h4 hf
    have hn : r.now = x.now := hf.now trivial
    refine ⟨by rw [h2]; exact (noUntil_app _ _).2 ⟨h4, h.1⟩, ?_⟩
    rcases h.2 with ⟨a1, l, m, a2, a3, a4⟩ | ⟨a1, a2, a3⟩
    · exact Or.inl ⟨by rw [hn]; exact a1, xs ++ l, m, by rw [h1, a2]; simp, (noUntil_app _ _).2 ⟨h3, a3⟩, a4⟩
    · refine Or.inr ⟨by rw [hn]; exact a1, by rw [h1]; exact (noUntil_app _ _).2 ⟨h3, a2⟩, ?_⟩
      intro b hb
      rcases hf.busy trivial b hb with hb | hb
      · exact a3 b hb
      · have := hb (by show x.now.val < _; rw [a1]; exact hm)
        have h5 : x.now.val < b.until.val := this
        rw [a1] at h5; exact h5
  rcases hd with ⟨hf, -, xs, ys, h1, h2, -, h3, h4⟩ | ⟨hf, xs, z, -, -, -, -, e, ts, ys, h1, h2, h3, h4, h5⟩
  · exact key xs ys h1 h2 (h3 trivial) (h4 trivial) hf
  · exact key (e :: ts) ys h1 h2 ((noUntil_cons _ _).2 ⟨h3.noUntil, h4 trivial⟩) (h5 trivial) hf

theorem Due.pop {time : Std.U64} {x : core.engine.Engine} (h : Due time x) {t T n} (ht : todos x.todo = t :: todos T) (hu : isUntil t = false)
    (hn : (n : Std.U64).val = x.now.val ∨ n.val = time.val) {l} : Due time { x with just_left := l, now := n, todo := T } := by
  refine ⟨h.1, ?_⟩
  rcases h.2 with ⟨a1, l', m, a2, a3, a4⟩ | ⟨a1, a2, a3⟩
  · left
    refine ⟨by dsimp only; omega, ?_⟩
    rw [ht] at a2
    cases l' with
    | nil => simp at a2; rw [a2.1] at hu; cases hu
    | cons y l' =>
      simp at a2
      exact ⟨l', m, a2.2, ((noUntil_cons _ _).1 a3).2, a4⟩
  · right
    rw [ht] at a2
    exact ⟨by dsimp only; omega, ((noUntil_cons _ _).1 a2).2, a3⟩

theorem Kept.due (q : Prop) {time : Std.U64} (hm : time.val < U64.max) : Kept q (Due time) where
  step x t T r _ h h1 h2 hr := by
    by_cases hu : isUntil t = false
    · have h3 : Due time { x with todo := T } := h.pop (n := x.now) (l := x.just_left) h1 hu (Or.inl rfl)
      have hl : Leads q (weight t - 1) { x with todo := T } r := by cases t <;> first | exact hr | cases hu
      exact h3.did hm hl.2.1
    · obtain ⟨time', rfl⟩ : ∃ t', t = .Until t' := by cases t <;> simp [isUntil] at hu ⊢
      rcases h.2 with ⟨a1, l, m, a2, a3, a4⟩ | ⟨a1, a2, a3⟩
      swap
      · rw [h1] at a2; exact absurd ((noUntil_cons _ _).1 a2).1 hu
      rw [h1] at a2
      cases l with
      | cons y l => simp at a2; rw [← a2.1] at a3; exact absurd ((noUntil_cons _ _).1 a3).1 hu
      | nil =>
        simp at a2; obtain ⟨rfl, a2⟩ := a2
        rcases hr with ⟨hr, ha⟩ | hr
        · obtain ⟨b1, b2, b3, b4, b5, b6, b7⟩ := hr
          obtain ⟨b8, b9⟩ := ha a1
          refine ⟨by rw [b7]; exact h.1, Or.inr ⟨Nat.le_antisymm b8.2 b8.1, by rw [b6]; dsimp only; rw [a2]; exact a4, b9⟩⟩
        · obtain ⟨b1, b2, b3, b4, b5, b6, b7, b8⟩ := hr
          exact ⟨by rw [b7]; exact h.1, Or.inl ⟨b8 a1, [.Answer, .TimeIsUp], m, by rw [b6]; dsimp only; rw [a2]; rfl, by simp [isUntil], a4⟩⟩
  same x T h h1 := ⟨h.1, by have := h.2; dsimp only; rw [h1]; exact this⟩
  back x T A h h1 h2 h3 := by
    refine ⟨by dsimp only; rw [h2]; simp, ?_⟩
    rcases h.2 with ⟨a1, l, m, a2, a3, a4⟩ | ⟨a1, a2, a3⟩
    · rw [h1] at a2; simp at a2
    · refine Or.inr ⟨a1, ?_, a3⟩
      dsimp only; rw [h3]; intro y hy; exact h.1 y (List.mem_reverse.1 hy)
  last x r _ h _ _ hr _ := h.did hm (n := some 0) (C := May NoCommand NoSave) (k := True) (Or.inl hr.2.1)

theorem Turn.due {time : Std.U64} (hm : time.val < U64.max) {e i es e'} (h : Turn AnyDrawing AnyAct time e i es e') : Ready False e →
    ¬ Refuses (waitsFor (todos e.todo)) i → (∀ y, Start False e time i y → Due time y) → Due time e' ∧ todos e'.todo = [] := by
  have one : ∀ {e e1 : core.engine.Engine} {i o}, Ready False e → ¬ Refuses (waitsFor (todos e.todo)) i → (∀ y, Start False e time i y → Due time y) →
      core.engine.Engine.handle e time i = ok (o, e1) → Ready False e1 ∧ Due time e1 ∧ o.awaits = waitsFor (todos e1.todo) := by
    intro e e1 i o hr hn h0 he
    have h1 := (core.engine.Engine.handle.sp (Kept.due False hm) e time i hr (fun h => h.elim) h0).get he
    refine ⟨Hands.ready hr h1, ?_, h1.1⟩
    obtain ⟨-, ⟨h2, -⟩ | ⟨-, -, x, -, -, h3, h4, -⟩⟩ := h1
    · exact absurd h2 hn
    · dsimp only at h3; rw [h3]; exact h4
  have go : ∀ {e : core.engine.Engine} {t ts}, Due time e → todos e.todo = t :: ts → isUntil t = false → ∀ (n : Std.U64), n.val = max e.now.val time.val →
      ∀ T l, todos T = ts → Due time { e with just_left := l, now := n, todo := T } := by
    intro e t ts h1 h2 h3 n hn T l hT
    refine h1.pop (by rw [h2, hT]) h3 (Or.inr ?_)
    rcases h1.2 with ⟨a1, -⟩ | ⟨a1, -⟩ <;> omega
  have still : ∀ {e : core.engine.Engine}, Due time e → ∀ (n : Std.U64), n.val = max e.now.val time.val → ∀ l, Due time { e with just_left := l, now := n } := by
    intro e h1 n hn l
    refine ⟨h1.1, ?_⟩
    rcases h1.2 with ⟨a1, a2⟩ | ⟨a1, a2⟩
    · exact Or.inl ⟨by dsimp only; omega, a2⟩
    · exact Or.inr ⟨by dsimp only; omega, a2⟩
  have idle : ∀ {e y : core.engine.Engine}, Due time e → Idle e time y → Due time y := by
    rintro e y h1 ⟨l, n, hn, -, -, rfl⟩
    exact still h1 n hn l
  induction h with
  | last e e' i o h1 h2 =>
    intro hr hn h0
    obtain ⟨h3, h4, h5⟩ := one hr hn h0 h1
    exact ⟨h4, (waits_nothing h3.rest (h5.symm.trans h2)).1⟩
  | drawn e e1 e' i o s view es _ h1 h2 h3 ih =>
    intro hr hn h0
    obtain ⟨h4, h5, h6⟩ := one hr hn h0 h1
    rw [h2] at h6
    refine ih h4 (by rw [← h6]; exact fun h => h) ?_
    rintro y (hy | ⟨l, n, T', s', a1, a2, a3, a4, a5, a6⟩)
    · exact idle h5 hy
    · exact (go h5 a2 rfl n a1 T' l rfl).did hm a6
  | answered e e1 e' i o es h1 h2 h3 ih =>
    intro hr hn h0
    obtain ⟨h4, h5, h6⟩ := one hr hn h0 h1
    rw [h2] at h6
    refine ih h4 (by rw [← h6]; exact fun h => h) ?_
    rintro y (hy | ⟨l, n, T', a1, a2, rfl⟩)
    · exact idle h5 hy
    · exact go h5 a2 rfl n a1 T' l rfl
  | acted e e1 e' i o a es _ h1 h2 h3 ih =>
    intro hr hn h0
    obtain ⟨h4, h5, h6⟩ := one hr hn h0 h1
    rw [h2] at h6
    refine ih h4 (by rw [← h6]; exact fun h => h) ?_
    rintro y ⟨l, n, a1, a2⟩
    exact (still h5 n a1 l).did hm a2.2.1

theorem contract_kit_save_ends :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (es : List core.input.Effect), Rest e → e.now.val ≤ now.val →
      now.val < U64.max → Turn AnyDrawing AnyAct now e .Tick es e' → ∀ b ∈ e'.memory.busy.val, now.val < b.until.val := by
  intro e e' now es h hn hm ht
  obtain ⟨h1, h2, h3, h4, h5⟩ := h.ready
  obtain ⟨h6, h7⟩ := ht.due hm h1 (by rw [h2]; exact fun h => h) (by
    rintro y ⟨-, -, l, T', rfl, h8⟩
    exact ⟨by dsimp only; rw [h4]; simp, Or.inl ⟨hn, [], [], h8, by simp, by simp⟩⟩)
  rcases h6.2 with ⟨-, l, m, a, -⟩ | ⟨-, -, a⟩
  · rw [h7] at a; simp at a
  · exact a

/-! ## Eng21 -/

theorem ok_inj {α : Type} {a b : α} (h : (ok a : Result α) = ok b) : a = b := by rwa [Result.ok.injEq] at h

/-- What Esc brings about in an open edit of the field at `k`. -/
structure Esced (e : core.engine.Engine) (d : core.engine.Edit) (k : Std.Usize) (x : core.engine.Engine) : Prop where
  edit : x.edit = none
  state : x.state = e.state
  focus : x.focus = e.focus
  field : x.field = e.field
  out : ∀ id v, .Save id v ∉ x.out.val
  value : ∀ f, e.view.fields.val[k.val]? = some f → Holds f.control (Began d) →
    ∃ g, x.view.fields.val[k.val]? = some g ∧ core.field.Control.value g.control = ok (Began d)
  todo : todos x.todo = []
  after : todos x.after = []

theorem Kept.esced (q : Prop) (e d k) : Kept q (Esced e d k) where
  step x t T r _ h h1 _ _ := by rw [h.todo] at h1; cases h1
  same x T h h1 := { h with todo := by dsimp only; rw [h1, h.todo] }
  back x T A h _ h2 h3 := { h with todo := by dsimp only; rw [h3, h.after]; rfl, after := h2 }
  last x r _ h _ _ _ hr := by rw [hr h.edit]; exact h

/-- What a control can hold it can still hold after another value was put in. -/
theorem holds_after {c c1 : core.field.Control} {b v : core.field.Value} (h : Holds c v) (h1 : core.field.Control.put c b = ok c1) : Holds c1 v := by
  obtain ⟨c2, h2, h3⟩ := h
  have k1 := (core.field.Control.put.sp c b).get h1
  have k2 := (core.field.Control.put.sp c v).get h2
  obtain ⟨c3, h4, k3⟩ | ⟨h, -⟩ := core.field.Control.put.sp c1 v
  swap
  · exact h.elim
  refine ⟨c3, h4, ?_⟩
  clear h1
  cases c <;> simp only [KeepsControl] at k1 k2 <;> casesm* Exists _, _ ∧ _ <;> subst_vars <;>
    cases v <;> simp only [core.field.Control.put] at h2 h4
  all_goals try (simp_all [core.field.Control.value]; done)
  case inl.Slider.Amount => rw [h2] at h4; rw [← ok_inj h4]; exact h3
  case inl.Words.Words =>
    have hc : ∀ {t : alloc.vec.Vec Std.U32} {s n x} {c : core.field.Control}, (do
        let b1 ← core.text.same t.deref x.deref
        if b1 = true then ok (core.field.Control.Words t s n)
        else do
          let chosen ← core.text.Selection.at x.len
          ok (core.field.Control.Words x chosen n)) = ok c → core.field.Control.value c = ok (core.field.Value.Words x) := by
      intro t s n x c h
      obtain ⟨b1, h5, h6⟩ | ⟨h, -⟩ := core.text.same.sp t.deref x.deref
      · rw [h5] at h
        cases b1 with
        | true =>
          simp only [bind_ok', if_true, Result.ok.injEq] at h
          have h7 := h6.1 rfl
          have h8 : t = x := vec_eq (by simpa using congrArg (·.val) h7)
          subst h; subst h8; simp [core.field.Control.value]
        | false =>
          simp only [bind_ok', Bool.false_eq_true, if_false, core.text.Selection.at, Result.ok.injEq] at h
          subst h; simp [core.field.Control.value]
      · exact h.elim
    exact hc h4
  all_goals
    simp only [Result.ok.injEq] at h4
    subst h4
    simp [core.field.Control.value]

theorem core.engine.edit.Engine.drop_edit.back (self : core.engine.Engine) (d : core.engine.Edit) (k : Std.Usize) (hd : self.edit = some d) (hk : self.field = some k)
    (ho : self.out.val = []) : T True (core.engine.edit.Engine.drop_edit self) (fun x =>
      x.edit = none ∧ x.state = self.state ∧ x.focus = self.focus ∧ x.field = self.field ∧ x.todo = self.todo ∧ x.after = self.after ∧ (∀ id v, .Save id v ∉ x.out.val) ∧
      ∀ f, self.view.fields.val[k.val]? = some f → Holds f.control (Began d) →
        ∃ g, x.view.fields.val[k.val]? = some g ∧ core.field.Control.value g.control = ok (Began d)) := by
  unfold core.engine.edit.Engine.drop_edit core.option.Option.take
  rw [hd]
  dsimp only
  refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
  intro o2 _ _
  rw [hk]
  dsimp only
  unfold core.engine.edit.Engine.put
  sq_simp
  refine T.bind (Q := fun x : core.engine.Engine => x.edit = none ∧ x.state = self.state ∧ x.focus = self.focus ∧ x.field = some k ∧ x.todo = self.todo ∧ x.after = self.after ∧
      (∀ id v, .Save id v ∉ x.out.val) ∧ ∀ f, self.view.fields.val[k.val]? = some f →
        ∃ g, x.view.fields.val[k.val]? = some g ∧ core.field.Control.put f.control d.before = ok g.control) ?_ ?_
  · split
    · rename_i hf
      refine T.ok ⟨rfl, rfl, rfl, rfl, rfl, rfl, by dsimp only; rw [ho]; simp, ?_⟩
      intro f h; rw [hf] at h; cases h
    · rename_i f hf
      refine T.bind (T.of (core.field.Control.put.sp f.control d.before)) ?_
      intro c hc _
      refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
      intro v _ _
      refine T.bind (push_sp _ _) ?_
      rintro O - hO
      refine T.ok ⟨rfl, rfl, rfl, rfl, rfl, rfl, by dsimp only; rw [hO, ho]; simp, ?_⟩
      intro f' h; rw [hf] at h; cases h
      refine ⟨{ f with control := c, mixed := false }, ?_, hc⟩
      simp only [vec_mk_val, slice_set_some, vec_slice_val]
      rw [List.getElem?_set_self (lt_got hf)]
  rintro x - ⟨a1, a2, a3, a4, a5, a6, a7, a8⟩
  try sq_simp
  split
  · rename_i hf
    refine T.ok ⟨a1, a2, a3, a4, a5, a6, a7, ?_⟩
    intro f h; obtain ⟨g, h1, -⟩ := a8 f h; rw [hf] at h1; cases h1
  · rename_i g hg
    refine T.bind (Q := fun p => core.field.Control.put g.control (d.mixed.getD d.before) = ok p.1 ∨ (d.mixed = none ∧ p.1 = g.control)) ?_ ?_
    · split
      · rename_i h; exact T.ok (Or.inr ⟨h, rfl⟩)
      · rename_i m h
        refine T.bind (T.of (core.field.Control.put.sp g.control m)) ?_
        intro c hc _
        exact T.ok (Or.inl (by rw [h]; exact hc))
    rintro ⟨c, b⟩ - hc
    dsimp only at hc
    simp only [uncurry_any]
    refine T.bind (push_sp _ _) ?_
    rintro O - hO
    refine T.ok ⟨a1, a2, a3, a4, a5, a6, ?_, ?_⟩
    · dsimp only; intro id v; rw [hO]; simp only [List.mem_append, List.mem_singleton]
      rintro (h | h)
      · exact a7 id v h
      · cases h
    · intro f h hh
      obtain ⟨g', h1, h2⟩ := a8 f h
      rw [hg] at h1; cases h1
      refine ⟨{ g with control := c, mixed := b, good := none }, ?_, ?_⟩
      · simp only [vec_mk_val, slice_set_some, vec_slice_val]
        rw [List.getElem?_set_self (lt_got hg)]
      · dsimp only
        have h3 := holds_after hh h2
        rcases hc with hc | ⟨hc, rfl⟩
        · obtain ⟨c', h4, h5⟩ := h3
          have : c' = c := ok_inj (h4.symm.trans hc)
          rw [← this]; exact h5
        · obtain ⟨c', h4, h5⟩ := hh
          have h6 : Began d = d.before := by unfold Began; rw [hc]; rfl
          rw [h6] at h4 h5 ⊢
          have : c' = g.control := ok_inj (h4.symm.trans h2)
          rw [← this]; exact h5

theorem asks_no {e : core.engine.Engine} (h : ¬ Asking e) : core.engine.focus.Engine.asks e = ok false := by
  rcases core.engine.focus.Engine.asks.sp e with ⟨v, h1, h2⟩ | ⟨h, -⟩
  · rw [h1, h2]; unfold Asking at h; cases hq : e.view.question <;> simp_all
  · exact h.elim

theorem contract_kit_draft_esc :
    ∀ (e e' : core.engine.Engine) (now : Std.U64) (press : core.input.Press) (es : List core.input.Effect)
      (d : core.engine.Edit) (k : Std.Usize), Rest e → ¬ Asking e → e.edit = some d → e.field = some k →
        press.key = .Escape → press.alt = false → press.ctrl = false → e.panel.log ≠ some e.state →
          Turn AnyDrawing NoAct now e (.Key press) es e' →
            e'.edit = none ∧ e'.state = e.state ∧ e'.focus = e.focus ∧ e'.field = e.field ∧ (∀ id v, .Save id v ∉ es) ∧
              ∀ f, e.view.fields.val[k.val]? = some f → Holds f.control (Began d) →
                ∃ g, e'.view.fields.val[k.val]? = some g ∧ core.field.Control.value g.control = ok (Began d) := by
  intro e e' now p es d k h hq hd hk h1 h2 h3 h4 ht
  obtain ⟨hr, hw, ht1, ht2, htd⟩ := h.ready
  have hf : e.focus = .Field := Classical.byContradiction (fun hn => by have := (htd hn).2; rw [hd] at this; cases this)
  have user : ∀ l n, T True (core.engine.Engine.user { e with just_left := l, now := n } (.Key p)) (fun r => Esced e d k r.2) := by
    intro l n
    have hlog : core.engine.keys.Engine.log_is_open { e with just_left := l, now := n, search_before := none, pointed := none, alt_since := none, calm_until := 0#u64 } = ok false := by
      unfold core.engine.keys.Engine.log_is_open
      obtain ⟨b, h5, h6⟩ | ⟨h, -⟩ := core.plain.is.sp core.ids.StateId.Insts.CoreCmpPartialEqStateId core.ids.StateId.Insts.CoreMarkerCopy e.panel.log e.state (by eqs)
      · dsimp only; rw [h5]
        cases b with
        | false => rfl
        | true => exact absurd (h6.1 rfl) h4
      · exact h.elim
    unfold core.engine.Engine.user core.engine.keys.Engine.key
    simp only [h1, bind_ok', uncurry_any, Bool.false_eq_true, if_false]
    unfold core.engine.keys.Engine.is_second_enter
    simp only [bind_ok', uncurry_any, Bool.false_eq_true, if_false]
    unfold core.engine.keys.Engine.key_of_the_panel
    refine T.bind (Q := fun r => r = (none, { e with just_left := l, now := n, search_before := none, pointed := none, alt_since := none, calm_until := 0#u64 })) ?_ ?_
    · refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
      intro b _ _
      refine T.bind (Q := fun _ => True) (by eng; all_goals trivial) ?_
      intro b _ _
      cases b <;> simp only [bind_ok', uncurry_any, Bool.false_eq_true, if_false, if_true, h2] <;> exact T.ok rfl
    rintro _ - rfl
    simp only [uncurry_any]
    unfold core.engine.keys.Engine.key_of_the_log
    rw [asks_no (by exact hq)]
    simp only [bind_ok', Bool.false_eq_true, if_false]
    rw [hlog]
    simp only [bind_ok', uncurry_any, Bool.false_eq_true, if_false]
    unfold core.engine.keys.Engine.key_of_a_command core.engine.keys.Engine.function_key
    simp only [bind_ok', uncurry_any, Bool.false_eq_true, if_false, h3]
    unfold core.engine.keys.Engine.key_at_the_marker
    rw [asks_no (by exact hq)]
    simp only [bind_ok', Bool.false_eq_true, if_false, hf, hd, core.option.Option.is_some, Option.isSome_some, if_true]
    unfold core.engine.keys.Engine.editing_key
    simp only [hk]
    refine T.bind (core.engine.edit.Engine.drop_edit.back _ d k rfl rfl hr.out) ?_
    rintro x - ⟨a1, a2, a3, a4, a5, a6, a7, a8⟩
    exact T.ok ⟨a1, a2, a3.trans hf.symm, a4.trans hk.symm, a7, a8, by dsimp only; rw [a5]; exact ht1, by dsimp only; rw [a6]; exact ht2⟩
  have key : ∀ {o e1}, core.engine.Engine.handle e now (.Key p) = ok (o, e1) → Esced e d k e1 ∧ (∀ id v, .Save id v ∉ o.effects.val) ∧ o.awaits = .Nothing := by
    intro o e1 he
    have h5 := (core.engine.Engine.handle.sp (Kept.esced False e d k) e now (.Key p) hr (fun h => h.elim) (by
      rintro y ⟨l, n, -, -, -, -, hd', hu⟩
      exact (user l n).get hu)).get he
    obtain ⟨h6, ⟨h7, -⟩ | ⟨-, -, x, -, h7, h8, h9, -⟩⟩ := h5
    · rw [hw] at h7; exact h7.elim
    · dsimp only at h6 h7 h8
      refine ⟨?_, by rw [h7]; exact h9.out, ?_⟩
      · rw [h8]; exact { h9 with out := by intro id v hm; simp at hm }
      · rw [h6, h8]; dsimp only; rw [h9.todo]; rfl
  cases ht with
  | last _ _ _ o h5 h6 =>
    obtain ⟨a1, a2, -⟩ := key h5
    exact ⟨a1.edit, a1.state, a1.focus, a1.field, a2, a1.value⟩
  | drawn _ _ _ _ o s view es _ h5 h6 h7 => have := (key h5).2.2; rw [h6] at this; cases this
  | answered _ _ _ _ o es h5 h6 h7 => have := (key h5).2.2; rw [h6] at this; cases this
  | acted _ _ _ _ _ _ _ h => exact h.elim

end kit_core
