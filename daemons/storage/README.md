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
| `clean/reserve.rs` | the room that is kept for a cleanup of a full disk |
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
unit starts it again. How long the unit waits before that, and when it begins anew with the
shortest wait, is [the same for every daemon](../README.md#when-a-daemon-ends-with-an-error).

## How something is removed

Between looking at a file and deleting it by its path somebody else can put another one there, and
no look is late enough. So nothing is deleted in its place. It is moved in one step into
`removals` in the state folder, which nobody else uses, compared there with what was measured, and
then deleted. What is not the same goes back. A name there says how far it has come:

| Name | What it is | After a crash |
|---|---|---|
| `<run>-<n>.held` | moved, and not compared yet or not to go after all | goes back to its place at the next start |
| `<run>-<n>.gone` | compared, and in no cache any more | a folder is deleted by the next cleanup that may (below), a single file goes back at the next start |
| `<run>-<n>.in`, `.from` | links to the cache in which it was, and to its place | go with the other |
| `<run>-<n>.of` | a link whose text says what it is, when it was taken out (by the clock, and since which start of the machine), and whose it is | goes with the other |
| `<run>-<n>.upto` | a link whose text says in which folder of it its deletion was stopped, and how that left each folder on the way there | goes with the other |
| `at-…` | a link to a folder like this one on another mount, beside the cache | goes when that is empty |

It is in the state folder and not in the cache: no tool meets half a cache or a folder that it does
not know, one place has all that is left after a crash, and a rename needs no room. Only a cache
on another mount, where no rename leads to, gets a folder beside it, and that goes with the run.

What a stopped removal has left in its place is an ordinary folder. Nothing remembers it, and the
next inventory measures it like any other.

What it had taken out is still of its owner. A cleanup finishes it when it is permitted, is of
that owner, no pin is on it, and the switch for that kind is on. How old it is, how large, and how
much space is free was asked when it was taken out, and is not asked again: nobody can use what is
left of it. `leftovers` of the state says what it waits for:

| It waits for | How a person gets rid of it |
|---|---|
| `Cleanup` | any cleanup that reaches its owner; nothing else has to be done |
| `UnitsEnabled` | switch `units_enabled` on, then as above: while it is off, nobody takes a unit out of a profile, also not by hand |
| `Request` | a cleanup that names its `owner`, the agent session; no other one touches it |
| `Unpinning` | take the pin away, then as above |
| `Place` | look at it where it is (`at`), and move it back or delete it there; the daemon never does |
| `Disk` | mount the disk where it was; if that never comes back, delete its `at-…` link in `removals` |

So a person who cleans by hand gets rid of everything of theirs that waits for a cleanup, whether
the daemon may clean by itself or not: what is pinned after the pin is gone, an agent session when
they name it and nothing uses it, and a unit of a profile while units are switched on. They do not
get rid of what waits for its `Place` or its `Disk` that way.

A later cleanup has no measurements of it, only the time when it was taken out. What has a ctime
before that is what was compared. Anything else goes back, because every write, new name or move
changes the ctime and nobody can set it. Our own deletions change it too: of the folders that
they are in, which is what `.upto` is for, and of the other names of a file. Those are not written
down, so when a removal stops between two names of one file, the other one goes back. A single file
that was moved by itself has its ctime from the move, which says nothing. It is never left: it goes
back at once when the removal stops, and at the next start after a crash.

That time has to be worth something. It is in the text of a link, which nobody can change, and it
is the ctime of another one, so a `chown -R` of the whole folder or a copy of it shows. The clock
of the machine is compared with the time since its start, which nobody sets. When they are not at
one, everything goes back.

What a stop leaves goes back more often than it has to on a file system that keeps whole seconds
(ext4 with inodes of 128 bytes, ext3, some of NFS and sshfs): there, what was changed in the second
in which it was taken out counts as changed later. Where a server gives the times (NFS, sshfs) and
its clock differs from that of this machine by more than 2 seconds, all of it goes back. That is
safe, and the next cleanup does the work again.

What goes back finds its place taken when a tool has built the same thing anew in the meantime.
Cargo does that with a build script, which has two names (`build-script-build` and
`build_script_build-<hash>`). Then both stay, and the old one waits for its `Place`. That is a state
and not an error: the journal says it once.

Nothing is removed without `openat2`, the mount id of `statx`, symlinks, and a `renameat2` that
replaces nothing. A unit that filters system calls can take them away (`RestrictSUIDSGID` does), and
so can a file system. The daemon tries them at its start with files of its own, and `cannot_clean`
of the state says which one is missing. What is left from before shows all the same.

### On a full disk

A removal writes down what it takes before it takes it, and that needs room on the disk of the
state. The daemon keeps some there: `reserve`, 8 files of 8 KiB, made at its start and after every
cache that went. When there is none left, it gives them up and tries once more. They are filled with
bytes that do not compress, so they keep as much on a file system that compresses.

It deletes nothing there that it has not made. `reserve` has to be a folder of this user, 0700 and no
symlink, and everything in it a plain file with the name, the size and the content that the daemon
gives one. If anything is otherwise, all of it stays as it is, no room is kept, and `no_reserve` of
the state names what is in the way. Move that elsewhere, and the next piece of work makes the
reserve. Until then, and when there was no room for it, `no_reserve` says that it is not whole. It
is looked at for every answer, unless work goes on: that costs 0.2 ms. Where `/proc/self/fd` does not
show what the daemon has opened, it could not tell its own files there from others: nothing is made
or given up then, and `no_reserve` says that.

| What is full | What happens |
|---|---|
| The disk of the state, of bytes | it is cleaned as ever |
| The disk of the state, of files (inodes) | the same: what is given up are 8 files |
| Only the disk of a cache that is on another one | nothing goes from that cache: the folder beside it and the links in that need room there, and what is kept is on the disk of the state |
| The disk of the state, and the cache is on another one with room | it is cleaned: the folder is there, and the link to it takes what is kept |
| The disk of the state, from before the daemon started | nothing could be kept, and nothing goes until there is room for three links |

A person's cleanup and the one at the end of the session go by the last inventory, because a new one
could not be saved. What the daemon begins by itself goes by one that it does not save. It writes
down before that it begins, with an empty file: that works on a disk without a free block, and not
on one without a free inode. There it begins nothing by itself.

The history and the new inventory may find no room after such a cleanup. `error` of the state then
begins with "The cleanup went through, but", or with "The cleanup has ended, but" when somebody or its
time had ended it, and the history shows the cleanup until the next piece of work, or until the
daemon ends.

Where nothing goes, the run says for each cache that there was no space, also when the reason is
that something else is in the place of the reserve: only `no_reserve` names that. Deleting any file
there is enough, and the next cleanup works.

### What is not promised

- A single file that is moved by itself, and that somebody writes at the same size and gives its
  old time between the last look at it and the move, goes as if nothing had happened. So do the
  other names of a file when somebody does that in the moment after one of them was deleted.
- What a program writes through a shared mapping into a file that is already taken out can go with
  it. Only for an agent session is the memory of the processes looked at, as their open files are.
- A process that hangs in the kernel because a disk does not answer ends when the kernel lets go of
  it, whatever the time limit of the daemon is.
- On a disk that is full at the very first start the daemon does not start: it cannot write down
  whose folder the state is.
- A disk that was full before the daemon started, or another disk with a cache that is itself full
  to the last block or file, is not cleaned until somebody frees a little there.
- A cleanup of a full disk can be missing from the saved history. The state says so until the next
  piece of work.
- A session that somebody begins to use during a request, after the daemon has last looked, is away
  from its place for a moment. That look is at most a second old, and the time that it took. When
  its program makes the folder anew in that moment, the old one waits for its `Place`. A later
  request that names the session then deletes the new folder, once nothing uses it; the old one
  comes back into its place, and only another request deletes that one too.
- What somebody puts into something that waits here through a folder that they had open, while the
  clock is set back to before it was taken out, goes with the rest if the clock is right again, to 2
  seconds, or the machine was started anew, before a cleanup looks at it. So does what they put
  there within 2 seconds of its being taken out while the clock is set back by less than that.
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
`tests/healthy_minute.rs` is what the daemon says to systemd, and that Git does not get the address.
`nix/module-check.nix` holds the units to what is said here. `nix/session-end-check.nix` boots a
virtual machine with the real unit: a person's cleanup of a cold cache goes through whole and
without an error, also on a full disk, and the real systemd says what is the end of a session and
what is not. The client in it is `examples/clean.rs`: `nix build .#checks.x86_64-linux.storage-sessionEnd`.
