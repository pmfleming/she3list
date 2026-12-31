# Decisions

What the plan (section 4) left open, what was chosen, and why. Turso means
version 0.8.4 throughout. Numbers were measured on 30 and 31 December 2026.

## Several processes on one file

**Turso's multi-process mode alone is not safe enough.** `store-stress` starts
real processes that each write their own tables and read the others', kills them
with SIGKILL at random and starts them again. Afterwards it compares the file with
each worker's own record of what was committed.

| 0.8.4, 5 to 12 processes | Committed | Kills | Committed but lost | Engine panics |
|---|---|---|---|---|
| Bare engine, `synchronous=NORMAL`, 2 runs | 127,986 | 191 | at least 10 | not counted |
| Bare engine, `synchronous=FULL`, 2 runs | 48,849 | 177 | 3 | 2 workers |
| Bare engine and one lock of ours around opening and writing, 5 runs | 265,584 | 539 | 0 | 5 workers |
| This crate, 21 runs | 224,269 | 4,668 | 0 | 0 on a sound file |

In the runs with losses the integrity check still said `ok`: the rows were simply
gone. Upstream knows this (turso#11383, open, also on their main branch). The rows
of the last line exclude what a deliberately damaged file cost: 1,064 transactions
in four runs, all inside the window that the store itself reported. Most runs were
on a RAM disk, for the highest rate; two were on the real disk. The crate wrote
200 to 850 transactions a second, the bare engine 1,200 with `synchronous=FULL`.

So the crate has two locks of its own (`src/turns.rs`):

- **The write turn** (`she3list.write.lock`), exclusive: one opening, or one write
  transaction from before `BEGIN` to after `COMMIT`. The wait is bounded and
  retried at short uneven intervals.
- **The read lock** (`she3list.read.lock`): shared while reading, exclusive while
  the log is emptied. Turso frees a reader's slot in the wrong order (turso#7213,
  fixed after 0.8.4), so a checkpoint in another process can overlook a reader.
  Automatic checkpoints are off; the writer empties the log at 4 MiB if nobody
  reads, and insists at 32 MiB.

The holder of the write turn leaves a note in the lock's file. If it dies, the next
writer finds the note and cleans the shared index first, with readers kept out.
Without that, a writer killed while committing can make every later writer panic
(turso#9005).

**How far to trust it.** Good enough for this project's few small writes, given
these locks, snapshots and services that work without a database. The evidence is
testing, not proof, and the multi-process mode is marked experimental by its
authors. The tests kill processes; they do not cut the power. If it ever fails in
use, go to one file per namespace, below, where Turso runs in its normal mode.

**What one stuck process can do to the others.** The first and the last are tested
with SIGSTOP; the two in the middle follow from the design:

- Stopped inside a write: others' writes fail with `FileBusy` after `busy_wait`.
  Reads go on.
- Stopped while emptying the log, a matter of milliseconds: reads fail as well,
  after `read_limit`.
- Stopped inside a read: the log grows. At 256 MiB everybody closes the file once,
  and that waits for the stopped process.
- Stopped at any time while recovery is wanted: recovery waits for it. Replacing a
  file that somebody has open would be worse.

## Who recovers the file

- Every process holds a shared *session* lock while it has the file open.
- Opening and recovering happen under an exclusive *gate* lock.
- Whoever meets damage writes a *marker* file. Everybody sees it within `poll`
  (5 s) and closes the file.
- Whoever then holds the gate and gets the session lock exclusively is provably
  alone. Only that process checks, moves or restores.
- The first process to open the file always runs the complete integrity check.
- `logic/src/recovery.rs` has a test that explores every interleaving of three
  processes following these steps.

Three smaller choices:

- A process whose alarms prove false three times gives up its own store instead of
  stopping the others again.
- A missing database is restored if there is a snapshot, not replaced by an empty
  one.
- The main file is moved aside before its log, so an interruption cannot leave a
  database that opens without its last writes.

Turso trusts its shared index after a crash even if the log is damaged (turso#12615,
open). So a process that is alone deletes `-tshm` first, and Turso then reads and
verifies the log itself. If the end of the log is damaged, the transactions in it
are lost without a message; that is how SQLite logs work too.

## One file, or one per namespace

One file now, as the owner decided. To change to one file per namespace:
`Layout` in `src/files.rs` gives each namespace its own names; `session`, `turns`
and `snapshots` run once per file; the engine opens in normal mode; reading another
service's data opens a second file. The public interface already hides where a
namespace lives, so services would not change. Lost by it: reading two namespaces
in one consistent state, which nothing offers today.

## Engine versions

- Turso and all its engine crates are pinned to `=0.8.4`; pinning `turso` alone
  lets Cargo put a newer engine underneath.
- `she3list.engine` names the version in use. A process with another version stays
  out while the file is open, with a message. The database keeps a history.
- A version that finds itself alone with another's file first copies it and
  verifies the copy (`...-before-turso-<version>.db`). If it cannot read the file
  it changes nothing, because that may be the version and not the file. Only an
  explicit `request_recovery` goes further.
- Canary tests in `tests/turso_facts.rs` pass while a Turso fault exists and fail
  when it is fixed. Each names the code to delete then. There is none for lost
  commits or simultaneous opening (turso#10114): both depend on timing. For those,
  run the stress test with `--layer engine`.

News in 0.9 (pre-release on 30 December 2026) that matters here: the reader slot,
the dead writer's leftovers and `VACUUM INTO` reading a proper snapshot are fixed;
`PRAGMA wal_autocheckpoint` is new. Not fixed: turso#11383. There is no
notification when another process commits (turso#7397 asks for one), and nothing
that makes ATTACH across files atomic was found.

## What works in Turso, and what does not

- **`VACUUM INTO` works**, in both modes, also while others write, and it refuses to
  replace a file. Two faults: it copies the state its connection saw last, so the
  crate reads something first; and it cannot take a path with a quotation mark, so
  such a directory gets no snapshots and a clear error.
- **The integrity check works**: every page overwritten in the tests was found. It
  does not find a changed character inside a value, because the file has no
  checksums. Nothing in this crate finds that either.
- **A timeout around the async interface interrupts nothing**: a statement runs to
  its end inside one poll. The crate uses `turso::core`, which can stop a running
  statement, on one thread for writes and on Tokio's blocking threads for reads.
- **A transaction cannot learn about new tables.** When another process has just run
  a migration, the first read inside a transaction fails with "Database schema
  changed". The crate looks at the schema outside the transaction and reads again.
  Writes are not affected.
- **The engine can panic** on a damaged file. Panics are caught. One in the writer
  fences the namespace being served, and the file is opened again.

**Wrong or unworkable in the plan**: a shared file without locks of our own, as
above. "One writer, reads go around it" holds, except that nobody reads while the
log is emptied.

## Writing

- One thread per process writes. Namespaces take turns, one job each.
- A time limit runs from `BEGIN`, not from queueing. `busy_wait` limits the wait for
  other processes.
- `COMMIT` failed or was not heard: **uncertain**. The namespace is fenced until the
  service calls `reopen()`. The file is reopened for all, and others continue.
- When the file stays busy, a `submit` in a drop-oldest namespace is queued again;
  everything else is reported.
- `synchronous=FULL`: a confirmed write is meant to survive a power cut.
- Uncommitted pages stay in memory (`cache_spill=OFF`), so a transaction has a byte
  limit, 32 MiB by default.

## Namespaces

- Tables are named `<namespace>__...`. A check of the SQL text enforces it. It
  guards against mistakes, not against a hostile service: they all run as one user.
- Migrations are SQL only and run in one transaction. Each must stay inside its
  namespace, which is verified by comparing the schema before and after.
- Deleting old rows happens in transactions of its own, so a table may exceed its
  limit by a tenth, plus one transaction, for a moment. A service's write never
  fails because of old rows.

## Proofs

- **What is proved is `logic/` alone**, 29 contracts on its functions. They hold for
  every input, in the Lean model that Charon and Aeneas make of the code. The locks,
  the engine and the code around `logic/` are tested.
- **The contracts are attributes on the functions.** `tv-contract` is a macro crate
  that returns each item unchanged: the Lean model is the same with and without
  the attributes, and `logic/` still has no run-time dependency.
- **Overflow checks are demanded, not only set.** Cargo reads profiles from the
  workspace root, so a crate cannot turn them on for itself. `store-logic` asks the
  compiler and does not compile without them, in any workspace or profile.
- **The review cards are in `verification/cards.txt`**, because the ledger is not in
  Git. A card explains; it is not evidence.

## Not included

- **Import.** Dropped by the owner. The crate never touches the earlier daemons'
  files.
- **Deleting rejected files.** They pile up until somebody removes them;
  `health().set_aside` lists them.
- **Full-text search** and other experimental engine features.
