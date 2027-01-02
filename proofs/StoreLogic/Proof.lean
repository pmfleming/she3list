import StoreLogic.Model
open Aeneas Aeneas.Std Result ControlFlow Error

/-! Proofs of the contracts in `store-logic`, the pure core of the project
database. The statements are copied from `Spec.lean`; the checker rejects this
file if any of them differs.

The decisions without a loop are proved by looking at every case. Each loop has a
lemma that says what holds before every round, and the contracts follow from
those. -/

namespace store_logic

/-- Aeneas's tactics prove statements of the form `f x ⦃ r => P r ⦄`: `f x`
succeeds with a result satisfying `P`. This is what that means, spelled out. -/
theorem ok_of_spec {α : Type} {m : Result α} {P : α → Prop} (h : WP.spec m P) :
    ∃ r, m = .ok r ∧ P r := by
  cases m <;> simp_all

/-! ## Outcome of a transaction -/

theorem contract_store_commit_committed :
    ∀ (c r : commit.Step) (p : Bool),
          commit.settle c r p = .ok .Committed ↔ c = .Succeeded ∧ p = true := by
  intro c r p
  cases c <;> cases r <;> cases p <;> simp [commit.settle]

theorem contract_store_commit_rolled_back :
    ∀ (c r : commit.Step) (p : Bool),
          (commit.settle c r p = .ok .RolledBack ↔ c = .NotTried ∧ r = .Succeeded) ∧
            (commit.settle c r p = .ok .Uncertain ↔
              ¬(c = .Succeeded ∧ p = true) ∧ ¬(c = .NotTried ∧ r = .Succeeded)) := by
  intro c r p
  cases c <;> cases r <;> cases p <;> simp [commit.settle]

/-! ## Life of a namespace -/

theorem contract_store_life_disabled_stays :
    ∀ (o : Bool) (r : lifecycle.Refusal) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Disabled r⟩ e = .ok n ∧ n.state = .Disabled r := by
  intro o r e h
  cases e <;> simp_all [lifecycle.apply]

theorem contract_store_life_fenced_stays :
    ∀ (o : Bool) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Fenced⟩ e = .ok n ∧ n.state = .Fenced := by
  intro o e h
  cases e <;> simp_all [lifecycle.apply]

theorem contract_store_life_uncertain_is_unusable :
    ∀ (n m : lifecycle.Namespace),
          lifecycle.apply n .UncertainWrite = .ok m → lifecycle.usable m = .ok false := by
  intro ⟨o, s⟩ m h
  cases s <;> simp only [lifecycle.apply, Result.ok.injEq] at h <;> subst h <;>
    simp [lifecycle.usable]

theorem contract_store_life_usable_needs_ownership :
    ∀ (n : lifecycle.Namespace), lifecycle.usable n = .ok true → n.owned = true := by
  intro ⟨o, s⟩ h
  cases s <;> simp_all [lifecycle.usable]

theorem contract_store_life_usable_only_when_prepared :
    ∀ (n m : lifecycle.Namespace) (e : lifecycle.Event),
          lifecycle.usable n = .ok false → lifecycle.apply n e = .ok m →
            lifecycle.usable m = .ok true → e = .Prepared ∧ n.owned = true := by
  intro ⟨o, s⟩ m e before step after
  cases o <;> cases s <;> cases e <;>
    simp only [lifecycle.apply, Result.ok.injEq] at step <;>
    (try split at step) <;> simp_all [lifecycle.usable] <;>
    subst step <;> simp_all

/-! ## Queues -/

theorem admit_spec (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize)
    (bytes incoming : Std.U64) :
    queue.admit rule l jobs bytes incoming ⦃ a =>
      (a = .Accept → jobs.val < l.jobs.val ∧ bytes.val + incoming.val ≤ l.bytes.val) ∧
      (rule = .Refuse → a ≠ .DropOldest) ⦄ := by
  unfold queue.admit
  step*

theorem contract_store_queue_accepted_fits :
    ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit rule l jobs bytes incoming = .ok .Accept →
            jobs.val < l.jobs.val ∧ bytes.val + incoming.val ≤ l.bytes.val := by
  intro rule l jobs bytes incoming h
  have := admit_spec rule l jobs bytes incoming
  simp_all

theorem contract_store_queue_admit_answers :
    ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          ∃ a, queue.admit rule l jobs bytes incoming = .ok a := by
  intro rule l jobs bytes incoming
  obtain ⟨a, h, -⟩ := ok_of_spec (admit_spec rule l jobs bytes incoming)
  exact ⟨a, h⟩

theorem contract_store_queue_refuse_never_drops :
    ∀ (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit .Refuse l jobs bytes incoming ≠ .ok .DropOldest := by
  intro l jobs bytes incoming h
  have := admit_spec .Refuse l jobs bytes incoming
  simp_all

theorem contract_store_queue_busy_is_reported :
    ∀ (resumable : Bool), queue.after_busy .Refuse resumable = .ok .Report := by
  intro resumable
  simp [queue.after_busy]

/-- The search stops at the first namespace with work between `from` and `to`. -/
theorem first_with_work_spec (w : Aeneas.Std.Slice Bool) (a b : Std.Usize) :
    queue.first_with_work_loop w b a ⦃ r =>
      (∀ i, r = some i → a.val ≤ i.val ∧ i.val < b.val ∧ w.val[i.val]? = some true ∧
        ∀ k, a.val ≤ k → k < i.val → w.val[k]? ≠ some true) ∧
      (r = none → ∀ k, a.val ≤ k → k < b.val → w.val[k]? ≠ some true) ⦄ := by
  unfold queue.first_with_work_loop
  apply loop.spec_decr_nat (measure := fun index => w.val.length - index.val)
    (inv := fun index => a.val ≤ index.val ∧
      ∀ k, a.val ≤ k → k < index.val → w.val[k]? ≠ some true)
  · intro index ⟨low, before⟩
    unfold queue.first_with_work_loop.body
    step*
    · refine ⟨?_, by simp⟩
      intro i hi
      simp only [Option.some.injEq] at hi
      subst hi
      refine ⟨low, by scalar_tac, ?_, before⟩
      rw [List.getElem?_eq_getElem (by scalar_tac)]
      simp_all
    · refine ⟨by omega, ?_, by scalar_tac⟩
      intro k h1 h2
      by_cases last : k = index.val
      · subst last
        rw [List.getElem?_eq_getElem (by scalar_tac)]
        simp_all
      · exact before k h1 (by omega)
    · refine ⟨by simp, ?_⟩
      intro _ k h1 h2
      by_cases inside : k < w.val.length
      · exact before k h1 (by scalar_tac)
      · simp [List.getElem?_eq_none (Nat.le_of_not_lt inside)]
  · exact ⟨le_refl _, fun k h1 h2 => by omega⟩

/-- `next` is the first namespace with work after `last`, going round. -/
theorem next_turn_spec (w : Aeneas.Std.Slice Bool) (last : Std.Usize) :
    queue.next_turn w last ⦃ t =>
      (∀ i, t = some i → w.val[i.val]? = some true ∧
        (last.val < w.val.length → ∀ k : Nat, w.val[k]? = some true →
          (last.val < i.val ∧ (last.val < k → i.val ≤ k)) ∨
          (i.val ≤ last.val ∧ k ≤ last.val ∧ i.val ≤ k))) ∧
      (t = none → ∀ k : Nat, w.val[k]? ≠ some true) ⦄ := by
  have short : ∀ k : Nat, w.val[k]? = some true → k < w.val.length := by
    intro k h
    exact (List.getElem?_eq_some_iff.mp h).1
  unfold queue.next_turn queue.first_with_work
  by_cases inside : last < Slice.len w
  · simp only [inside, ite_true]
    step as ⟨after, hafter⟩
    step with first_with_work_spec as ⟨o, found, none_found⟩
    cases o with
    | some i =>
      obtain ⟨h1, h2, h3, h4⟩ := found i rfl
      simp
      refine ⟨h3, fun _ k hk => Or.inl ⟨by omega, fun h => ?_⟩⟩
      by_contra c
      exact h4 k (by omega) (by omega) hk
    | none =>
      have later := none_found rfl
      simp
      step with first_with_work_spec as ⟨o, found, none_found⟩
      refine ⟨?_, ?_⟩
      · intro i hi
        obtain ⟨h1, h2, h3, h4⟩ := found i hi
        refine ⟨h3, fun _ k hk => Or.inr ⟨by omega, ?_, ?_⟩⟩
        · by_contra c
          exact later k (by omega) (by have := short k hk; scalar_tac) hk
        · by_contra c
          exact h4 k (by scalar_tac) (by omega) hk
      · intro h k hk
        by_cases c : k < after.val
        · exact none_found h k (by scalar_tac) c hk
        · exact later k (by omega) (by have := short k hk; scalar_tac) hk
  · simp only [inside, ite_false]
    simp
    step with first_with_work_spec as ⟨o, found, none_found⟩
    cases o with
    | some i =>
      obtain ⟨h1, h2, h3, h4⟩ := found i rfl
      simp
      exact ⟨h3, fun h => absurd h (by scalar_tac)⟩
    | none =>
      have later := none_found rfl
      simp
      step with first_with_work_spec as ⟨o, found, none_found⟩
      refine ⟨?_, ?_⟩
      · intro i hi
        obtain ⟨h1, h2, h3, h4⟩ := found i hi
        scalar_tac
      · intro _ k hk
        exact later k (by scalar_tac) (by have := short k hk; scalar_tac) hk

theorem contract_store_queue_turn_has_work :
    ∀ (w : Aeneas.Std.Slice Bool) (last : Std.Usize),
          ∃ t, queue.next_turn w last = .ok t ∧
            (∀ i, t = some i → w.val[i.val]? = some true) ∧
            (t = none → ∀ b ∈ w.val, b = false) := by
  intro w last
  obtain ⟨t, h, some_case, none_case⟩ := ok_of_spec (next_turn_spec w last)
  refine ⟨t, h, fun i hi => (some_case i hi).1, fun hn b hb => ?_⟩
  obtain ⟨k, hk⟩ := List.mem_iff_getElem?.mp hb
  cases b
  · rfl
  · exact absurd hk (none_case hn k)

theorem contract_store_queue_turns_go_round :
    ∀ (w : Aeneas.Std.Slice Bool) (last i : Std.Usize) (j : Nat),
          queue.next_turn w last = .ok (some i) → last.val < w.val.length → w.val[j]? = some true →
            (i.val + w.val.length - last.val - 1) % w.val.length ≤
              (j + w.val.length - last.val - 1) % w.val.length := by
  intro w last i j h inside work
  obtain ⟨t, ht, some_case, -⟩ := ok_of_spec (next_turn_spec w last)
  rw [h] at ht
  simp only [Result.ok.injEq] at ht
  obtain ⟨hi, order⟩ := some_case i ht.symm
  have hin := (List.getElem?_eq_some_iff.mp hi).1
  have hjn := (List.getElem?_eq_some_iff.mp work).1
  -- How far a namespace is from the one after `last`, going round.
  have far : ∀ k, k < w.val.length → (k + w.val.length - last.val - 1) % w.val.length =
      if last.val < k then k - last.val - 1 else k + w.val.length - last.val - 1 := by
    intro k hk
    split
    · have : k + w.val.length - last.val - 1 = (k - last.val - 1) + w.val.length := by omega
      rw [this, Nat.add_mod_right, Nat.mod_eq_of_lt (by omega)]
    · exact Nat.mod_eq_of_lt (by omega)
  rw [far _ hin, far _ hjn]
  have := order inside j work
  split <;> split <;> omega

theorem contract_store_queue_nobody_is_passed_twice :
    ∀ (w : Nat → Aeneas.Std.Slice Bool) (turn : Nat → Std.Usize) (n a b j : Nat), a < b →
          (∀ k, a ≤ k → k ≤ b →
            (w k).val.length = n ∧ (w k).val[j]? = some true ∧
              queue.next_turn (w k) (turn k) = .ok (some (turn (k + 1)))) →
          turn (a + 1) = turn (b + 1) →
            ∃ k, a ≤ k ∧ k ≤ b ∧ (turn (k + 1)).val = j := by
  intro w turn n a b j later run same
  by_contra never
  push Not at never
  -- How many others come before `j` if the turns go round from `last`.
  let far (last : Nat) : Nat := if last < j then j - last - 1 else j + n - last - 1
  have served : ∀ k, a ≤ k → k ≤ b → (turn (k + 1)).val < n := by
    intro k h1 h2
    obtain ⟨len, -, next⟩ := run k h1 h2
    obtain ⟨t, ht, some_case, -⟩ := ok_of_spec (next_turn_spec (w k) (turn k))
    rw [next] at ht
    simp only [Result.ok.injEq] at ht
    have := (List.getElem?_eq_some_iff.mp (some_case _ ht.symm).1).1
    omega
  -- Each turn that passes `j` over brings his own nearer.
  have nearer : ∀ k, a < k → k ≤ b → far (turn (k + 1)).val < far (turn k).val := by
    intro k h1 h2
    obtain ⟨len, work, next⟩ := run k (by omega) h2
    have before : (turn k).val < n := by
      obtain ⟨i, rfl⟩ : ∃ i, k = i + 1 := ⟨k - 1, by omega⟩
      exact served i (by omega) (by omega)
    have now := served k (by omega) h2
    have other := never k (by omega) h2
    have hj := (List.getElem?_eq_some_iff.mp work).1
    obtain ⟨t, ht, some_case, -⟩ := ok_of_spec (next_turn_spec (w k) (turn k))
    rw [next] at ht
    simp only [Result.ok.injEq] at ht
    have := (some_case _ ht.symm).2 (by omega) j work
    simp only [far]
    split <;> split <;> omega
  have all : ∀ d, a + 1 + d ≤ b → far (turn (a + 1 + d + 1)).val < far (turn (a + 1)).val := by
    intro d
    induction d with
    | zero => exact fun h => nearer (a + 1) (by omega) h
    | succ d ih =>
      intro h
      exact lt_trans (nearer (a + 1 + d + 1) (by omega) (by omega)) (ih (by omega))
  have shorter := all (b - a - 1) (by omega)
  rw [show a + 1 + (b - a - 1) + 1 = b + 1 by omega, same] at shorter
  exact lt_irrefl _ shorter

/-! ## The file, and several processes -/

theorem contract_store_recovery_alarms_are_bounded :
    ∀ (u l : Std.U32), recovery.suspect u l = .ok .AskForRecovery ↔ u.val < l.val := by
  intro u l
  unfold recovery.suspect
  split <;> simp <;> scalar_tac

theorem contract_store_recovery_first_opens_checked :
    ∀ (m b : Bool) (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage),
          recovery.open_action .Exclusive m f c w d = .ok (.Open b) →
            f = .Present ∧ c = .Sound ∧ b = m := by
  intro m b f c w d h
  cases f <;> cases c <;> cases w <;> cases d <;>
    simp_all [recovery.open_action, recovery.replacement]

theorem contract_store_recovery_nobody_joins :
    ∀ (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage),
          recovery.open_action .Shared true f c w d = .ok .StandBack := by
  intro f c w d
  cases f <;> simp [recovery.open_action]

theorem contract_store_recovery_only_alone_replaces :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
            s = .Exclusive := by
  intro s m f c w d a h r
  cases s
  · rfl
  · cases m <;> cases f <;> simp [recovery.open_action] at h <;>
      subst h <;> simp [recovery.replaces_file] at r

theorem contract_store_recovery_only_unreadable_is_replaced :
    ∀ (s : recovery.Session) (m : Bool) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok true →
            c = .Unreadable ∨ (c = .Unclear ∧ w ≠ .Nothing) := by
  intro s m c w d a h r
  cases s <;> cases m <;> cases c <;> cases w <;> cases d <;>
    simp [recovery.open_action, recovery.replacement] at h <;>
    subst h <;> simp_all [recovery.replaces_file]

/-- As long as nobody has chosen to replace a database, whether he waits or was never asked, an
opener under the rule `Ask` makes a new one only where there never was one. -/
theorem waits_for_a_choice (s : recovery.Session) (m : Bool) (f : recovery.MainFile)
    (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action)
    (unchosen : w = .Keep ∨ (w = .Nothing ∧ d = .Ask))
    (h : recovery.open_action s m f c w d = .ok a) (r : recovery.replaces_file a = .ok true) :
    a = .Create ∧ f = .Absent := by
  rcases unchosen with rfl | ⟨rfl, rfl⟩ <;> cases s <;> cases m <;> cases f <;> cases c <;>
    simp [recovery.open_action, recovery.replacement] at h <;>
    subst h <;> simp_all [recovery.replaces_file]

theorem contract_store_recovery_nothing_replaced_unasked :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (a : recovery.Action),
          recovery.open_action s m f c .Nothing .Ask = .ok a → recovery.replaces_file a = .ok true →
            a = .Create ∧ f = .Absent := by
  intro s m f c a h r
  exact waits_for_a_choice s m f c .Nothing .Ask a (.inr ⟨rfl, rfl⟩) h r

theorem contract_store_recovery_done_as_chosen :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage),
          (recovery.open_action s m f c w d = .ok .Restore → w = .Restore) ∧
            (recovery.open_action s m f c w d = .ok .StartEmpty →
              w = .Empty ∨ (w = .Nothing ∧ d = .StartEmpty)) := by
  intro s m f c w d
  cases s <;> cases m <;> cases f <;> cases c <;> cases w <;> cases d <;>
    simp [recovery.open_action, recovery.replacement]

/-! ## What a person is asked, and what becomes of the answer -/

theorem contract_store_recovery_asks_if_there_are_copies :
    ∀ (c : recovery.Copies),
          recovery.on_damage c = .ok .StartEmpty ↔ c = .OnlyDamaged ∨ c = .Never := by
  intro c
  cases c <;> simp [recovery.on_damage]

theorem contract_store_recovery_deleted_as_laid_down :
    ∀ (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes c r = .ok true ↔ c = .Never ∨ r = some .DeleteAndStartEmpty := by
  intro c r
  rcases r with _ | r
  · cases c <;> simp [recovery.deletes]
  · cases c <;> cases r <;> simp [recovery.deletes]

theorem contract_store_recovery_done_as_told :
    ∀ (told : Bool) (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes_now (some told) c r = .ok told ∧
            recovery.deletes_now none c r = recovery.deletes c r := by
  intro told c r
  simp [recovery.deletes_now]

theorem contract_store_recovery_only_the_open_question :
    ∀ (o : Option Std.I64) (a : Std.I64) (snapshot busy : Bool) (c : recovery.Copies)
            (r : recovery.Request),
          recovery.consider o a snapshot c busy r = .ok .Accept ↔
            o = some a ∧ busy = false ∧ (r = .RestoreSnapshot → snapshot = true) ∧
              (r = .DeleteAndStartEmpty → c = .AskEachTime) := by
  intro o a snapshot busy c r
  cases busy
  · rcases o with _ | waiting
    · simp [recovery.consider]
    · by_cases same : waiting = a
      · cases c <;> cases r <;> cases snapshot <;> simp [recovery.consider, recovery.offers, same]
      · simp [recovery.consider, same]
  · simp [recovery.consider]

theorem contract_store_recovery_trying_again_replaces_nothing :
    ∃ w, recovery.chosen_by .TryAgain = .ok w ∧
          ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
              (d : recovery.Damage) (a : recovery.Action),
            recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
              a = .Create ∧ f = .Absent := by
  refine ⟨.Keep, by simp [recovery.chosen_by], ?_⟩
  intro s m f c d a h r
  exact waits_for_a_choice s m f c .Keep d a (.inl rfl) h r

theorem contract_store_recovery_asked_is_waited_for :
    ∀ (b : recovery.Begun) (s : recovery.Session) (m : Bool) (f : recovery.MainFile)
            (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          b = .No ∨ b = .Unasked →
            recovery.choice_now none true b f = .ok w → recovery.open_action s m f c w d = .ok a →
              recovery.replaces_file a = .ok true → a = .Create ∧ f = .Absent := by
  intro b s m f c w d a unchosen now h r
  have keeps : w = .Keep := by
    rcases unchosen with rfl | rfl <;> simpa [recovery.choice_now] using now.symm
  exact waits_for_a_choice s m f c w d a (.inl keeps) h r

theorem contract_store_recovery_trying_again_leaves_the_file :
    ∀ (asked m : Bool) (b : recovery.Begun) (s : recovery.Session) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.choice_now (some .TryAgain) asked b .Present = .ok w →
            recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok false := by
  intro asked m b s c w d a now h
  have keeps : w = .Keep := by
    cases b <;> simpa [recovery.choice_now] using now.symm
  subst keeps
  cases s <;> cases m <;> cases c <;> simp [recovery.open_action, recovery.replacement] at h <;>
    subst h <;> simp [recovery.replaces_file]

theorem contract_store_recovery_each_time_means_each_time :
    ∀ (r : Option recovery.Request) (asked m : Bool) (b : recovery.Begun)
            (s : recovery.Session) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          r = none ∨ r = some .TryAgain → b = .No ∨ b = .Unasked →
            recovery.on_damage .AskEachTime = .ok d → recovery.choice_now r asked b f = .ok w →
              recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
                a = .Create ∧ f = .Absent := by
  intro r asked m b s f c w d a request unchosen rule now h replaced
  have asks : d = .Ask := by simpa [recovery.on_damage] using rule.symm
  have waits : w = .Keep ∨ w = .Nothing := by
    rcases request with rfl | rfl <;> rcases unchosen with rfl | rfl <;> cases asked <;>
      cases f <;> simp [recovery.choice_now] at now <;> simp [← now]
  exact waits_for_a_choice s m f c w d a (waits.imp id fun w => ⟨w, asks⟩) h replaced

theorem contract_store_recovery_a_choice_is_for_one_database :
    ∀ (placing : Bool) (about : recovery.About),
          recovery.is_over true placing about true = .ok false → placing = false ∧ about = .This := by
  intro placing about h
  cases placing <;> cases about <;> simp_all [recovery.is_over]

theorem contract_store_recovery_an_answer_is_for_its_problem :
    ∀ (a b : recovery.Action) (w : recovery.Chosen) (asked : Option recovery.Diagnosis)
            (found : recovery.Diagnosis),
          w ≠ .Nothing → recovery.carried_out a true w asked found = .ok b →
            recovery.replaces_file b = .ok true → asked = some found := by
  intro a b w asked found answered h r
  by_contra other
  have void : recovery.carried_out a true w asked found =
      (do let replaces ← recovery.replaces_file a
          if replaces then .ok .AwaitChoice else .ok a) := by
    cases w with
    | Nothing => exact absurd rfl answered
    | _ =>
      cases asked with
      | none => simp [recovery.carried_out]
      | some asked =>
        cases asked <;> cases found <;>
          first
          | exact absurd rfl other
          | simp [recovery.carried_out, recovery.same_problem]
  rw [void] at h
  cases a <;> simp [recovery.replaces_file] at h <;> subst h <;>
    simp [recovery.replaces_file] at r

/-! ## Which version of the engine may open the file -/

theorem contract_store_engine_copy_before_upgrade :
    recovery.engine_rule .Exclusive .Present false = .ok .SnapshotFirst := by
  simp [recovery.engine_rule]

theorem contract_store_engine_same_or_out :
    ∀ (f : recovery.MainFile) (same : Bool),
          recovery.engine_rule .Shared f same = .ok .Go ↔ same = true := by
  intro f same
  cases f <;> cases same <;> simp [recovery.engine_rule]

theorem contract_store_log_thresholds :
    ∀ (n : Std.U64),
          (log.emptying n = .ok .Leave ↔ n.val < 4194304) ∧
            (log.emptying n = .ok .CloseEverywhere ↔ 268435456 ≤ n.val) := by
  intro n
  have h1 : log.WORTH_IT = .ok 4194304#u64 := by unfold log.WORTH_IT; rfl
  have h2 : log.OVERDUE = .ok 33554432#u64 := by unfold log.OVERDUE; rfl
  have h3 : log.TOO_LONG = .ok 268435456#u64 := by unfold log.TOO_LONG; rfl
  simp only [log.emptying, h1, h2, h3]
  simp
  by_cases c1 : n.val < 4194304
  · simp [c1]; omega
  · by_cases c2 : n.val < 33554432
    · simp [c1, c2]; omega
    · by_cases c3 : n.val < 268435456
      · simp [c1, c2, c3]
      · simp [c1, c2, c3]; omega

/-! ## The layout of a directory -/

theorem contract_store_directory_one_layout :
    ∀ (r : Option directory.Files) (s p : Bool) (w : directory.Files),
          directory.enter r s p w = .ok .Go ↔ r = some w := by
  intro r s p w
  rcases r with _ | r
  · cases w <;> cases s <;> cases p <;> simp [directory.enter]
  · cases r <;> cases w <;> simp [directory.enter]

theorem contract_store_directory_nothing_is_hidden :
    ∀ (r : Option directory.Files) (s p : Bool),
          (directory.enter r s p .Shared = .ok .WriteDown ↔ r = none ∧ p = false) ∧
            (directory.enter r s p .PerNamespace = .ok .WriteDown ↔ r = none ∧ s = false) := by
  intro r s p
  rcases r with _ | r
  · cases s <;> cases p <;> simp [directory.enter]
  · cases r <;> simp [directory.enter]

/-! ## Which snapshot to restore -/

/-- What is known about the best snapshot among the first `n`. -/
def Best (s : Aeneas.Std.Slice snapshot.Snapshot) (best : Option Std.Usize) (n : Nat) : Prop :=
  match best with
  | none => ∀ k y, k < n → s.val[k]? = some y → y.verdict = .Bad
  | some b => b.val < n ∧ ∃ x, s.val[b.val]? = some x ∧ x.verdict ≠ .Bad ∧
      ∀ k y, k < n → s.val[k]? = some y → x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad

theorem is_bad (v : snapshot.Verdict) :
    v.read_discriminant = snapshot.Verdict.Bad.read_discriminant ↔ v = .Bad := by
  cases v <;> simp [snapshot.Verdict.read_discriminant]

theorem better_spec (s : Aeneas.Std.Slice snapshot.Snapshot) (best : Option Std.Usize)
    (index : Std.Usize) (inside : index.val < s.val.length) (h : Best s best index.val) :
    snapshot.better s best index ⦃ b =>
      Best s (if b then some index else best) (index.val + 1) ⦄ := by
  unfold snapshot.better snapshot.Verdict.Insts.CoreCmpPartialEqVerdict.eq
  step as ⟨x, x_post⟩
  step*
  all_goals
    have here : s.val[index.val]? = some x := by
      rw [List.getElem?_eq_getElem inside, x_post]
  · -- This one is bad, so what was known still holds.
    rename_i bad
    simp only [is_bad, decide_eq_true_eq] at bad
    simp only [Bool.false_eq_true, ite_false]
    cases best with
    | none =>
      intro k y hk hy
      by_cases last : k = index.val
      · subst last; simp_all
      · exact h k y (by omega) hy
    | some b =>
      obtain ⟨low, z, hz, good, newest⟩ := h
      refine ⟨by omega, z, hz, good, fun k y hk hy newer => ?_⟩
      by_cases last : k = index.val
      · subst last; simp_all
      · exact newest k y (by omega) hy newer
  · -- The first that is not bad.
    rename_i good none_yet
    simp only [is_bad, decide_eq_true_eq] at good
    subst none_yet
    simp only [ite_true]
    refine ⟨by omega, x, here, good, fun k y hk hy newer => ?_⟩
    by_cases last : k = index.val
    · subst last
      rw [here] at hy
      simp only [Option.some.injEq] at hy
      subst hy
      omega
    · exact h k y (by omega) hy
  · rename_i chosen some_yet
    subst some_yet
    have := h.1
    scalar_tac
  · -- One that is not bad, against the best so far.
    rename_i good some_yet
    simp only [is_bad, decide_eq_true_eq] at good
    subst some_yet
    obtain ⟨low, z', hz', good', newest⟩ := h
    have same : z' = s1 := by
      rw [List.getElem?_eq_getElem (by omega)] at hz'
      simp_all
    subst same
    by_cases newer : x.taken_ms > z'.taken_ms
    · simp only [newer, decide_true, ite_true]
      refine ⟨by omega, x, here, good, fun k y hk hy newer' => ?_⟩
      by_cases last : k = index.val
      · subst last
        rw [here] at hy
        simp only [Option.some.injEq] at hy
        subst hy
        omega
      · exact newest k y (by omega) hy (by scalar_tac)
    · simp only [newer, decide_false, Bool.false_eq_true, ite_false]
      refine ⟨by omega, z', hz', good', fun k y hk hy newer' => ?_⟩
      by_cases last : k = index.val
      · subst last
        rw [here] at hy
        simp only [Option.some.injEq] at hy
        subst hy
        scalar_tac
      · exact newest k y (by omega) hy newer'

theorem choose_loop_spec (s : Aeneas.Std.Slice snapshot.Snapshot) :
    snapshot.choose_loop s none 0#usize ⦃ best => Best s best s.val.length ⦄ := by
  unfold snapshot.choose_loop
  apply loop.spec_decr_nat
    (measure := fun (x : Option Std.Usize × Std.Usize) => s.val.length - x.2.val)
    (inv := fun (x : Option Std.Usize × Std.Usize) => x.2.val ≤ s.val.length ∧ Best s x.1 x.2.val)
  · intro ⟨best, index⟩ ⟨inside, h⟩
    simp only at inside h
    unfold snapshot.choose_loop.body
    by_cases more : index < s.len
    · simp only [more, ite_true]
      step with better_spec
      cases b
      · simp only [Bool.false_eq_true, ite_false] at *
        step as ⟨index1, next⟩
        exact ⟨by scalar_tac, by rw [next]; exact b_post, by scalar_tac⟩
      · simp only [ite_true] at *
        step as ⟨index1, next⟩
        exact ⟨by scalar_tac, by rw [next]; exact b_post, by scalar_tac⟩
    · simp only [more, ite_false]
      simp
      have : index.val = s.val.length := by scalar_tac
      rw [← this]; exact h
  · simp [Best]

theorem choose_spec (s : Aeneas.Std.Slice snapshot.Snapshot) :
    snapshot.choose s ⦃ c =>
      (∀ i, c = .Restore i →
        ∃ x, s.val[i.val]? = some x ∧ x.verdict = .Good ∧
          ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad) ∧
      (c = .NoneUsable ↔ ∀ y ∈ s.val, y.verdict = .Bad) ⦄ := by
  have at_index : ∀ y ∈ s.val, ∃ k : Nat, k < s.val.length ∧ s.val[k]? = some y := by
    intro y hy
    obtain ⟨k, hk⟩ := List.mem_iff_getElem?.mp hy
    exact ⟨k, (List.getElem?_eq_some_iff.mp hk).1, hk⟩
  unfold snapshot.choose
  step with choose_loop_spec as ⟨best, known⟩
  cases best with
  | none =>
    simp
    intro y hy
    obtain ⟨k, hk, at_k⟩ := at_index y hy
    exact known k y hk at_k
  | some b =>
    obtain ⟨low, x, hx, good, newest⟩ := known
    step as ⟨x', x'_post⟩
    have same : x = x' := by
      rw [List.getElem?_eq_getElem low] at hx
      simp_all
    subst same
    have not_all : ¬ ∀ y ∈ s.val, y.verdict = .Bad :=
      fun all => good (all x (List.mem_of_getElem? hx))
    have restored : ∃ x, s.val[b.val]? = some x ∧
        ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad := by
      refine ⟨x, hx, fun y hy newer => ?_⟩
      obtain ⟨k, hk, at_k⟩ := at_index y hy
      exact newest k y hk at_k newer
    cases verdict : x.verdict with
    | Bad => exact absurd verdict good
    | Unchecked =>
      simp only [WP.spec_ok]
      exact ⟨fun i hi => by simp at hi, fun h => by simp at h, fun all => absurd all not_all⟩
    | Good =>
      simp only [WP.spec_ok]
      refine ⟨fun i hi => ?_, fun h => by simp at h, fun all => absurd all not_all⟩
      simp only [snapshot.Choice.Restore.injEq] at hi
      subst hi
      obtain ⟨x', hx', newer⟩ := restored
      rw [hx] at hx'
      simp only [Option.some.injEq] at hx'
      subst hx'
      exact ⟨x, hx, verdict, newer⟩

theorem contract_store_snapshot_restores_newest_good :
    ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          ∃ c, snapshot.choose s = .ok c ∧
            ∀ i, c = .Restore i →
              ∃ x, s.val[i.val]? = some x ∧ x.verdict = .Good ∧
                ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad := by
  intro s
  obtain ⟨c, h, restored, -⟩ := ok_of_spec (choose_spec s)
  exact ⟨c, h, restored⟩

theorem contract_store_snapshot_empty_only_when_all_bad :
    ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          snapshot.choose s = .ok .NoneUsable ↔ ∀ y ∈ s.val, y.verdict = .Bad := by
  intro s
  obtain ⟨c, h, -, none_usable⟩ := ok_of_spec (choose_spec s)
  rw [h]
  simpa using none_usable

/-! ## Which snapshots to delete

A snapshot goes if `keep` or more are newer. Counting the newer ones gives every
snapshot a rank of its own, so exactly `keep` of them have a rank below `keep`. -/

/-- `j` counts as newer than `i`: a later time, or the same time and later in the list. -/
def Newer (f : Nat → Int) (i j : Nat) : Prop := f i < f j ∨ (f i = f j ∧ i < j)

instance (f : Nat → Int) (i j : Nat) : Decidable (Newer f i j) := by
  unfold Newer; infer_instance

/-- How many of the first `n` are newer than `i`. -/
def rank (f : Nat → Int) (n i : Nat) : Nat := ((Finset.range n).filter (Newer f i)).card

theorem rank_succ (f : Nat → Int) (n i : Nat) :
    rank f (n + 1) i = rank f n i + if Newer f i n then 1 else 0 := by
  unfold rank
  rw [Finset.range_add_one, Finset.filter_insert]
  split
  · rw [Finset.card_insert_of_notMem (by simp)]
  · rfl

theorem rank_le (f : Nat → Int) (n i : Nat) : rank f n i ≤ n := by
  simpa [rank] using Finset.card_filter_le (Finset.range n) (Newer f i)

theorem rank_lt (f : Nat → Int) (n i : Nat) (h : i < n) : rank f n i < n := by
  have : ((Finset.range n).filter (Newer f i)).card < (Finset.range n).card := by
    apply Finset.card_lt_card
    refine ⟨Finset.filter_subset _ _, fun all => ?_⟩
    have := all (Finset.mem_range.mpr h)
    simp [Newer] at this
  simpa [rank] using this

theorem rank_lt_rank (f : Nat → Int) (n i j : Nat) (hj : j < n) (h : Newer f i j) :
    rank f n j < rank f n i := by
  apply Finset.card_lt_card
  refine ⟨fun k hk => ?_, fun all => ?_⟩
  · simp only [Finset.mem_filter, Newer] at *
    refine ⟨hk.1, ?_⟩
    omega
  · have := all (Finset.mem_filter.mpr ⟨Finset.mem_range.mpr hj, h⟩)
    simp [Newer] at this

/-- Exactly `n - k` of `n` items have `k` or more newer ones. -/
theorem count_old (f : Nat → Int) (n k : Nat) :
    ((Finset.range n).filter (fun i => k ≤ rank f n i)).card = n - k := by
  have inj : Set.InjOn (rank f n) (Finset.range n) := by
    intro i hi j hj same
    simp only [Finset.coe_range, Set.mem_Iio] at hi hj
    by_contra differ
    have : Newer f i j ∨ Newer f j i := by unfold Newer; omega
    rcases this with h | h
    · have := rank_lt_rank f n i j hj h; omega
    · have := rank_lt_rank f n j i hi h; omega
  have onto : (Finset.range n).image (rank f n) = Finset.range n := by
    apply Finset.eq_of_subset_of_card_le
    · intro r hr
      obtain ⟨i, hi, rfl⟩ := Finset.mem_image.mp hr
      exact Finset.mem_range.mpr (rank_lt f n i (Finset.mem_range.mp hi))
    · rw [Finset.card_image_of_injOn inj]
  have : ((Finset.range n).filter (fun i => k ≤ rank f n i)).card =
      ((Finset.range n).filter (fun r => k ≤ r)).card := by
    conv_rhs => rw [← onto, Finset.filter_image]
    rw [Finset.card_image_of_injOn]
    exact inj.mono (by intro i hi; simp at *; exact hi.1)
  rw [this]
  have : (Finset.range n).filter (fun r => k ≤ r) = Finset.Ico k n := by
    ext r; simp; omega
  rw [this, Nat.card_Ico]

/-- The time of the snapshot at a place in the list. -/
def time (t : Aeneas.Std.Slice Std.I64) (k : Nat) : Int := (t.val[k]?.map (·.val)).getD 0

theorem time_at (t : Aeneas.Std.Slice Std.I64) (k : Nat) (h : k < t.val.length) :
    time t k = (t.val[k]).val := by
  simp [time, List.getElem?_eq_getElem h]

theorem newer_than_spec (t : Aeneas.Std.Slice Std.I64) (index : Std.Usize)
    (inside : index.val < t.val.length) :
    snapshot.newer_than_loop t index 0#usize 0#usize ⦃ r =>
      r.val = rank (time t) t.val.length index.val ⦄ := by
  unfold snapshot.newer_than_loop
  apply loop.spec_decr_nat
    (measure := fun (x : Std.Usize × Std.Usize) => t.val.length - x.2.val)
    (inv := fun (x : Std.Usize × Std.Usize) => x.2.val ≤ t.val.length ∧
      x.1.val = rank (time t) x.2.val index.val)
  · intro ⟨newer, other⟩ ⟨low, count⟩
    simp only at low count
    have small := rank_le (time t) other.val index.val
    have next := rank_succ (time t) other.val index.val
    unfold snapshot.newer_than_loop.body
    by_cases more : other < Slice.len t
    · have hother : other.val < t.val.length := by scalar_tac
      have t1 := time_at t other.val hother
      have t2 := time_at t index.val inside
      simp only [more, ite_true]
      step as ⟨a, ha⟩
      step as ⟨b, hb⟩
      rw [← ha] at t1
      rw [← hb] at t2
      have equal : a = b ↔ a.val = b.val :=
        ⟨fun h => by rw [h], fun h => IScalar.eq_of_val_eq h⟩
      have greater : a > b ↔ b.val < a.val := by simp
      have later : other > index ↔ index.val < other.val := by simp
      have known : rank (time t) (other.val + 1) index.val = newer.val +
          if b.val < a.val ∨ (b.val = a.val ∧ index.val < other.val) then 1 else 0 := by
        rw [next, count]
        simp only [Newer, t1, t2]
      have room : newer.val + 1 ≤ Usize.max := by scalar_tac
      simp only [equal, greater, later]
      split
      · step as ⟨n, hn⟩
        step as ⟨o, ho⟩
        refine ⟨by omega, ?_, by omega⟩
        rw [ho, known, hn, ite_eq_left (by omega)]
      · split
        · split
          · step as ⟨n, hn⟩
            step as ⟨o, ho⟩
            refine ⟨by omega, ?_, by omega⟩
            rw [ho, known, hn, ite_eq_left (by omega)]
          · step as ⟨o, ho⟩
            refine ⟨by omega, ?_, by omega⟩
            rw [ho, known, ite_eq_right (by omega)]; simp
        · step as ⟨o, ho⟩
          refine ⟨by omega, ?_, by omega⟩
          rw [ho, known, ite_eq_right (by omega)]; simp
    · simp only [more, ite_false]
      simp
      have : other.val = t.val.length := by scalar_tac
      rw [count, this]
  · simp [rank]
/-- Which snapshots go: those with `keep` or more newer ones. -/
theorem expired_loop_spec (t : Aeneas.Std.Slice Std.I64) (keep : Std.Usize) :
    snapshot.expired_loop t keep (alloc.vec.Vec.new Std.Usize) 0#usize ⦃ v =>
      v.val.map (·.val) = (List.range t.val.length).filter
        (fun i => keep.val ≤ rank (time t) t.val.length i) ⦄ := by
  unfold snapshot.expired_loop
  apply loop.spec_decr_nat
    (measure := fun (x : alloc.vec.Vec Std.Usize × Std.Usize) => t.val.length - x.2.val)
    (inv := fun (x : alloc.vec.Vec Std.Usize × Std.Usize) => x.2.val ≤ t.val.length ∧
      x.1.val.map (·.val) = (List.range x.2.val).filter
        (fun i => keep.val ≤ rank (time t) t.val.length i))
  · intro ⟨result, index⟩ ⟨low, sofar⟩
    simp only at low sofar
    have short : result.val.length ≤ index.val := by
      have h1 := congrArg List.length sofar
      have h2 := List.length_filter_le
        (fun i => decide (keep.val ≤ rank (time t) t.val.length i)) (List.range index.val)
      simp only [List.length_map, List.length_range] at h1 h2
      omega
    unfold snapshot.expired_loop.body
    by_cases more : index < Slice.len t
    · have inside : index.val < t.val.length := by scalar_tac
      simp only [more, ite_true, snapshot.newer_than]
      step with newer_than_spec as ⟨newer, hnewer⟩
      by_cases old : newer >= keep
      · have old' : keep.val ≤ rank (time t) t.val.length index.val := by scalar_tac
        simp only [old, ite_true]
        step as ⟨longer, hlonger⟩
        step as ⟨next, hnext⟩
        refine ⟨by omega, ?_, by omega⟩
        rw [hnext, hlonger, List.range_succ, List.filter_append, List.map_append, sofar]
        simp [old']
      · have old' : ¬ keep.val ≤ rank (time t) t.val.length index.val := by scalar_tac
        simp only [old, ite_false]
        step as ⟨next, hnext⟩
        refine ⟨by omega, ?_, by omega⟩
        rw [hnext, List.range_succ, List.filter_append, sofar]
        simp [old']
    · simp only [more, ite_false]
      simp
      have : index.val = t.val.length := by scalar_tac
      rw [sofar, this]
  · simp [alloc.vec.Vec.new]

theorem contract_store_snapshot_newest_stay :
    ∀ (t : Aeneas.Std.Slice Std.I64) (keep : Std.Usize),
          ∃ v, snapshot.expired t keep = .ok v ∧
            v.val.Nodup ∧ (∀ i ∈ v.val, i.val < t.val.length) ∧
            v.val.length = t.val.length - max 1 keep.val ∧
            ∀ i ∈ v.val, ∀ j < t.val.length, (∀ k ∈ v.val, k.val ≠ j) →
              ∀ x y, t.val[i.val]? = some x → t.val[j]? = some y → x.val ≤ y.val := by
  intro t keep
  obtain ⟨keep1, hkeep, same⟩ : ∃ keep1 : Std.Usize, keep1.val = max 1 keep.val ∧
      snapshot.expired t keep =
        snapshot.expired_loop t keep1 (alloc.vec.Vec.new Std.Usize) 0#usize := by
    by_cases none : keep = 0#usize
    · exact ⟨1#usize, by simp [none], by simp [snapshot.expired, none]⟩
    · exact ⟨keep, by scalar_tac, by simp [snapshot.expired, none]⟩
  obtain ⟨v, hv, places⟩ := ok_of_spec (expired_loop_spec t keep1)
  have member : ∀ j : Nat, (∃ k ∈ v.val, k.val = j) ↔
      j < t.val.length ∧ keep1.val ≤ rank (time t) t.val.length j := by
    intro j
    have : j ∈ v.val.map (·.val) ↔ j ∈ (List.range t.val.length).filter
        (fun i => keep1.val ≤ rank (time t) t.val.length i) := by rw [places]
    simpa using this
  refine ⟨v, by rw [same, hv], ?_, ?_, ?_, ?_⟩
  · apply List.Nodup.of_map (·.val)
    rw [places]
    exact List.nodup_range.filter _
  · intro i hi
    exact ((member i.val).mp ⟨i, hi, rfl⟩).1
  · have := congrArg List.length places
    rw [List.length_map] at this
    rw [this, ← hkeep, ← count_old (time t) t.val.length keep1.val]
    rfl
  · intro i hi j hj stays x y hx hy
    by_contra newer
    have hi' := (member i.val).mp ⟨i, hi, rfl⟩
    have hj' : ¬ keep1.val ≤ rank (time t) t.val.length j := by
      intro old
      obtain ⟨k, hk, hkj⟩ := (member j).mpr ⟨hj, old⟩
      exact stays k hk hkj
    have ti : time t i.val = x.val := by simp [time, hx]
    have tj : time t j = y.val := by simp [time, hy]
    have := rank_lt_rank (time t) t.val.length j i.val hi'.1 (Or.inl (by omega))
    omega

/-! ## Limits, migrations and clocks -/

theorem contract_store_retention_excess_rows :
    ∀ (rows limit : Std.U64),
          ∃ n, retention.excess_rows rows limit = .ok n ∧ n.val = rows.val - limit.val := by
  intro rows limit
  refine ⟨_, rfl, ?_⟩
  have := rows.hBounds
  simp only [core.num.U64.saturating_sub, UScalar.saturating_sub, UScalar.val]
  simp only [BitVec.toNat_ofNat, Nat.zero_max]
  apply Nat.mod_eq_of_lt
  simp only [UScalar.val] at this
  omega

/-- A subtraction that stops at the ends never exceeds what it started from. -/
theorem saturating_sub_le (x y : Std.I64) (h : 0 ≤ y.val) :
    (core.num.I64.saturating_sub x y).val ≤ x.val := by
  have hx := x.hBounds
  simp only [core.num.I64.saturating_sub, IScalar.saturating_sub]
  simp only [IScalar.val, BitVec.toInt_ofInt] at *
  simp only [IScalar.min_IScalarTy_I64_eq, IScalar.max_IScalarTy_I64_eq, I64.min, I64.max,
    I64.numBits] at *
  simp only [IScalarTy.numBits] at *
  norm_num at *
  rw [Int.bmod_eq_of_le (by omega) (by omega)]
  omega

theorem contract_store_retention_fresh_rows_stay :
    ∀ (now : Std.I64) (age : Std.U64),
          ∃ t, retention.oldest_kept now age = .ok t ∧ t.val ≤ now.val := by
  intro now age
  have hmax : (I64.rMax % 18446744073709551616).toNat = 9223372036854775807 := by rfl
  simp only [retention.oldest_kept, lift]
  simp [hmax]
  by_cases h : 9223372036854775807 < age.val
  · simp [h]
    have := now.hBounds
    simp only [IScalarTy.numBits] at this
    simp only [I64.rMin]
    omega
  · simp [h]
    apply saturating_sub_le
    rw [UScalar.hcast_val_eq]
    simp only [IScalarTy.numBits]
    rw [Int.bmod_eq_of_le (by omega) (by omega)]
    omega

theorem plan_loop_spec (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32) :
    migration.plan_loop recorded known 1#u32 0#usize ⦃ p =>
      ∀ i, p = .RunFrom i → i.val = recorded.val ∧ i.val ≤ known.val.length ∧
        ∀ k v, known.val[k]? = some v → v.val = k + 1 ⦄ := by
  unfold migration.plan_loop
  apply loop.spec_decr_nat (measure := fun (x : Std.U32 × Std.Usize) => known.val.length - x.2.val)
    (inv := fun (x : Std.U32 × Std.Usize) => x.1.val = x.2.val + 1 ∧ x.2.val ≤ known.val.length ∧
      ∀ k v, k < x.2.val → known.val[k]? = some v → v.val = k + 1)
  · intro ⟨expected, index⟩ ⟨next, inside, before⟩
    simp only at next inside before
    unfold migration.plan_loop.body
    step*
    · rename_i not_last
      have : expected.val ≠ U32.max := fun e => not_last (UScalar.eq_of_val_eq (by rw [e]; simp [core.num.U32.MAX, U32.rMax, U32.max, U32.numBits]))
      scalar_tac
    · refine ⟨by scalar_tac, by scalar_tac, ?_, by scalar_tac⟩
      intro k v h1 h2
      by_cases last : k = index.val
      · subst last
        rw [List.getElem?_eq_getElem (by scalar_tac)] at h2
        simp_all
      · exact before k v (by omega) h2
    · intro i hi
      simp only [migration.Plan.RunFrom.injEq] at hi
      have all : index.val = known.val.length := by scalar_tac
      have cast : (UScalar.cast .Usize recorded : Std.Usize).val = recorded.val := by
        rw [UScalar.cast_val_eq]
        apply Nat.mod_eq_of_lt
        have := known.property
        have : recorded.val < 2 ^ UScalarTy.Usize.numBits := by scalar_tac
        exact this
      refine ⟨by rw [← hi, i1_post, cast], by rw [← hi, i1_post, cast]; scalar_tac, ?_⟩
      intro k v hk
      exact before k v (by rw [all]; exact (List.getElem?_eq_some_iff.mp hk).1) hk
  · simp

theorem contract_store_migration_runs_what_is_missing :
    ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32),
          ∃ p, migration.plan recorded known = .ok p ∧
            ∀ i, p = .RunFrom i →
              i.val = recorded.val ∧ i.val ≤ known.val.length ∧
                ∀ k v, known.val[k]? = some v → v.val = k + 1 := by
  intro recorded known
  apply ok_of_spec
  unfold migration.plan
  by_cases empty : Slice.len known = 0#usize
  · simp [empty]
  · simp only [empty, ite_false]
    exact plan_loop_spec recorded known

theorem contract_store_migration_newer_is_left_alone :
    ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32) (i : Std.Usize),
          known.val.length < recorded.val → migration.plan recorded known ≠ .ok (.RunFrom i) := by
  intro recorded known i newer h
  obtain ⟨p, hp, claim⟩ := contract_store_migration_runs_what_is_missing recorded known
  rw [h] at hp
  simp only [Result.ok.injEq] at hp
  have := claim i hp.symm
  omega

theorem contract_store_due_after_clock_change :
    ∀ (now interval : Std.I64),
          due none now interval = .ok true ∧
            ∀ last : Std.I64, now.val < last.val → due (some last) now interval = .ok true := by
  intro now interval
  refine ⟨by simp [due], ?_⟩
  intro last h
  have h' : now < last := by scalar_tac
  simp [due, h']

end store_logic
