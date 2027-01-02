# What the daemons tell, and when

## How a state reaches its callers

`StateStore` in `bar-daemon-core` has the state of every stream, and no ring that they share. A watch
is registered under the lock that every change needs, together with the reading of the state it
begins with, so nothing falls between the two. A watch of the work areas or of the lights of the
keyboard holds the token of their demand, and lets go of it when it ends.

* Of the battery, of sleep and of the lights of the keyboard the last 128 states are kept for a slow
  caller, because the steps themselves matter: the phases of an operation, a key that was pressed.
  One that is slower than that hears how many it has missed, and then goes on.
* The other streams are complete states where only the newest counts. A slow caller gets that one,
  and a state between is no loss. Nobody tells of it, so the numbers have a gap.
* A connection keeps 16 events of a watch, and 4 MiB of them, for a caller that does not read. Beyond
  that the caller hears how many it has missed, of whatever stream, and then the whole state.
* A state is written once for all who watch it, and not at all while nobody does.
* There is no order between streams. Within one, the first state comes before its changes.

Every state has a number, see [the sockets](../README.md#the-sockets). The answer of a method has
none. Who reads the snapshot and watches too can compare the two; who only watches needs no snapshot.

## Health and failure policy

The top-level monitor futures are supervised for panic and early return.
Failure logs the monitor name and marks its owned domains unavailable, preserving
last observations and adding an error. This overlays events, initial state and
snapshots and answers, including late action completions; a dead monitor
cannot silently become healthy again. Other domains remain alive.

Failure is **sticky until daemon restart**, and no monitor is started again alone: what it
shared with the others may be half done. What its daemon does then is below.
Normal shutdown cancels and joins tasks without falsely
reporting failure. Monitor-running telemetry is not proof of fresh hardware data,
and this is not a heartbeat detector for hung futures or nested/native workers.
Their existing source-specific availability/reconnect logic remains authoritative.
The end of the process is something else: its callers are told `Closing` or lose the connection,
and a new one begins with the whole state. Nothing is done again by itself.

When a monitor has failed and its states say so, every daemon but `power-daemon` ends with an error,
so that the user manager starts it again, after waits that grow.

* `compositor-daemon` loses nothing by that. A layout that nobody has confirmed, and every workspace
  that was made or closed, is written down before it is done, and the next daemon goes on from
  there. Without the restart the strip of workspaces or the displays would stand still until the
  next login. When the session of the compositor is over it ends with that as its reason. A daemon
  that does not manage the displays has no failure: its monitor for them waits and does nothing.
* `power-daemon` goes on with the other monitors. With it would end the inhibitor of *Keep awake*,
  and a computer that was told to stay awake would sleep. A write to the battery may also have an
  end that nobody knows, and a person should look at that first.

A daemon that goes away first ends what it has begun. So it also waits for what becomes of a
workspace that is being closed.

## Checks

`state/publication_tests.rs` has what callers are told: one number for a state wherever it is told,
another epoch for another start, what a slow caller misses, and a monitor that has stopped.
`daemon/tasks.rs` has the supervision of the monitors. The tests in `daemons/bar/tests/session` ask
the real programs.

## Process ownership

Notifications, power, compositor integration and activity run in separate session
processes. Media/audio/brightness, hardware OSD, theme and search remain
in bar-daemon. Each process has a distinct socket, service lifetime,
monitor set and publication clocks. See the table in README.md. Owner assembly
crates select their providers. Policy remains in the native-free
`bar-daemon-core`; health/publication and transport capacity are local to each
process. Provider crates implement `bar-native-api`: audio and notification
sharing use PipeWire, and power events use udev. Compositor and activity link
neither library. Tests inspect the resulting executables' ELF dependencies.

Power keeps battery and sleep policy together. Display and activity use read-only
logind observers with clock-based resume fallback. Notifications keep their own
read-only compositor routing feed; session loss does not stop the notification
server. Update delivery calls `notifications.notifyUpdate` on its socket, which
keeps the name of each one on the disk; external servers keep summary-only
semantics. Battery alerts
use the standard notification interface.

The privileged battery helper and location authority are independent Cargo
packages. Only generic authorization checks belong to daemon-framework; hardware
writes, action IDs and runtime sleep leases remain in this repository.
