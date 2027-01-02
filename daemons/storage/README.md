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
each time, from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)). A switch
of the system leaves it alone, so a new version begins with the next session.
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
| `clean.rs`, `clean/remove.rs` | looking again, and what goes in which order, for who holds the state |
| `clean/vault.rs` | the folder of our own where everything that goes is moved first, compared and deleted |
| `tend.rs` | the cleanup under pressure and as housekeeping |
| `course.rs` | how work is ended: by a person, by the end, or because its time is over |
| `ending.rs` | whether the session ends, or only the daemon is stopped |
| `state.rs` | the files, and what is off when one of them is in doubt |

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
| Cleaning at the end | when the session ends: the person logs out or turns the machine off | `shutdown_enabled` |

Every switch is off until somebody saves a policy with `storage.setPolicy`. The configuration of
the host gives limits and cannot switch anything on. Nothing happens in the first 5 minutes of
a session. A person who cancels what the daemon began has an hour without it, also after a
restart.

Anything uncertain counts as a no. When a change of the policy was not confirmed by the disk, or
a file of the state does not say clearly what it is, the daemon switches off everything that it
does by itself, and `switched_off` of the state says why, until a person saves a policy again.
Before it begins anything by itself it writes down that it does. A daemon that finds that at its
start does not know how it ended, and waits an hour.

Whoever stops or restarts only the unit does not end the session, and nothing is cleaned then.
The daemon asks the user's systemd: `graphical-session.target` has a job `stop` when the session
ends. No answer is a no too. A stop in the middle of a cleanup ends that one and begins no other.

Nothing takes longer than 40 minutes (the thorough inventory) or 25 (anything else). What does
not end even then, because the disk does not answer, ends the daemon with an error, and the
unit starts it again.

## How something is removed

Between looking at a file and deleting it by its path somebody else can put another one there, and
no look is late enough. So nothing is deleted in its place. It is moved in one step into
`removals` in the state folder, which nobody else uses, compared there with what was measured, and
then deleted. What is not the same goes back. A name there says how far it has come:

| Name | What it is | After a crash |
|---|---|---|
| `<run>-<n>.held` | moved, not compared yet | goes back to its place at the next start |
| `<run>-<n>.gone` | compared, and in no cache any more | deleted by the next cleanup that could have taken it itself |
| `<run>-<n>.of`, `.in`, `.from` | links that say what it is and whose, in which cache it was, and where | go with the other |
| `<run>-<n>.upto` | a link to the folder in it where its deletion was stopped, or to nothing in it for a single file | goes with the other |
| `at-…` | a link to a folder like this one on another mount, beside the cache | goes when that is empty |

It is in the state folder and not in the cache: no tool meets half a cache or a folder that it does
not know, one place has all that is left after a crash, and a rename needs no room. Only a cache
on another mount, where no rename leads to, gets a folder beside it, and that goes with the run.

What a stopped removal has left in its place is an ordinary folder. Nothing remembers it, and the
next inventory measures it like any other.

What it had taken out is still of its owner, and `leftovers` of the state says what it waits for:

| It waits for | How a person gets rid of it |
|---|---|
| `Cleanup` | any cleanup that reaches its owner; nothing else has to be done |
| `Request` | a cleanup that names its `owner`, the agent session; no other one touches it |
| `Unpinning` | take the pin away, then as above |
| `Place` | look at it where it is (`at`), and move it back or delete it there; the daemon never does |
| `Disk` | mount the disk where it was; if that never comes back, delete its `at-…` link in `removals` |

A later cleanup has no measurements of it, only the time when it was taken out. What has a ctime
before that is what was compared. Anything else goes back, because every write, new name or move
changes the ctime and nobody can set it. Our own deletions change it too: of the folders that
they are in, which is what `.upto` is for, and of the other names of a file. Those are not written
down, so when a removal stops between two names of one file, the other one goes back. A single file
that was moved by itself has its ctime from the move, and there it is the time of `.upto` that
counts: without that, as after a crash, it goes back.

Nothing is removed without `openat2`, `renameat2` and the mount id of `statx`. A unit that filters
system calls can take them away (`RestrictSUIDSGID` does). The daemon looks at its start, and
`cannot_clean` of the state says so.

### What is not promised

- A single file that is moved by itself, and that somebody writes at the same size and gives its
  old time between the last look at it and the move, goes as if nothing had happened.
- What a program writes through a shared mapping into a file that is already taken out can go with
  it. Only for an agent session is the memory of the processes looked at, as their open files are.
- A process that hangs in the kernel because a disk does not answer ends when the kernel lets go of
  it, whatever the time limit of the daemon is.
- On a disk that is full at the very first start the daemon does not start: it cannot write down
  whose folder the state is.
- On a disk without room for three links nothing is removed, because nobody could say afterwards
  what it was.
- What somebody puts into something that waits here, while the clock is set back to before it was
  taken out, looks as old as the rest and goes with it.
- When even the mark that a policy is in doubt cannot be written (the disk can only be read, or has
  no inode left), while a policy that switches something on is being switched off, only this session
  is switched off. `policy.json` still says what it said, and the next daemon follows it. The person
  is told that the policy was not saved.

## The state

It is in `~/.local/state/she3list-storage`, in files that only this daemon opens. It holds a
lock on that folder for its whole life, so there is no second way in, and no file that is
replaced can take the lock with it. What the older daemon left in
`~/.local/state/storage-daemon` stays as it is, and nothing reads it: no removal rests on a
switch that was turned on for another daemon. The folder of this one has the file
`she3list-storage-format` with the number of its format, and so has every file there. Another
`state_directory` that has files and not that one, or another number, is refused.

What is still JSON is not said between the daemon and its callers, and `clippy.toml` closes the
crate to more of it. The first is dictated by Nix. The other is a leftover of our own:

| What | Where | Goes with |
|---|---|---|
| The configuration, `/etc/storage-daemon.json` | `state.rs` | stays: Nix writes it so |
| Policy, inventory, history, times and the quiet hour, in files | `state.rs` | job 12, state into the store |

Two more things wait for a job of their own. `error`, `details` and the notes of an inventory
are sentences in English, where the shell should write the words. And a path that is not UTF-8
is measured but cannot be saved, so an inventory with one in it fails with an error.

## Validation

The tests work with made-up files in temporary folders, and with a clock a month ahead where
something has to be old. `src/clean/tests/guards.rs` changes the disk at every step of a cleanup
that is going on; what it mounts is in a mount namespace of its own, and where that is not
allowed, as in the sandbox of Nix, it says so and leaves that part out. `tests/session.rs` runs
the real daemon over its socket, with a made-up systemd on a bus of its own (`dbus-daemon`).
`nix/module-check.nix` holds the units to what is said here. `nix/session-end-check.nix` boots a
virtual machine with the real unit: a person's cleanup of a cold cache goes through whole and
without an error, and the real systemd says what is the end of a session and what is not. The
client in it is `examples/clean.rs`: `nix build .#checks.x86_64-linux.storage-sessionEnd`.
