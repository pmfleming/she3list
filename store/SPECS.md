# Candidate contracts

What the pure core (`logic/`) promises. Each entry has an ID, the function it
governs, the promise in plain words, and a Lean statement over the model that
Charon and Aeneas make of the crate. The names are the generated ones:
`commit::settle` is `commit.settle`, and every function returns `Result`, where
`.ok x` means "returned `x` without panicking".

State on 31 December 2026: the whole crate translates, and every statement below
type-checks against the generated model. **Status** says whether a proof was
accepted by the Lean kernel or the promise is only tested so far. The proofs were
made to check the statements and are not kept here; they belong in the proof
repository.

A proof holds only for a build with overflow checks. `Cargo.toml` sets them for
`store-logic` in release builds; a workspace that includes this crate must repeat
that setting, because Cargo reads profiles from the root workspace only.

What no contract here covers: that the I/O layer asks these functions at the
right moment and does what they say, that Turso keeps its promises, and that file
locks work. Tests cover those.

## Outcome of a transaction

### STORE-COMMIT-1: `commit::settle`
Promise: a transaction is reported as stored if and only if its COMMIT succeeded.

Status: proved.
```lean
theorem settle_committed (c r : commit.Step) :
    commit.settle c r = .ok .Committed ↔ c = .Succeeded
```

### STORE-COMMIT-2: `commit::settle`
Promise: a transaction is reported as not stored only if no COMMIT was sent and the ROLLBACK succeeded. Everything else is uncertain.

Status: proved.
```lean
theorem settle_rolled_back (c r : commit.Step) :
    commit.settle c r = .ok .RolledBack ↔ c = .NotTried ∧ r = .Succeeded
```

## Life of a namespace

`apply` takes one namespace and returns one, so an event of one namespace cannot
change another. That needs no contract: the type says it.

### STORE-LIFE-1: `lifecycle::usable`
Promise: a namespace can be used only by the process that holds its ownership lock.

Status: proved.
```lean
theorem usable_needs_ownership (n : lifecycle.Namespace) :
    lifecycle.usable n = .ok true → n.owned = true
```

### STORE-LIFE-2: `lifecycle::apply`
Promise: a namespace fenced by an uncertain write stays fenced, whatever happens, until its service asks for a reopen.

Status: proved.
```lean
theorem fenced_stays (o : Bool) (e : lifecycle.Event) (h : e ≠ .ReopenRequested) :
    ∃ n, lifecycle.apply ⟨o, .Fenced⟩ e = .ok n ∧ n.state = .Fenced
```

### STORE-LIFE-3: `lifecycle::apply`
Promise: a disabled namespace stays disabled, with the same reason, until its service asks for a reopen.

Status: proved.
```lean
theorem disabled_stays (o : Bool) (r : lifecycle.Refusal) (e : lifecycle.Event)
    (h : e ≠ .ReopenRequested) :
    ∃ n, lifecycle.apply ⟨o, .Disabled r⟩ e = .ok n ∧
      n.state = .Disabled r
```

### STORE-LIFE-4: `lifecycle::apply`
Promise: a namespace becomes usable in one way only: its owner has prepared its tables.

Status: proved.
```lean
theorem usable_only_when_prepared (n m : lifecycle.Namespace) (e : lifecycle.Event)
    (before : lifecycle.usable n = .ok false) (step : lifecycle.apply n e = .ok m)
    (after : lifecycle.usable m = .ok true) : e = .Prepared ∧ n.owned = true
```

### STORE-LIFE-5: `lifecycle::apply`
Promise: after an uncertain write the namespace cannot be used.

Status: proved.
```lean
theorem uncertain_is_unusable (n m : lifecycle.Namespace)
    (step : lifecycle.apply n .UncertainWrite = .ok m) : lifecycle.usable m = .ok false
```

## Queues

### STORE-QUEUE-1: `queue::admit`
Promise: an accepted job never takes the queue past its limits.

Status: tested.
```lean
theorem accepted_fits (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize)
    (bytes incoming : Std.U64)
    (h : queue.admit rule l jobs bytes incoming = .ok .Accept) :
    jobs.val < l.jobs.val ∧ bytes.val + incoming.val ≤ l.bytes.val
```

### STORE-QUEUE-2: `queue::admit`
Promise: a namespace that chose "report failure" never loses a queued write to make room.

Status: proved.
```lean
theorem refuse_never_drops (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64) :
    queue.admit .Refuse l jobs bytes incoming ≠ .ok .DropOldest
```

### STORE-QUEUE-3: `queue::admit`
Promise: every job gets an answer; the arithmetic cannot overflow.

Status: tested.
```lean
theorem admit_answers (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize)
    (bytes incoming : Std.U64) :
    ∃ a, queue.admit rule l jobs bytes incoming = .ok a
```

### STORE-QUEUE-4: `queue::next_turn`
Promise: if any namespace has work, one that has work is served.

Status: tested.
```lean
theorem turn_has_work (w : Aeneas.Std.Slice Bool) (last : Std.Usize) :
    ∃ t, queue.next_turn w last = .ok t ∧
      (∀ i, t = some i → w.val[i.val]? = some true) ∧
      (t = none → ∀ b ∈ w.val, b = false)
```

### STORE-QUEUE-5: `queue::next_turn`
Promise: turns go round. No namespace with work stands between the last one served and the next, so none waits for more than one turn of each other.

Status: tested.
```lean
theorem turns_go_round (w : Aeneas.Std.Slice Bool) (last i : Std.Usize) (j : Nat)
    (h : queue.next_turn w last = .ok (some i)) (inside : last.val < w.val.length)
    (work : w.val[j]? = some true) :
    (i.val + w.val.length - last.val - 1) % w.val.length ≤
      (j + w.val.length - last.val - 1) % w.val.length
```

### STORE-QUEUE-6: `queue::after_busy`
Promise: when another process keeps the file busy, a write that must not be lost silently is reported to its caller.

Status: proved.
```lean
theorem busy_is_reported (resumable : Bool) :
    queue.after_busy .Refuse resumable = .ok .Report
```

## The file, and several processes

### STORE-RECOVERY-1: `recovery::open_action`
Promise: the database file is moved or replaced only by a process that has proved that nobody else has it open.

Status: proved.
```lean
theorem only_alone_replaces (s : recovery.Session) (m : Bool) (f : recovery.MainFile)
    (c : recovery.Check) (a : recovery.Action)
    (h : recovery.open_action s m f c = .ok a) (r : recovery.replaces_file a = .ok true) :
    s = .Exclusive
```

### STORE-RECOVERY-2: `recovery::open_action`
Promise: a database that is there is replaced only after a check has found it unreadable.

Status: proved.
```lean
theorem only_unreadable_is_replaced (s : recovery.Session) (m : Bool) (c : recovery.Check)
    (a : recovery.Action) (h : recovery.open_action s m .Present c = .ok a)
    (r : recovery.replaces_file a = .ok true) : c = .Unreadable
```

### STORE-RECOVERY-3: `recovery::open_action`
Promise: once recovery was asked for, nobody joins the processes that still have the file open.

Status: proved.
```lean
theorem nobody_joins_a_recovery (f : recovery.MainFile) (c : recovery.Check) :
    recovery.open_action .Shared true f c = .ok .StandBack
```

### STORE-RECOVERY-4: `recovery::open_action`
Promise: the first process to open the file does so only after a complete check.

Status: proved.
```lean
theorem first_opens_checked (m b : Bool) (f : recovery.MainFile) (c : recovery.Check)
    (h : recovery.open_action .Exclusive m f c = .ok (.Open b)) :
    f = .Present ∧ c = .Sound ∧ b = m
```

### STORE-RECOVERY-5: `recovery::suspect`
Promise: a process may raise only a fixed number of false alarms.

Status: proved.
```lean
theorem alarms_are_bounded (u l : Std.U32) :
    recovery.suspect u l = .ok .AskForRecovery ↔ u.val < l.val
```

### STORE-ENGINE-1: `recovery::engine_rule`
Promise: a process joins others on the file only with the engine version they use.

Status: proved.
```lean
theorem same_engine_or_out (f : recovery.MainFile) (same : Bool) :
    recovery.engine_rule .Shared f same = .ok .Go ↔ same = true
```

### STORE-ENGINE-2: `recovery::engine_rule`
Promise: a database written by another engine version is copied and verified before this one opens it.

Status: proved.
```lean
theorem copy_before_upgrade :
    recovery.engine_rule .Exclusive .Present false = .ok .SnapshotFirst
```

### STORE-LOG-1: `log::emptying`
Promise: a log shorter than four megabytes is left alone, and only one of 256 megabytes or more makes the processes close the file.

Status: tested.
```lean
theorem log_thresholds (n : Std.U64) :
    (log.emptying n = .ok .Leave ↔ n.val < 4194304) ∧
      (log.emptying n = .ok .CloseEverywhere ↔ 268435456 ≤ n.val)
```

## Snapshots, limits and migrations

### STORE-SNAPSHOT-1: `snapshot::choose`
Promise: a snapshot is restored only if it was checked and is good, and only if every newer one is bad.

Status: tested.
```lean
theorem restores_newest_good (s : Aeneas.Std.Slice snapshot.Snapshot) (i : Std.Usize)
    (h : snapshot.choose s = .ok (.Restore i)) :
    ∃ x, s.val[i.val]? = some x ∧ x.verdict = .Good ∧
      ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad
```

### STORE-SNAPSHOT-2: `snapshot::choose`
Promise: the store starts empty only if every snapshot is known to be bad.

Status: tested.
```lean
theorem empty_only_without_snapshots (s : Aeneas.Std.Slice snapshot.Snapshot) :
    snapshot.choose s = .ok .NoneUsable ↔ ∀ y ∈ s.val, y.verdict = .Bad
```

### STORE-SNAPSHOT-3: `snapshot::expired`
Promise: exactly the configured number of snapshots stays, at least one, and none that is deleted is newer than one that stays.

Status: tested.
```lean
theorem newest_snapshots_stay (t : Aeneas.Std.Slice Std.I64) (keep : Std.Usize) :
    ∃ v, snapshot.expired t keep = .ok v ∧
      v.val.length = t.val.length - max 1 keep.val ∧
      ∀ i ∈ v.val, ∀ j < t.val.length, (∀ k ∈ v.val, k.val ≠ j) →
        ∀ x y, t.val[i.val]? = some x → t.val[j]? = some y → x.val ≤ y.val
```

### STORE-RETENTION-1: `retention::excess_rows`
Promise: a sweep deletes as many rows as exceed the limit, and none if none do.

Status: proved.
```lean
theorem excess_is_the_difference (rows limit : Std.U64) :
    ∃ n, retention.excess_rows rows limit = .ok n ∧ n.val = rows.val - limit.val
```

### STORE-RETENTION-2: `retention::oldest_kept`
Promise: a row stamped now or later is never too old.

Status: tested.
```lean
theorem fresh_rows_stay (now : Std.I64) (age : Std.U64) :
    ∃ t, retention.oldest_kept now age = .ok t ∧ t.val ≤ now.val
```

### STORE-MIGRATION-1: `migration::plan`
Promise: migrations start with the first one the file has not had, and only from a list numbered 1, 2, 3, and so on.

Status: tested.
```lean
theorem runs_what_is_missing (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32) (i : Std.Usize)
    (h : migration.plan recorded known = .ok (.RunFrom i)) :
    i.val = recorded.val ∧ i.val ≤ known.val.length ∧
      ∀ k v, known.val[k]? = some v → v.val = k + 1
```

### STORE-MIGRATION-2: `migration::plan`
Promise: a file with a version this program does not know is left alone.

Status: tested.
```lean
theorem newer_is_left_alone (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32)
    (h : known.val.length < recorded.val) (i : Std.Usize) :
    migration.plan recorded known ≠ .ok (.RunFrom i)
```

### STORE-DUE-1: `due`
Promise: something that was never done, or was done in the future because the clock went back, is due.

Status: proved.
```lean
theorem due_after_clock_change (now interval : Std.I64) :
    due none now interval = .ok true ∧
      ∀ last : Std.I64, now.val < last.val → due (some last) now interval = .ok true
```
