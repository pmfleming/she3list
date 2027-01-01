# storage-daemon

Measures what development leaves on the disk, and removes what the owner lets it remove: Cargo
profiles and units inside them, `node_modules`, shared caches, completed logs, and the
temporary files of agent sessions when a person names them.

```sh
nix develop
cargo test --locked -p storage-daemon
cargo test --locked -p storage-api       # the messages of its socket, in a call of their own
nix build .#storage-daemon .#checks.x86_64-linux.storage-module
```

Run these from the repository root; see [Building and testing the daemons](../README.md).

[contracts/storage.md](contracts/storage.md) says what is measured, when something is eligible
and what is looked at again before it goes. [Development storage](../BUILD-CACHE.md) is the
short version for whoever uses it.

`storage-daemon daemon` runs for the whole session: `graphical-session.target` starts
`storage-daemon.service`, and nothing else does. After an error it comes back, and waits longer
each time, from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).
`storage-daemon scan` asks that daemon to measure and prints what it found. It measures nothing
by itself.

The daemon is a library, `storage_daemon::run(config, runtime_dir, stop)`; `src/main.rs` adds
the command line, logging and signals.

| Where | What |
|---|---|
| `api.rs` | from the message to the storage and back |
| `service.rs` | what is known, the one thing at a time that is done, and what the daemon begins by itself |
| `scan.rs`, `tree.rs`, `caches.rs`, `units.rs`, `advise.rs` | measuring |
| `model.rs` | what is eligible, and why |
| `clean.rs`, `clean/remove.rs` | looking again, and removing, for who holds the state |
| `tend.rs` | the cleanup under pressure and as housekeeping |
| `state.rs` | the files |

## The socket

The daemon listens on `$XDG_RUNTIME_DIR/storage-daemon.sock` and speaks the frames of the
framework, see [how both sides behave](../../framework/contracts/socket-connection.md). The
messages are the crate [`storage-api`](../../api/README.md) in `api/storage`; its one table,
`storage_api::storage`, names every method. There is no stream. Who shows the storage asks
`storage.state`, which is small, and asks for the inventory and the history when their
`revision` and `id` are other ones.

There is no D-Bus interface, no lines of JSON, and no unit of the system that measures or
cleans. Both ends are the same build, and another one is turned away at the opening.

## What it does by itself

| What | When | Switched on by |
|---|---|---|
| A thorough inventory | 12 hours after the last one, also one of an earlier session | always on; it removes nothing |
| Cleaning under pressure | less available than `min_free_gib`; looked at every 5 minutes | `auto_enabled` |
| Housekeeping | every 12 hours | `auto_enabled` |
| Cleaning at the end | when the daemon is stopped, which is when the session ends | `shutdown_enabled` |

Every switch is off until somebody saves a policy with `storage.setPolicy`. The configuration of
the host gives limits and cannot switch anything on. Nothing happens in the first 5 minutes of
a session. A person who cancels what the daemon began has an hour without it, also after a
restart.

Whatever stops the daemon without an error is the end of the session for it: also a person who
stops or restarts the unit. A switch of the system does not touch the unit, so a new version
begins with the next session. A stop in the middle of a cleanup ends that one and begins no
other.

Nothing takes longer than 40 minutes (the thorough inventory) or 25 (anything else). What does
not end even then, because the disk does not answer, ends the daemon with an error, and the
unit starts it again.

## The state

It is in `~/.local/state/she3list-storage`, in files that only this daemon opens. It holds a
lock there for its whole life, so there is no second way in. What the older daemon left in
`~/.local/state/storage-daemon` stays as it is, and nothing reads it: no removal rests on a
switch that was turned on for another daemon. The folder of this one has the file
`generation-2`. Another `state_directory` that has files and not that one is refused.

What is still JSON is not said between the daemon and its callers, and `clippy.toml` closes the
crate to more of it. The first is dictated by Nix. The other is a leftover of our own:

| What | Where | Goes with |
|---|---|---|
| The configuration, `/etc/storage-daemon.json` | `state.rs` | stays: Nix writes it so |
| Policy, inventory, history, times, the quiet hour and interrupted removals, in files | `state.rs` | job 12, state into the store |

Two more things wait for a job of their own. `error`, `details` and the notes of an inventory
are sentences in English, where the shell should write the words. And a path that is not UTF-8
is measured but cannot be saved, so an inventory with one in it fails with an error.

## Validation

The tests work with made-up files in temporary folders, and with a clock a month ahead where
something has to be old. `src/clean/tests/guards.rs` changes the disk under a cleanup that is
going on. `tests/session.rs` runs the real daemon over its socket.
`nix/module-check.nix` holds the units to what is said here.
