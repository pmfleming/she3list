import KitCore.Model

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

end kit_core
