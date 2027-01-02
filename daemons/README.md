# Building and testing the daemons

`framework/` and every directory here belong to one Cargo workspace, together with
the store, the user interface and the lens (see the [root README](../README.md)). The
manifest, lockfile, Rust version and Nix flake are at the repository root. Nix takes
the compiler named in `rust-toolchain.toml` from rust-overlay, not from nixpkgs.

| Directory | Imported from | Production binaries |
|---|---|---|
| `../api` | new | none: the messages of the sockets, see [its README](../api/README.md) |
| `../framework` | `daemon-framework` | `shelllist-protocol-js`, `local-build` (tools) |
| `app` | `app-daemon` | `app-daemon` |
| `bar` | `bar-daemon` | five session daemons, `bar-battery-helper`, `bar-location-daemon` |
| `bt` | `bt-daemon` | `bt-daemon`; `bt-rssi-helper`, a process of its own with `CAP_NET_ADMIN` |
| `clip` | `clip-daemon` | `clip-daemon` |
| `nm` | `nm-daemon` | `nm-daemon`, `nm-cast-policy`, `nm-portal-launch`, `nm-credential-migrate` |
| `storage` | `storage-daemon` | `storage-daemon` |
| `update` | `update-daemon` | `update-daemon`, `update-worker`, `ai-tools`, `update-observation-reader`, `update-ledger` |

Review notes and older documents inside these directories describe the separate
repositories. Where they mention `../daemon-framework`, sibling checkouts or
`local-build develop .`, use the commands below instead. Commit identifiers in
them refer to the original repositories.

## Build one package at a time

```sh
nix develop
cargo build --release --locked -p bt-daemon
```

Always name the package. Cargo merges the features requested by every package in
one invocation, so `cargo build --workspace` can compile a daemon with features
that only another daemon asked for. The flake follows the same rule: each package
passes its own `-p` list through `framework/nix/build-rust-package.nix`.

`daemons/bar` is one package with several binaries. They were always compiled
together, and still are.

## Test

```sh
cargo test --locked -p clip-daemon
cargo test --profile store --locked -p app-daemon
(cd daemons/nm && cargo test --locked)
```

A daemon that keeps its data in the store is tested with `--profile store`, which is `dev`
with optimised dependencies. Unoptimised, the engine needs longer for a write than the
store allows it.

Run nm's tests from `daemons/nm`, or pass `-- --test-threads=1`. They must run
serially, and Cargo reads the setting in `daemons/nm/.cargo/config.toml` only
when it starts in that directory.

For bar, write `-p 'bar-[!a]*' -p 'bar-a[!p]*'`. The shorter `bar-*` also takes `bar-api`,
whose tests change the order of the keys in every package of the same call, see
[its README](../api/README.md).

Do not run `cargo test --workspace -- --include-ignored`. Some ignored tests use
the real user systemd manager, a compositor or hardware. The Nix builds run each
daemon's safe set, including the ignored tests it allows, in a sandbox:

```sh
nix build .#storage-daemon
nix build .#checks.x86_64-linux.framework
```

`nix flake check` also builds two NetworkManager versions and boots the `nm-*`
virtual machines. Build checks by name for everyday work.

## Nix outputs

Each `daemons/<name>/default.nix` returns packages, modules and checks. The root
flake publishes `default` as `<name>-daemon` and anything else as
`<name>-<output>`: `bt-daemon`, `clip-imageEditor`, `nixosModules.bt-rssi-helper`.
Functions keep their names under the daemon, for example `lib.update.mkPackage`.

`packages.update-daemon` is built with placeholder host settings so it can be
tested. A host compiles its own settings in through `lib.update.mkPackage`.

`nix develop` uses the stable PipeWire that bar is packaged with. `nix develop
.#bt` uses the newer BlueZ and PipeWire set that bt is packaged with, and `nix
develop .#clip` adds the desktop programs for clip's live acceptance runs.

## Moving a daemon to the binary socket

`app` was moved first, and then `storage`, which had no socket before and is smaller.
`update` shows a daemon that also talks to programs of root.
[The steps and the traps](../framework/docs/move-to-the-socket.md) are
with the framework.

## When a daemon ends with an error

Without something it needs, such as the system bus, a daemon ends with an error and systemd
starts it again. The services of the session never give up, and slow down: systemd waits 2
seconds, then 4, 8 and 15, and from then on 30. Each of them has

```ini
[Unit]
StartLimitIntervalSec=0

[Service]
Restart=on-failure
RestartSec=2
RestartSteps=4
RestartMaxDelaySec=30
```

The last two need systemd 254. A service that is stopped, or that ends without an error, stays
down until it is started, or called over D-Bus if it has a file for that. `app-daemon`,
`nm-daemon`, `storage-daemon` and `update-daemon` have none: only the session starts them. Somebody
who calls or starts a service while it waits does not wait with it: systemd starts it at once.

systemd counts the restarts until the service is stopped, started by hand after a stop, or
`systemctl --user reset-failed` is used. A long healthy run does not set the count back by
itself, so the daemon asks for it: once it has answered on its socket for a minute, it sends
`RESTART_RESET=1` to the notify socket, and the next failure waits 2 seconds again. The
framework does that for every daemon that listens with `FrameListener` or `JsonlListener`,
waits for its end with `Shutdown::wait`, and begins like this:

```rust
fn main() -> Result<()> {
    shelllist_daemon_tokio::take_notify_socket();
    start()
}

#[tokio::main]
async fn start() -> Result<()> {
```

The first line takes the address out of the environment, which is safe only while there is one
thread. So no program that a daemon starts can speak to systemd in its name. It also takes
systemd 258, and a line in `[Service]`, without which systemd gives the daemon no notify socket:

```ini
NotifyAccess=main
```

`update-daemon` has the line but does not send the message yet: it waits for its end in code of
its own. The idle service is hypridle, and sends it from our patch, 60 to 65 seconds after it
was ready. `bar-daemon idle` gives hypridle the address when it goes on as hypridle, and that
takes it out of its environment before it starts anything.

Not like this are the jobs of `update`, which end by themselves. Of the services of the system,
`nm-cast-policy`, `location-timezone` and `location-timezone-agent` have the five settings above.
None of them says that it has run well: the policy waits for no stop signal, `location-timezone`
has an end of its own and no socket of the framework, and the agent is a program of GeoClue.
`bt-rssi-helper` and `bar-battery-helper` keep the limits they had: each is started by its daemon,
when that needs it.

## Moving a daemon onto the store

[`store/`](../store/README.md) keeps the data of a daemon: one database file for each,
one writer, snapshots, and no replacement of a damaged file without a person's choice.
`app` was moved first. [How it was done](app/docs/move-to-the-project-store.md) has the
details; `app/src/persistence.rs`, `app/src/service/persistence.rs` and
`app/tests/session/persistence.rs` are there to be copied from.

### In this order

1. **Measure the daemon as it is**: memory, idle processor time, start, on made-up data.
   Keep the release binary. `app/tests/session/measure.rs` runs any binary in a session of
   its own.
2. **Give every read and write a place without a database.** What the shell shows now has
   to come from memory. What only the database knows is refused with a reason, never
   answered as if it were empty.
3. **Write the first migration**, from empty: `src/persistence/1-first.sql`. The names of
   tables and indexes begin with `<namespace>__`. Every table gets a limit. A released
   migration is never edited; a change is another file.
4. **Put the store behind one type** (`Storage`): start, read, write, reopen, state,
   choose, shut down. The rest of the daemon does not name a type of the crate. One
   directory for all daemons: `$XDG_STATE_HOME/she3list`.
5. **Make writes repeatable**: whole values instead of increases, `ON CONFLICT DO UPDATE`
   instead of `INSERT`. Then a write with an unknown outcome can be sent again. But a value
   made from what was stored belongs to that database: look first whether it is still there.
6. **Split what is large** into transactions of about 2 MiB, and mark the beginning and
   the end if they belong together. `large_writes()` allows 4 s instead of 1 s.
7. **Add the caretaker**: one task that waits on `changes()`, tells the shell and reads
   everything again when the database may be another one.
8. **Add the three messages to `api/<daemon>`** with the types of
   `shelllist_daemon_core::persistence`: `<area>.persistence`, `<area>.persistence.choose`
   and the stream `<area>.persistence.changed`. Only additions: the frozen texts of all
   others stay as they are.
9. **Delete the old store code**, but never the old files.
10. **Measure again**, and write down the largest transaction and how long it took.

### Traps

* **`Ok` of a write is the only yes.** After `WriteError::Uncertain` the namespace is
  fenced until `reopen()`, and everything has to be read again. A caller that stops
  waiting does not hear of it: the write still ends, one way or the other.
* **The database can be another one at any time.** After a recovery it is older or empty.
  Keep a number that goes up and compare it, instead of remembering "loaded". Count every
  change of state with it: the store takes up a file that was put back without being asked.
* **The daemon answers before its database is open.** Whatever only the database can do
  waits a few seconds while it is being opened, and is refused only then. Otherwise a
  change in the first second after the login fails on a busy disk.
* **`without` is also the state of the first moments.** A test that waits for it waits for
  nothing; look at `detail`. A person is not told of a database that is only being opened.
* **The start checks the whole file**, and that takes longer the larger it is: the start of
  `app` takes 0.07 s longer than before with 30 MB. Do not wait for it without a limit.
* **`recover()` can take as long as copying the file.** Await it in the task of the
  request, never where the socket is read, and stop waiting when the daemon ends.
  `Err(Unavailable)` does not mean that nothing was replaced: look at `last_recovery`.
* **The question changes** when the damaged file does. Send the new one with the event; an
  old answer gets `NotChosen::Outdated`.
* **The first snapshot** is taken soon after the first start, at no certain moment. A test
  takes one or deletes them, and does not guess.
* **`RefuseBeyond` counts the table before every commit.** Use it for small tables.
* **The last writes are in the file `-wal`.** A copy of the `.db` alone is not a backup.
* **A missing `-wal` is not damage.** The store asks with a problem of its own, `MissingLog`, and
  the database is sound. Where the daemon answers for the person, the answer to this one is
  `TryAgain`, and never an empty start. Whether the changes are really lost is in
  `FileHealth::without_log`, and not in the answer: the log may be back by then.
* **A log that is not the one of the database** is never read. The store asks (`ForeignLog`, for a
  person `Unclear`). Where the daemon answers for the person, the answer is `go_on_without_log`, and
  that is also good for a missing one. The log is set aside for seven days.
  `FileHealth::foreign_logs` has the names and the times, and `detail` should say them, also when
  the state is `Ready`. A daemon that wipes deletes them: they are in `health().set_aside`.
* **`EXPLAIN` is refused** by the store. A test of query plans opens a copy of the schema
  with `turso` as a development dependency.
* **The unoptimised engine is too slow** for the store's time limits. Run the tests with
  `--profile store`, and say so in `Cargo.toml` for `tv`: `[package.metadata.tv]`,
  `test-profile = "store"`.
* **`default.nix`** needs `store/src`, `store/logic` and the three crates of the lens that
  hold the contracts in `members`, and their files in `files`. `app/default.nix` can be
  copied. A new file has to be in the index of git before Nix sees it.

* **One measurement of memory says little.** The same build differs by 20 MB from start to
  start. Take the median of several starts, with both builds side by side, and compare
  `Anonymous` and not the resident size.

### Tests every daemon needs

Inside the daemon, against `store::testing` and never against a second implementation:

* the first start, which asks nothing;
* the database missing at the start, damaged at the start, damaged while running;
* each of the three answers, an answer that comes too late, and no snapshot to restore;
* a database that comes later, and one that never comes: everything live works, everything
  else says why not;
* a write that fails, one with an unknown outcome in both directions, and a caller that
  goes away in the middle;
* two starts at once: the second is told who has the file;
* the largest write, whole and stopped in the middle: let the fault strike after a certain
  number of writes, and assert that the first ones are there.

With the real process: the question and the answer over the socket while an old caller
goes on, `SIGKILL` during a write with nothing lost that was confirmed, and the
files of the earlier version left alone.
