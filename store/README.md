# store

The project database, on Turso 0.8.4. Each service writes its own namespace and keeps
working when the database does not. There are two layouts: one file that several
processes open through this crate, which is the default, or a file for each namespace,
which only its owner opens.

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
  open **nobody else can write, in any process** (with a file for each namespace:
  nobody in the same namespace), so do not wait for anything else inside it; after
  `transaction_limit` it is rolled back.
- **Reading another service's data.** `store.reader(ReadOnly { .. })` checks the
  other namespace's identity and schema version at every read. With a file for each
  namespace it answers `ReadError::OwnedElsewhere`: ask that service over its socket.
- **States.** `Waiting` comes back by itself. `Disabled` (a failed or unknown
  newer migration, a foreign namespace) and `Fenced` (an uncertain write) wait for
  `reopen()`. One namespace's state never affects another's.
- **Same settings, same version.** All processes use the same directory, the same
  layout and, on one file, the same Turso version. A process with another one is kept
  out with a message. `busy_wait` must be longer than every `transaction_limit`.
- **Health.** `store.health()` has each namespace's state and reason, queue depth
  and counts, the last snapshot, the last recovery and what it lost.
- **Tests.** The `testing` feature has `TestStore::unavailable` and faults to
  switch on. Test that the service starts and works without its store.

## Two layouts

```no_run
# use store::{Files, StoreConfig};
let mut config = StoreConfig::new("/home/me/.local/state/she3list");
config.files = Files::PerNamespace; // the default is Files::Shared
```

This one setting is the only difference in a service, except where it reads another
service's namespace. All processes must have the same.

| | `Files::Shared` | `Files::PerNamespace` |
|---|---|---|
| Files | `she3list.db` | `she3list.<namespace>.db` |
| Reads another service's namespace | yes | no: ask that service |
| One damaged file concerns | everybody | one service |
| A service that hangs holds up | everybody's writes and recovery | nobody |
| Relies on | Turso's experimental mode for several processes, and many rules of ours | Turso's normal mode and one lock |
| Snapshots | all namespaces at one moment | each namespace by itself |
| Handles and memory, 3 namespaces in one process | 9, 19 MiB | 15, 36 MiB |

What each protects against and costs, what the tests found, how to move from one to the
other and a recommendation are in [DECISIONS.md](DECISIONS.md#two-layouts).

## What the store does by itself

It takes a verified snapshot every six hours and keeps five. If the database
cannot be read, all processes that have it open close it, one moves it aside, puts back
the newest snapshot that passes its check, and records what was lost. With a file for
each namespace this happens to each file by itself, and the names below begin with
`she3list.<namespace>` instead of `she3list`. Before a new Turso
version first opens the file, it is copied and the copy is verified.

It never repairs, resets or deletes a database. Rejected files stay beside the
new one until somebody removes them: `she3list.db.unreadable-<time>`, and with the
same beginning its log, `...-wal`. To look at one, copy both and open the copy; the
last transactions may be in the log only.

If the engine crashes on the file every time, nobody can tell whether the file is
damaged. Then the store stays unavailable, says so in its health, and leaves the file
alone. To give up that file, stop the services and move `she3list.db` and everything
that begins with `she3list.db-` elsewhere: the next start restores the snapshot.

A service that starts just after another one was killed while writing may wait some
seconds, until one of the running services has cleaned up.

**It never opens, reads, moves or deletes the files of the earlier daemons.** It
touches only the directory it is given. Do not give it a directory that holds
one of their databases.

Do not open the live file with `sqlite3` or `tursodb`: they do not know this
crate's locks. Look at a snapshot instead.

## Building and testing

There is no `cargo` on the path; any shell with Rust 1.95 and a C compiler will do:

```text
nix develop <daemon-framework> -c cargo test --release -j 4 --workspace
```

A stress run with real processes, killed at random, judged afterwards:

```text
cargo run --release -p store-stress -- run --layer store --seconds 60 --workers 9 --kill-every-ms 200
```

The same with large transactions, killed at the worst moment; the cases are
`survivor`, `joiner`, `cold` and `cleanup`:

```text
cargo run --release -p store-stress -- large --case joiner --large-mib 16 --rounds 25
```

For a file per namespace, add `--files per-namespace --restarts mixed` to `run`, and use
`alone` instead of `large`, with the cases `cold`, `overlap`, `twins`, `snapshot`, `restore`
and `survivor`. `store-stress measure --case writes|starts|idle` compares the costs.

`--layer engine` does the same without this crate, and shows why it has locks of
its own.

A workspace that includes this crate must repeat the
`profile.release.package.store-logic` setting from `Cargo.toml`, because Cargo reads
profiles from the root only. Without overflow checks `store-logic` does not compile,
and the error names the setting.

## Checking the proofs

The pure core in `logic/` states what it promises in `#[contract]` attributes, proved
in Lean. With `tv` from `lenses/tv` and the proof repository:

```text
tv prove            check the proofs again and record the results
tv status           what is proved, stale, or waiting for approval
verification/cards.sh    write the review cards of the proofs and tests into the ledger
```

See [DECISIONS.md](DECISIONS.md) for why it is built this way and how far several
processes on one file can be trusted, and [SPECS.md](SPECS.md) for an index of the
contracts.
