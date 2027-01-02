-- Generated from the contracts in the Rust source. Do not edit.
-- Every `sorry` stands for a proof that Proof.lean must supply.
import StoreLogic.Model
open Aeneas Aeneas.Std Result ControlFlow Error
namespace store_logic

/-- store.commit.committed: A transaction is reported as stored if and only if its COMMIT succeeded and the file it was sent to was still the database afterwards. -/
theorem contract_store_commit_committed :
    ∀ (c r : commit.Step) (p : Bool),
          commit.settle c r p = .ok .Committed ↔ c = .Succeeded ∧ p = true :=
  sorry

/-- store.commit.rolled_back: A transaction is reported as not stored only if no COMMIT was sent and the ROLLBACK succeeded; everything else is uncertain. -/
theorem contract_store_commit_rolled_back :
    ∀ (c r : commit.Step) (p : Bool),
          (commit.settle c r p = .ok .RolledBack ↔ c = .NotTried ∧ r = .Succeeded) ∧
            (commit.settle c r p = .ok .Uncertain ↔
              ¬(c = .Succeeded ∧ p = true) ∧ ¬(c = .NotTried ∧ r = .Succeeded)) :=
  sorry

/-- store.directory.nothing_is_hidden: A layout is written down only where none is yet and where there is no database of the other layout. -/
theorem contract_store_directory_nothing_is_hidden :
    ∀ (r : Option directory.Files) (s p : Bool),
          (directory.enter r s p .Shared = .ok .WriteDown ↔ r = none ∧ p = false) ∧
            (directory.enter r s p .PerNamespace = .ok .WriteDown ↔ r = none ∧ s = false) :=
  sorry

/-- store.directory.one_layout: A process uses a directory exactly if the layout it wants is the one written down there. -/
theorem contract_store_directory_one_layout :
    ∀ (r : Option directory.Files) (s p : Bool) (w : directory.Files),
          directory.enter r s p w = .ok .Go ↔ r = some w :=
  sorry

/-- store.due.after_clock_change: Something that was never done, or was done in the future because the clock went back, is due. -/
theorem contract_store_due_after_clock_change :
    ∀ (now interval : Std.I64),
          due none now interval = .ok true ∧
            ∀ last : Std.I64, now.val < last.val → due (some last) now interval = .ok true :=
  sorry

/-- store.engine.copy_before_upgrade: A database written by another engine version is copied and verified before this one opens it. -/
theorem contract_store_engine_copy_before_upgrade :
    recovery.engine_rule .Exclusive .Present false = .ok .SnapshotFirst :=
  sorry

/-- store.engine.same_or_out: A process joins others on the file only with the engine version they use. -/
theorem contract_store_engine_same_or_out :
    ∀ (f : recovery.MainFile) (same : Bool),
          recovery.engine_rule .Shared f same = .ok .Go ↔ same = true :=
  sorry

/-- store.life.disabled_stays: A disabled namespace stays disabled, with the same reason, until its service asks for a reopen. -/
theorem contract_store_life_disabled_stays :
    ∀ (o : Bool) (r : lifecycle.Refusal) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Disabled r⟩ e = .ok n ∧ n.state = .Disabled r :=
  sorry

/-- store.life.fenced_stays: A namespace fenced by an uncertain write stays fenced, whatever happens, until its service asks for a reopen. -/
theorem contract_store_life_fenced_stays :
    ∀ (o : Bool) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Fenced⟩ e = .ok n ∧ n.state = .Fenced :=
  sorry

/-- store.life.uncertain_is_unusable: After an uncertain write the namespace cannot be used. -/
theorem contract_store_life_uncertain_is_unusable :
    ∀ (n m : lifecycle.Namespace),
          lifecycle.apply n .UncertainWrite = .ok m → lifecycle.usable m = .ok false :=
  sorry

/-- store.life.usable_needs_ownership: A namespace can be used only by the process that holds its ownership lock. -/
theorem contract_store_life_usable_needs_ownership :
    ∀ (n : lifecycle.Namespace), lifecycle.usable n = .ok true → n.owned = true :=
  sorry

/-- store.life.usable_only_when_prepared: A namespace becomes usable in one way only: its owner has prepared its tables. -/
theorem contract_store_life_usable_only_when_prepared :
    ∀ (n m : lifecycle.Namespace) (e : lifecycle.Event),
          lifecycle.usable n = .ok false → lifecycle.apply n e = .ok m →
            lifecycle.usable m = .ok true → e = .Prepared ∧ n.owned = true :=
  sorry

/-- store.log.thresholds: A log shorter than four megabytes is left alone, and only one of 256 megabytes or more makes the processes close the file. -/
theorem contract_store_log_thresholds :
    ∀ (n : Std.U64),
          (log.emptying n = .ok .Leave ↔ n.val < 4194304) ∧
            (log.emptying n = .ok .CloseEverywhere ↔ 268435456 ≤ n.val) :=
  sorry

/-- store.migration.newer_is_left_alone: A file with a version this program does not know is left alone. -/
theorem contract_store_migration_newer_is_left_alone :
    ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32) (i : Std.Usize),
          known.val.length < recorded.val → migration.plan recorded known ≠ .ok (.RunFrom i) :=
  sorry

/-- store.migration.runs_what_is_missing: There is always an answer, and migrations start with the first one the file has not had, and only from a list numbered 1, 2, 3, and so on. -/
theorem contract_store_migration_runs_what_is_missing :
    ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32),
          ∃ p, migration.plan recorded known = .ok p ∧
            ∀ i, p = .RunFrom i →
              i.val = recorded.val ∧ i.val ≤ known.val.length ∧
                ∀ k v, known.val[k]? = some v → v.val = k + 1 :=
  sorry

/-- store.queue.accepted_fits: An accepted job never takes the queue past its limits. -/
theorem contract_store_queue_accepted_fits :
    ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit rule l jobs bytes incoming = .ok .Accept →
            jobs.val < l.jobs.val ∧ bytes.val + incoming.val ≤ l.bytes.val :=
  sorry

/-- store.queue.admit_answers: Every job gets an answer; the arithmetic cannot overflow. -/
theorem contract_store_queue_admit_answers :
    ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          ∃ a, queue.admit rule l jobs bytes incoming = .ok a :=
  sorry

/-- store.queue.busy_is_reported: When another process keeps the file busy, a write that must not be lost silently is reported to its caller. -/
theorem contract_store_queue_busy_is_reported :
    ∀ (resumable : Bool), queue.after_busy .Refuse resumable = .ok .Report :=
  sorry

/-- store.queue.nobody_is_passed_twice: Over any run of turns, nobody who waits is passed over by more than one turn of each other: before a namespace gets a second turn, everyone who had work all the time has had one. -/
theorem contract_store_queue_nobody_is_passed_twice :
    ∀ (w : Nat → Aeneas.Std.Slice Bool) (turn : Nat → Std.Usize) (n a b j : Nat), a < b →
          (∀ k, a ≤ k → k ≤ b →
            (w k).val.length = n ∧ (w k).val[j]? = some true ∧
              queue.next_turn (w k) (turn k) = .ok (some (turn (k + 1)))) →
          turn (a + 1) = turn (b + 1) →
            ∃ k, a ≤ k ∧ k ≤ b ∧ (turn (k + 1)).val = j :=
  sorry

/-- store.queue.refuse_never_drops: A namespace that chose to be told of failures never loses a queued write to make room. -/
theorem contract_store_queue_refuse_never_drops :
    ∀ (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit .Refuse l jobs bytes incoming ≠ .ok .DropOldest :=
  sorry

/-- store.queue.turn_has_work: If any namespace has work, one that has work is served. -/
theorem contract_store_queue_turn_has_work :
    ∀ (w : Aeneas.Std.Slice Bool) (last : Std.Usize),
          ∃ t, queue.next_turn w last = .ok t ∧
            (∀ i, t = some i → w.val[i.val]? = some true) ∧
            (t = none → ∀ b ∈ w.val, b = false) :=
  sorry

/-- store.queue.turns_go_round: Turns go round: no namespace with work stands between the last one served and the next, so none waits for more than one turn of each other. -/
theorem contract_store_queue_turns_go_round :
    ∀ (w : Aeneas.Std.Slice Bool) (last i : Std.Usize) (j : Nat),
          queue.next_turn w last = .ok (some i) → last.val < w.val.length → w.val[j]? = some true →
            (i.val + w.val.length - last.val - 1) % w.val.length ≤
              (j + w.val.length - last.val - 1) % w.val.length :=
  sorry

/-- store.recovery.a_choice_is_for_one_database: What a person has chosen for a database is over, and not carried out, once another one is there: one that somebody has put in its place, or the new one itself. -/
theorem contract_store_recovery_a_choice_is_for_one_database :
    ∀ (placing : Bool) (about : recovery.About),
          recovery.is_over true placing about true = .ok false → placing = false ∧ about = .This :=
  sorry

/-- store.recovery.alarms_are_bounded: A process may raise only a fixed number of false alarms. -/
theorem contract_store_recovery_alarms_are_bounded :
    ∀ (u l : Std.U32), recovery.suspect u l = .ok .AskForRecovery ↔ u.val < l.val :=
  sorry

/-- store.recovery.an_answer_is_for_its_problem: An answer replaces a database that is still there only if the last look finds the very problem that the person was asked about. -/
theorem contract_store_recovery_an_answer_is_for_its_problem :
    ∀ (a b : recovery.Action) (w : recovery.Chosen) (asked : Option recovery.Diagnosis)
            (found : recovery.Diagnosis),
          w ≠ .Nothing → recovery.carried_out a true w asked found = .ok b →
            recovery.replaces_file b = .ok true → asked = some found :=
  sorry

/-- store.recovery.asked_is_waited_for: Once a person has been asked about a database, nothing takes its place until he has answered, whatever the owner has laid down for damage, and whatever was begun without him. Only a replacement that he himself has chosen is finished. -/
theorem contract_store_recovery_asked_is_waited_for :
    ∀ (b : recovery.Begun) (s : recovery.Session) (m : Bool) (f : recovery.MainFile)
            (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          b = .No ∨ b = .Unasked →
            recovery.choice_now none true b f = .ok w → recovery.open_action s m f c w d = .ok a →
              recovery.replaces_file a = .ok true → a = .Create ∧ f = .Absent :=
  sorry

/-- store.recovery.asks_if_there_are_copies: A database starts empty without a question exactly if its owner has laid that down for a namespace without snapshots, whether the damaged one is kept or deleted. -/
theorem contract_store_recovery_asks_if_there_are_copies :
    ∀ (c : recovery.Copies),
          recovery.on_damage c = .ok .StartEmpty ↔ c = .OnlyDamaged ∨ c = .Never :=
  sorry

/-- store.recovery.deleted_as_laid_down: As it is laid down, and as a person is told who is asked, a database that is replaced is deleted exactly if its namespace may keep nothing, or if he chooses to delete it. -/
theorem contract_store_recovery_deleted_as_laid_down :
    ∀ (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes c r = .ok true ↔ c = .Never ∨ r = some .DeleteAndStartEmpty :=
  sorry

/-- store.recovery.done_as_chosen: A snapshot is restored only if that was chosen, and an empty database takes the place of an earlier one only if that was chosen, or if nothing was and its owner has laid it down. -/
theorem contract_store_recovery_done_as_chosen :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage),
          (recovery.open_action s m f c w d = .ok .Restore → w = .Restore) ∧
            (recovery.open_action s m f c w d = .ok .StartEmpty →
              w = .Empty ∨ (w = .Nothing ∧ d = .StartEmpty)) :=
  sorry

/-- store.recovery.done_as_told: Whoever was told that the old database is deleted, or that it is kept, gets exactly that, whatever is laid down by the time it is done. -/
theorem contract_store_recovery_done_as_told :
    ∀ (told : Bool) (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes_now (some told) c r = .ok told ∧
            recovery.deletes_now none c r = recovery.deletes c r :=
  sorry

/-- store.recovery.each_time_means_each_time: A namespace that asks each time never has a database replaced unless a person has chosen that, whether he was asked before or not, and whatever was begun without him. -/
theorem contract_store_recovery_each_time_means_each_time :
    ∀ (r : Option recovery.Request) (asked m : Bool) (b : recovery.Begun)
            (s : recovery.Session) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          r = none ∨ r = some .TryAgain → b = .No ∨ b = .Unasked →
            recovery.on_damage .AskEachTime = .ok d → recovery.choice_now r asked b f = .ok w →
              recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
                a = .Create ∧ f = .Absent :=
  sorry

/-- store.recovery.first_opens_checked: The first process to open the file does so only after a complete check. -/
theorem contract_store_recovery_first_opens_checked :
    ∀ (m b : Bool) (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage),
          recovery.open_action .Exclusive m f c w d = .ok (.Open b) →
            f = .Present ∧ c = .Sound ∧ b = m :=
  sorry

/-- store.recovery.nobody_joins: Once recovery was asked for, nobody joins the processes that still have the file open. -/
theorem contract_store_recovery_nobody_joins :
    ∀ (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage),
          recovery.open_action .Shared true f c w d = .ok .StandBack :=
  sorry

/-- store.recovery.nothing_replaced_unasked: While nobody has chosen, a database that was there is not replaced, unless its owner has laid down that damage starts empty. -/
theorem contract_store_recovery_nothing_replaced_unasked :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (a : recovery.Action),
          recovery.open_action s m f c .Nothing .Ask = .ok a → recovery.replaces_file a = .ok true →
            a = .Create ∧ f = .Absent :=
  sorry

/-- store.recovery.only_alone_replaces: The database file is made, moved or replaced only by a process that has proved that nobody else has it open. -/
theorem contract_store_recovery_only_alone_replaces :
    ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
            s = .Exclusive :=
  sorry

/-- store.recovery.only_the_open_question: A request is carried out exactly if it answers the question that is open, no other one is being carried out, and it is one of the answers offered: a snapshot only if there is a good one, and to delete the database only where that is left to the person. -/
theorem contract_store_recovery_only_the_open_question :
    ∀ (o : Option Std.I64) (a : Std.I64) (snapshot busy : Bool) (c : recovery.Copies)
            (r : recovery.Request),
          recovery.consider o a snapshot c busy r = .ok .Accept ↔
            o = some a ∧ busy = false ∧ (r = .RestoreSnapshot → snapshot = true) ∧
              (r = .DeleteAndStartEmpty → c = .AskEachTime) :=
  sorry

/-- store.recovery.only_unreadable_is_replaced: A database that is there is replaced only after a check has found it unreadable, or if a check could not tell and a person has chosen to replace it. A sound or newer one never is, whatever was chosen. -/
theorem contract_store_recovery_only_unreadable_is_replaced :
    ∀ (s : recovery.Session) (m : Bool) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok true →
            c = .Unreadable ∨ (c = .Unclear ∧ w ≠ .Nothing) :=
  sorry

/-- store.recovery.trying_again_leaves_the_file: Whoever asks to try again never has a database replaced that is there, also if a replacement was written down before and has not touched it. -/
theorem contract_store_recovery_trying_again_leaves_the_file :
    ∀ (asked m : Bool) (b : recovery.Begun) (s : recovery.Session) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.choice_now (some .TryAgain) asked b .Present = .ok w →
            recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok false :=
  sorry

/-- store.recovery.trying_again_replaces_nothing: To try again is a choice of its own, and it replaces nothing, whatever is found and whatever the owner has laid down for damage. Only where there never was a database, one is made. -/
theorem contract_store_recovery_trying_again_replaces_nothing :
    ∃ w, recovery.chosen_by .TryAgain = .ok w ∧
          ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
              (d : recovery.Damage) (a : recovery.Action),
            recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
              a = .Create ∧ f = .Absent :=
  sorry

/-- store.retention.excess_rows: A sweep deletes as many rows as exceed the limit, and none if none do. -/
theorem contract_store_retention_excess_rows :
    ∀ (rows limit : Std.U64),
          ∃ n, retention.excess_rows rows limit = .ok n ∧ n.val = rows.val - limit.val :=
  sorry

/-- store.retention.fresh_rows_stay: A row stamped now or later is never too old. -/
theorem contract_store_retention_fresh_rows_stay :
    ∀ (now : Std.I64) (age : Std.U64),
          ∃ t, retention.oldest_kept now age = .ok t ∧ t.val ≤ now.val :=
  sorry

/-- store.snapshot.empty_only_when_all_bad: The store says that there is nothing to restore only if every snapshot is known to be bad. -/
theorem contract_store_snapshot_empty_only_when_all_bad :
    ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          snapshot.choose s = .ok .NoneUsable ↔ ∀ y ∈ s.val, y.verdict = .Bad :=
  sorry

/-- store.snapshot.newest_stay: Exactly the configured number of snapshots stays, at least one, and none that is deleted is newer than one that stays. -/
theorem contract_store_snapshot_newest_stay :
    ∀ (t : Aeneas.Std.Slice Std.I64) (keep : Std.Usize),
          ∃ v, snapshot.expired t keep = .ok v ∧
            v.val.Nodup ∧ (∀ i ∈ v.val, i.val < t.val.length) ∧
            v.val.length = t.val.length - max 1 keep.val ∧
            ∀ i ∈ v.val, ∀ j < t.val.length, (∀ k ∈ v.val, k.val ≠ j) →
              ∀ x y, t.val[i.val]? = some x → t.val[j]? = some y → x.val ≤ y.val :=
  sorry

/-- store.snapshot.restores_newest_good: There is always an answer, and a snapshot is restored only if it was checked and is good, and only if every newer one is bad. -/
theorem contract_store_snapshot_restores_newest_good :
    ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          ∃ c, snapshot.choose s = .ok c ∧
            ∀ i, c = .Restore i →
              ∃ x, s.val[i.val]? = some x ∧ x.verdict = .Good ∧
                ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad :=
  sorry

end store_logic
