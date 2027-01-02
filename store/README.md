# store

The project database, on Turso 0.8.4. Each service writes its own namespace and keeps
working when the database does not. There are two layouts: a file for each namespace,
which only its owner opens and which is the default, or one file that several processes
open through this crate.

If you are about to move a daemon onto the store, read
[What a daemon does to use the store](#what-a-daemon-does-to-use-the-store).

```no_run
use store::{Overflow, Registration, Store, StoreConfig, TableLimit, WriteError, sql};

# async fn service() -> Result<(), Box<dyn std::error::Error>> {
// 1. Say what this process writes. A released migration is never edited.
let notes = Registration::new("notes", "she3list.notes", Overflow::Refuse)
    .migration(
        "CREATE TABLE notes__all(
             id INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, body TEXT NOT NULL
         ) STRICT;",
    )
    .limit(TableLimit::KeepNewest {
        table: "notes__all",
        order_by: "at_ms",
        max_rows: 10_000,
        max_age: None,
    });

// 2. Start. This returns at once and cannot fail, whatever state the file is in.
let store = Store::start(StoreConfig::new("/home/me/.local/state/she3list"), vec![notes]);
let namespace = store.namespace("notes");

// 3. Ask each time. `Err` says why there is no database now; go on without it.
match namespace.ready() {
    Ok(ready) => {
        let insert = "INSERT INTO notes__all(at_ms, body) VALUES (?1, ?2)";
        match ready.write(vec![sql!(insert, 1_i64, "hello")]).await {
            Ok(_) => {} // on disk
            Err(WriteError::Uncertain(_)) => {
                // It may be stored or not. Reopen, read again, then decide.
                namespace.reopen();
            }
            Err(error) => eprintln!("not stored: {error}"),
        }
        for row in ready.query(sql!("SELECT body FROM notes__all")).await? {
            println!("{:?}", row.text(0));
        }
    }
    Err(unavailable) => eprintln!("{unavailable}"),
}
# Ok(()) }
```

## What a service needs to know

- **Names.** Every table, index and trigger of namespace `notes` is called
  `notes__...`. Statements that name anything else are refused, as are `PRAGMA`,
  `ATTACH` and transaction control.
- **Every table has a limit**: `KeepNewest` deletes old rows in the background,
  `RefuseBeyond` refuses the write that would exceed it.
- **Writing.** `write` stores a list of statements together and answers when they are
  on disk. `submit` queues them and returns; use it for logs, with
  `Overflow::DropOldest`. `transaction` is for reading before writing. While it is
  open nobody else in the same namespace can write (in the shared file: **nobody at all,
  in any process**), so do not wait for anything else inside it; after
  `transaction_limit` it is rolled back. A change is confirmed only if the file is still the database
  when it is on disk. If somebody has deleted or replaced the file or its log, the caller hears
  `Unavailable` with `Waiting(Recovery)`, and nothing is stored; if that happened during the
  commit itself, `Uncertain`.
- **Reading another service's data.** Ask that service over its socket.
  `store.reader(ReadOnly { .. })` answers `ReadError::OwnedElsewhere` for a namespace
  that this process does not own. Only in the shared file can it read another one, and
  there it checks that one's identity and schema version at every read.
- **States.** `Waiting` comes back by itself, except for `Waiting::Choice`: the database
  cannot be opened, and a person chooses what to do. `Disabled` (a failed or unknown
  newer migration, a foreign namespace) and `Fenced` (an uncertain write) wait for
  `reopen()`.
- **Same settings, same version.** All processes use the same directory, the same
  layout and, on one file, the same Turso version. A process with another one is kept
  out with a message. `busy_wait` must be longer than every `transaction_limit`.
- **Health.** `store.health()` has each namespace's state and reason, queue depth
  and counts, the last snapshot, the last recovery and what it lost.
- **Tests.** The `testing` feature has `TestStore::unavailable`,
  `TestStore::break_database` and faults to switch on.

## What a daemon does to use the store

**1. Open.** Normally one `Store` in the whole process, with every namespace it writes. [Two
are possible](#two-stores-in-one-process), if each has its own namespaces. All daemons use the same directory and leave `files` as it is. `Store::start` returns
at once. Start serving without waiting for it, and keep the live state in memory: the
daemon has to work without a store, for minutes or for ever.

```no_run
# use store::{Copies, Overflow, Registration, Store, StoreConfig};
# fn start(directory: &str) -> Store {
let clip = Registration::new("clip", "she3list.clip", Overflow::Refuse)
    // .migration(..) and a .limit(..) for every table
    .large_writes()          // only if it writes more than about 4 MiB at once
    .copies(Copies::AskEachTime) // only if the owner has said so for these data
    .with_contents();        // only for contents that are too large for rows
Store::start(StoreConfig::new(directory), vec![clip])
# }
```

**2. Choose the settings.** Each is for one namespace, and the default is the safe one.

| Setting | Default | Change it if |
|---|---|---|
| `transaction_limit` | 1 s | it writes large batches: `large_writes()` sets 4 s |
| `write_cache_kib`, for the connection that writes | 1 MiB | the same: `large_writes()` sets 64 MiB. The connections that read have `StoreConfig::read_cache_kib`, 1 MiB each. |
| `max_transaction_bytes` | 32 MiB | hardly ever. Split the batch. |
| `copies` | `Copies::Snapshots` | the data may not lie about in copies, or are not worth them. All three others take no snapshots. `Copies::AskEachTime`: a person is asked about a damaged or missing database, as by default, and also whether it is deleted or kept aside. `Copies::OnlyDamaged`: it starts empty at once, without a question, and the damaged file is kept under another name. `Copies::Never`: the same, but the damaged file is deleted. [All that each promises](DECISIONS.md#a-namespace-without-copies). |
| `contents` | no | it has contents too large for rows, see 5. |

**3. Use it, and expect it to be gone.** Call `namespace.ready()` before each piece of
work. An error of the kind `Waiting(..)` means: go on from memory, do not store, and do not
queue writes for later without a limit. A `Ready` that was kept from before the database was
gone stays refused, so what the daemon remembers cannot get into another database by
accident. After it comes back, **read everything again**: the database may be an older one or
empty. It can go and come back between two looks, so do not rely on having seen it gone:
`ready.opening()` is a number that goes up by one at every opening. Keep it with what you have
read, and read again when `ready()` shows another one. It is also in
`health().namespaces[..].openings`. `namespace.changes()` wakes a task at every change.

**4. Pass the choice to the person.** If the database is missing or damaged the store
changes nothing. `namespace.broken()` then says what is wrong and what can be done, and
`namespace.recover()` does what was chosen. The types are plain values; the crate does not
prescribe how the daemon writes them into its socket.

```no_run
# use store::{Namespace, NotDone, Request};
# fn tell_the_shell(_: String) {}
# async fn asked_by_the_shell(namespace: Namespace, found_ms: i64, request: Request) {
// In the state that the shell reads:
if let Some(broken) = namespace.broken() {
    // broken.problem       Missing, Damaged, Unclear, ForeignLog, MissingLog or OtherEngine
    // broken.detail        what exactly was found
    // broken.snapshot_ms   when the newest good snapshot was taken, if there is one
    // broken.last_write_ms when the database was last written: what lies between is lost
    // broken.choices()     which buttons to show; nothing else is accepted
    // broken.deletes       StartEmpty deletes the old file, and does not keep it aside
    // broken.found_ms      goes back with the answer
    tell_the_shell(format!("{broken}"));
}
// When the shell answers with one of the choices:
match namespace.recover(found_ms, request).await {
    Ok(()) => {} // ready again: read everything anew
    Err(NotDone::StillBroken(now)) => tell_the_shell(format!("{now}")),
    // NotBroken, Outdated and AlreadyAsked: show what `broken()` says now.
    Err(other) => tell_the_shell(other.to_string()),
}
# }
```

- **There are four choices, and never all of them.** `RestoreSnapshot` if there is a good one;
  `StartEmpty`, which keeps the old file under another name unless `deletes` says otherwise;
  `DeleteAndStartEmpty` only with `Copies::AskEachTime`, where the person decides that each
  time; and `TryAgain`.
- **To wait is to ask for nothing.** The daemon runs on without persistence, for as long
  as the person likes, also over restarts: each start looks again and asks again. What
  happens meanwhile is in memory only and lost with the process. The store looks again by
  itself in two cases: the file has changed, or it is `Unclear`, `ForeignLog` or `MissingLog` and
  may work the next time, with pauses that grow to 32 times `retry`, about a minute.
- **Once a person has been asked, nothing is replaced until he answers**, also in a namespace
  whose damage otherwise starts empty, and also after a restart, even if the next version of
  the daemon registers other `copies`. If the store cannot write down that it asks, it does not
  ask yet, and `ready()` says why.
- **`TryAgain` never replaces a database that is there.** It is the button for "I have put the
  file back". Only a replacement that has already removed the database is finished.
- **A file is put back with its own log or with none.** The log is the file with the same name
  and the ending `-wal`. Whoever puts a backup in the place of the database removes the old log
  first, or puts the backup's own one there. A log that is left over from the old database would
  be read into the backup, and its rows would take the place of the backup's. The store notices
  that in the usual cases, reads neither and asks (`ForeignLog`; tell a person what `detail` says).
  Then remove the log, or choose anything but `TryAgain`: the store sets the log aside, checks
  the file by itself and opens it if it is sound. What it cannot notice is in
  [DECISIONS.md](DECISIONS.md#a-file-that-somebody-puts-there). A daemon whose data are worth no
  question calls `go_on_without_log`, which does the same and never replaces the database.
- **A log that is deleted while the database is in use costs nothing** in a file for one namespace: the
  store notices, closes the file and saves what was in the log. If the process was killed before that, the
  changes since `last_write_ms` are gone. The store asks, and the problem has a name of its own,
  `MissingLog`: a complete check has found the database itself sound. So a daemon whose data are worth
  no question can give this one answer by itself. Here `TryAgain` opens the database without them,
  and the other choices replace it, although it is sound. A snapshot that is newer than
  `last_write_ms` has more of them.
- **A sound database is never replaced**, except for one without its log, whatever was asked: it is checked once more
  first, and opened if nothing is wrong with it. If somebody puts another file there after that
  check, that one is neither deleted nor set aside, and looked at from the beginning.
- `Ok` means that the namespace can be used. `Unavailable` can also come after the database
  was replaced: a migration may fail on the restored data, or another process may have the
  namespace. A fenced or disabled namespace comes back with an `Ok`, and with nothing less.
- An answer needs the `found_ms` of the question. So one that comes late, twice or from an
  old dialog does nothing. Of two at the same time, one is carried out.
- `recover` can take as long as copying the database, and in the shared file up to
  `open_wait` longer, until the others have closed it. If the process is killed, the next
  one finishes what was chosen, as the person was told, and does not ask again. It does ask
  again if another file is there by then.
- Show the loss afterwards: `health().files[..].last_recovery` has the time of the snapshot,
  of the last write, and the new name of the old file.

**5. Large contents.** With `with_contents()`, `ready.contents()` is a private directory,
`she3list.<namespace>.db-contents`, that belongs to the database. Only the owner gets it,
and when the database starts empty the directory goes with the old one: under its new name,
or for good if the database is deleted. The store never looks inside, so the daemon does the rest:

- Write the file under a temporary name, `sync_all`, rename, sync the directory, then write
  the row. Delete the row first, then the file.
- At each `ready` after a pause, delete files that no row names.
- They are in no snapshot. After a restore, a row can name a file that is gone: treat that
  entry as lost.
- To wipe, delete the rows and then every file in the directory, and everything that
  `health().set_aside` lists: a damaged database that was kept aside, and logs that were not its
  own. The files are gone then.
  What was in rows stays in unused parts of the database until something is written over it;
  see "A wipe" in [DECISIONS.md](DECISIONS.md#a-namespace-without-copies).

**6. Test** with the feature `testing`:

- the daemon starts, serves and stops with `TestStore::unavailable`, and picks the store up
  when `faults.clear()` brings it back;
- the store goes away in the middle: `faults.once(Fault::Damage)`, then a write;
- `break_database`: the state that the shell gets, each of `choices()` through the socket,
  with a snapshot and without one, and an answer that comes too late;
- after each of them but `TryAgain` the daemon does not go on with what it remembers, and
  neither after `store.request_check(..)`, which closes and opens the database;
- with `Copies::AskEachTime`: until the answer nothing is recorded, and a second start asks
  again;
- with `Copies::Never` and `Copies::OnlyDamaged`: delete the file, and see that it starts
  empty without a question;
- an `Uncertain` write (`Fault::CommitUnheard`, `Fault::CommitLost`) is neither repeated
  nor assumed;
- the largest batch it can produce stays inside its limits.

## Two stores in one process

One `Store` with several namespaces is enough to keep them apart on disk: each has its own
file, writer thread, snapshots and question. A daemon may still start a `Store` for each, for
example so that nothing in its code can mix up two kinds of data. Then, with a file for each
namespace:

- Both get the same directory. Each registers only its own namespaces.
- `health()`, `snapshot()`, `request_check()` and `shutdown()` are about one store. So the
  daemon asks both, shows both, and shuts both down before it ends, at the same time and not
  one after the other, because each may take the whole limit.
- Neither knows the other's namespaces: `namespace()` of the wrong store answers
  `NotRegistered`.
- The same namespace in both does not work: the second waits as `OwnedElsewhere`, as it would
  in another process, until the first store has ended. A daemon that starts its store anew
  first waits for `shutdown()` of the old one.

In the shared file there is one `Store` for a process, and a second one on the same directory
is refused as long as the first has the file open. That includes one that only reads.

## What changed for a daemon in the last week of 2026

For a daemon that was written against an earlier state of this crate. The compiler finds the
first group; the second it does not.

What no longer compiles:

- **`Request` has `DeleteAndStartEmpty`, `Copies` has `AskEachTime`.** A `match` on either
  needs an arm more. In the daemon's own API too: the shell has to be able to send the new
  request, if the daemon registers `Copies::AskEachTime`.
- **`NotDone` has `NotOffered`**: the request is not one of `choices()`, and nothing was
  touched. Treat it like `Outdated`: show what `broken()` says now. It comes from a shell that
  shows fixed buttons.
- **`Broken` has `copies`, and `NamespaceHealth` has `openings`.** Only code that builds one of
  them itself has to change, for example a test: take the value from the store instead
  (`TestStore::break_database`).
- **Two names are gone** that the store had before there was a choice: `request_recovery` is
  `Store::request_check` now, and `cache_kib` is `StoreConfig::read_cache_kib` and
  `Registration::write_cache_kib`.

What compiles and is different:

- **`Broken::offers` can be false for more than a restore.** `DeleteAndStartEmpty` is offered
  with `Copies::AskEachTime` only. Show the buttons that `choices()` returns and no others.
- **A kept `Ready` ends with its opening.** Once the database was gone and is back, everything
  that is done with the old handle is refused with `Why::Waiting(Waiting::Reopening)`, also
  after a fence or a restore. Call `ready()` for each piece of work, compare `opening()` with
  the number that was kept with the rows in memory, and read them again if it is another one.
  After a short closing that has nothing to do with this namespace, the handle goes on working,
  but only if the store then opens the same file again.
- **An empty start that fails, and that nobody was asked about, is not in `broken()`.** With
  `Copies::OnlyDamaged` and `Copies::Never` the store starts empty by itself. If it cannot, for
  example on a full disk, `ready()` fails with `Waiting(Unavailable)` and the reason, and
  `broken()` stays `None`, because there is nothing to choose. It goes on by itself. So a panel
  that says why nothing is stored needs the error of `ready()`, and not only `broken()`.
  `ready()` is also the only place that says it when a question cannot be asked yet.
- **`last_recovery.deleted` is true only if the old database was deleted.** A panel may say so
  to the person. If something was still there when he chose to keep it after all,
  `moved_aside` lists that.

## Two layouts

```no_run
# use store::{Files, StoreConfig};
let mut config = StoreConfig::new("/home/me/.local/state/she3list");
config.files = Files::Shared; // the default is Files::PerNamespace
```

The owner chose a file for each namespace on 31 December 2026. The shared file stays here
and stays tested, so that a later Turso can be judged by it. All processes must have the
same setting.

| | `Files::PerNamespace` | `Files::Shared` |
|---|---|---|
| Files | `she3list.<namespace>.db` | `she3list.db` |
| Reads another service's namespace | no: ask that service | yes |
| One damaged file concerns | one service | everybody |
| A service that hangs holds up | nobody | everybody's writes and recovery |
| Relies on | Turso's normal mode and one lock | Turso's experimental mode for several processes, and many rules of ours |
| Snapshots | each namespace by itself, or none | all namespaces at one moment |
| `copies` and `contents` | yes | refused: `Disabled(RegistrationInvalid)` |
| Handles and memory, 3 namespaces in one process | 15, 36 MiB | 9, 19 MiB |

What each protects against and costs, what the tests found and how to move from one to the
other are in [DECISIONS.md](DECISIONS.md#two-layouts).

## What the store does by itself

It takes a verified snapshot every six hours and keeps five, for every namespace that has
not asked for none. Before a new Turso version first opens a file, it is copied and the
copy is verified. In the shared file all of this is about the one file, and the names below
begin with `she3list` instead of `she3list.<namespace>`.

It finds out whether the database can be used: the first process to open a file runs the
complete check, and whoever meets damage later has it checked again. If it is damaged or
gone, the store closes it and waits for [the person's choice](#what-a-daemon-does-to-use-the-store).
Only with `Copies::OnlyDamaged` and `Copies::Never` it starts empty at once.

It never repairs a database, and never replaces one unasked, except as just said. Rejected
files stay beside the new one until somebody removes them:
`she3list.<namespace>.db.unreadable-<time>`, and with the same beginning its log,
`...-wal`. To look at one, copy both and open the copy; the last transactions may be in the
log only. It deletes two things on its own. One is what a namespace may not keep, which is
snapshots for all but the default setting, and with `Copies::Never` the rejected files too. The
other is a log that lay beside a database and was not its own, seven days after it was set aside as
`she3list.<namespace>.db.foreign-<time>-wal`. `FileHealth::foreign_logs` has the names, and until
when each is there. They go at once when somebody chooses to delete the database, and with
`Copies::Never` whenever the database that they lay beside does.

If the engine crashes on the file every time, nobody can tell whether the file is damaged.
The health calls that `Unclear`. It is never given up without a person, whatever `copies`
says.

In the shared file, a service that starts just after another one was killed while writing
may wait some seconds, until one of the running services has cleaned up.

**It never opens, reads, moves or deletes the files of the earlier daemons.** It
touches only the directory it is given. Do not give it a directory that holds
one of their databases.

Do not open the live file with `sqlite3` or `tursodb`: they do not know this
crate's locks. Look at a snapshot instead.

## Building and testing

There is no `cargo` on the path; the development shell of the repository has it:

```text
nix develop -c cargo test --profile store -p store -p store-logic -p store-stress
```

A stress run with real processes, killed at random, judged afterwards:

```text
cargo run --profile store -p store-stress -- run --seconds 60 --workers 6 --kill-every-ms 200 --restarts mixed
```

With `--aim log` every second kill comes while a worker empties its log, or stores the first
change after that, and the run says what each has left. A lost transaction is looked for only among
the last 2,000 of a worker; with `--keep 100000` the run looks at every one. With `--damage-at 15` the first worker's
file is overwritten after 15 seconds; the workers answer the question as a person would. The same with large transactions, killed at the
worst moment; the cases are `cold`, `overlap`, `twins`, `snapshot`, `restore` and
`survivor`:

```text
cargo run --profile store -p store-stress -- alone --case restore --large-mib 8 --cache-mib 64 --rounds 25
```

For the shared file, add `--files shared` to `run`, and use `large` instead of `alone`,
with the cases `survivor`, `joiner`, `cold` and `cleanup`.
`store-stress measure --case writes|starts|idle` compares the costs.

`--layer engine` does the same without this crate, and shows why it has locks of
its own.

The root manifest turns overflow checks on for `store-logic`, because Cargo reads
profiles from there only. Without them it does not compile, and the error names the
setting.

## Checking the proofs

The pure core in `logic/` states what it promises in `#[contract]` attributes. They are
proved in Lean, in `proofs/StoreLogic` at the root of the repository. With `tv` from `lenses/tv`:

```text
tv prove            check the proofs again and record the results
tv status           what is proved, stale, or waiting for approval
verification/cards.sh    write the review cards of the proofs and tests into the ledger
```

See [DECISIONS.md](DECISIONS.md) for why it is built this way and how far several
processes on one file can be trusted, and [SPECS.md](SPECS.md) for an index of the
contracts.
