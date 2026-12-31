# bar-api

The messages of the five session daemons of `daemons/bar`, as types. They share one
protocol, `bar-api` version 2, one list of methods and one kind of event, and each has a
socket of its own. So this is one crate with a module for each daemon, and what they
share is beside the modules.

The general pattern is in [`../README.md`](../README.md). This file has what is
particular to `bar`: the plan, how far it is, and what does not fit.

## The plan

99 methods and 18 streams. Each row moves as a whole: types, declaration, and the daemon
using both for everything it reads and writes there. "Typed before" says what the daemon
had before the row moved.

| # | Subject | Daemon | Methods | Streams | Typed before | State |
|---|---|---|---|---|---|---|
| 0 | Freeze | all | 99 | 18 | | done |
| 1 | Media | `bar-daemon` | `media.operation` | `media.changed` | parameters, results and state; dispatch by hand | done |
| 1 | Snapshots, subscriptions, the parts of every event | all | `bar.snapshot` | | by hand | done |
| 2 | Locations, weather, time zone | `activity-daemon` | `activity.refresh`, `locations.*` (3), `location.*` (5) | `activity.changed`, `timezone.changed` | state typed except the texts for display; the parameters inside functions; replies with `json!` | done |
| 3 | Calendar range, to-dos | `activity-daemon` | `activity.queryRange`, `todos.*` (3) | (the above) | yes | done |
| 3 | Agenda | `activity-daemon` | `agenda.*` (8) | (the above) | parameters yes; some results with `json!` | done |
| 4 | Audio, brightness, hardware state | `bar-daemon` | `audio.*` (3), `brightness.*` (2) | `audio.changed`, `brightness.changed`, `osd-hardware.changed` | yes; audio already declared with a macro | done |
| 5 | Battery | `power-daemon` | `battery.*` (11) | `battery.changed` | yes, except the texts for display; the operations read by hand | done |
| 6 | Power profile | `power-daemon` | `powerProfile.*` (4) | `power-profile.changed` | yes | done |
| 7 | Sleep | `power-daemon` | `powerSleep.*` (8) | `power-sleep.changed`, `sleep-policy.changed` | yes; the types are next to code that reads files | done |
| 8 | Displays | `compositor-daemon` | `displayPolicy.set`, `displayFocus.*` (2), `displayLayout.*` (3), `displayProfiles.set` | `display-policy.changed` | outer types yes; outputs, layouts and focus values are JSON of the compositor | done |
| 9 | Notifications | `notification-daemon` | `notifications.*` (19) | `notifications.changed`, `notifications.active.changed` | yes; three requests inside functions | done |
| 10 | Workspaces | `compositor-daemon` | `workspace.*` (8) | `workspaces.changed`, `workarea.changed`, `compositor.changed` | yes; requests are in `shelllist-daemon-core` | planned |
| 11 | Theme | `bar-daemon` | `theme.*` (2) | `theme.changed` | yes | done |
| 12 | Search | `bar-daemon` | `search.*` (3) | | requests yes, replies with `json!` | planned |
| 13 | Updates | `bar-daemon` | `updates.refresh`; 8 more that it only passes on | `updates.changed` | state in `shelllist-update-status` | planned |

79 methods and 14 streams are done: all that the panels Media, Time and weather and Displays
read or call, and all that the daemons say about audio, battery, calendar and
notifications. What a panel needs and no daemon says yet is not in this plan; it would be a
new message.

### What is left

A method or stream without a type still works as before; `methods()` and `State::STREAMS`
do not have it, and `LATER_METHODS` and `LATER_STREAMS` in `tests/wire.rs` name what is
left. In this order:

**10. Workspaces**, for the bar itself. The parameters are in `workspace_wire` of
`shelllist-daemon-core`, because `app-daemon` sends them too. Move them here and let
`app-daemon` depend on this crate, or leave them and re-export; look at which is less.
`WorkspaceState.lifecycle` (`workspace::View`) is made by the code that has the lock.

**13. Updates.** `updates.changed` and `updates.refresh` belong to `bar-daemon`. The other
eight methods are passed on, unread, to the update daemon, which has the same protocol
name on a bus of its own. Their types belong into its crate. So this waits for the
decision in `../README.md` about `update`.

**12. Search**, perhaps never. The daemon reads these parameters straight from the text to be
fast while someone types. A user interface in Rust can call `shelllist-search` itself.

## The frozen text

`test_support/wire-v2.txt` has one message on each line: a name, a tab, the exact text.
The daemon wrote it before anything moved. It has every method and stream: the registry
entries, requests, replies, refusals and events. Its first words say what a line is:

| Name | Text |
|---|---|
| `registry method …`, `registry stream …` | an entry of the published contract |
| `request <method> …` | the parameters of a call |
| `reply <method> …`, `refusal <method> …` | the answer |
| `event <stream> …` | an event |
| `record …` | a whole line of the socket, with an answer or event inside |
| `asked <method> …` | what the daemon asks the location service of the system |

The rest of the name says where it came from; `socket.` means that a real daemon in a
temporary directory was asked over a socket.

`daemons/bar/crates/bar-daemon-core/src/daemon/subscriptions/wire_text.rs` makes the text
again from the daemon and compares. The vendor, model and serial number of the battery,
places, identifiers and times are made up.

## Where things are

| Module | Daemon | What |
|---|---|---|
| `status` | `bar-daemon` | `media`, `audio`, `brightness`, `osd_hardware`, `theme` |
| `activity` | `activity-daemon` | `location`, `weather`, `sky`, `calendar`, `agenda` |
| `displays` | `compositor-daemon` | `output`, `layout`, `profiles`, `focus` |
| `notifications` | `notification-daemon` | `active`, `history`, `center`, `settings` |
| `power` | `power-daemon` | `battery`, `operations`, `profile`, `sleep` |
| `snapshot`, `events`, `stream`, `publication`, `replies`, `component` | all | what they share |

A module has one `declare_api!` for what one part of its daemon answers, so `power` has four.
In the daemon, the part implements `Handler`, `api.rs` finds it with `Route` and sends the call
there with `answer!`, and the codes and texts of refusals are in `protocol.rs` and `protocol/`.

To move a slice: the types and the table here; a line in `states!` for each stream; the
codes in `replies.rs`; the module in `modules!`; the methods in `typed!` of
`tests/wire.rs`, and their family out of `LATER_METHODS` there. A test fails for each of
these that is forgotten. In the daemon, the entry in
`protocol.rs` becomes `method_entry("…")`, and a new table gets a line in `Route::find` of `api.rs`.
A test asks each daemon who serves every method of its tables. It also sends those that refuse
wrong parameters before they do anything. The others it does not send, because most of them would
act, such as `powerSleep.suspend`.

## The other small crates of `bar`

| Crate | What for | |
|---|---|---|
| `bar-native-api` | What the parts with PipeWire and udev give to the daemon *in the same process*: traits and tokio channels, no message | stays; `AudioState` in it is from here |
| `bar-location-api` | The rules for a place and the names of time zones, for `activity-daemon` and the location service of the system. Needs the table of all zones | stays; its types moved here |
| `bar-battery-helper-api` | Names and limits of the helper that runs as root, on D-Bus | stays. A program of the system must not get the messages of the session |

## What does not fit the pattern

* **Older than its types.** The entries of the published contract were written by hand and do
  not follow from the types: examples that lack fields, results with a sentence in them.
  So most methods have `registry:` in `declare_api!`. Remove it when the contract may
  change; what the macro makes is better.
* **Names of types are on the wire.** `invalid type: null, expected struct Request` is in
  the answer to wrong parameters. Where three things are called `Request`, each is
  in a small module of its own, and has a good name outside (`pub use … as …`).
* **Refusals differ by family.** `location*` and `agenda.*` have a code of their own for wrong
  parameters, `audio.*` and `battery.operation.*` the bare reason, `displayLayout.*`,
  `displayProfiles.*` and `displayFocus.*` both. See `protocol::refuse`.
* **States beside replies.** When a reply has a field called like a stream, the daemon adds
  `snapshot` with the published state. `replies::read_snapshot` reads it.
* **Methods that start another method.** `battery.operation.start` has the name and parameters
  of another battery method in it. `Operation::result::<C>()` reads what that one answered.
* **The policy of the theme** in the contract has the domain `power-profile`, and the daemon
  does not enforce it. Kept in the entry, not in `method_policy`.
* **`MediaPlayer::owner`** is the bus name of the player, needed inside the daemon and never
  sent (`#[serde(skip)]`). A caller always sees it empty.
* **A state that is not kept as it is sent.** An output of a display has seven fields that only
  a caller needs. So `DisplayPolicyState` has a parameter: the daemon keeps it with
  `output::Observed`, which is also what it reads from Hyprland, and `published` makes the
  `output::Output` from it. A reply with the wrong one does not compile.
* **Parameters from a form.** `displayLayout.preview` takes numbers as text, and what the
  daemon said about the display before. `displays/draft.rs` reads that; what a caller
  writes with `Preview` is plain.
* **Types that are closed.** Places, the agenda, the sleep policy, layouts and profiles of displays, and
  settings of notifications are also parameters or files with `deny_unknown_fields`. They cannot get a
  field without a new version. A theme can only get colours.

## Library and binary

| Program | `run` in a library | Main is thin | Missing |
|---|---|---|---|
| `bar-daemon` | `bar_status::run` | no: also the commands `workspace`, `agenda`, `idle`, `debug`. They call the library, so this is fine | `stop` |
| `notification-`, `power-`, `compositor-`, `activity-daemon` | `bar_<name>::run` | yes | `stop` |
| `bar-battery-helper` | `bar_battery_helper::run` | yes | `stop`, paths as parameters |
| `bar-location-daemon` | `bar_location_daemon::run(state, runtime, tzdata)` | yes | `stop` |

None takes `stop`: they listen for signals inside, in `bar-daemon-core/src/daemon.rs`, in the
helper's `lib.rs`, and in the location service's `bus.rs`. There, a signal also begins an
orderly end (finish writes, give inhibitors back), so `stop` has to go through the same
way. The five session daemons also read about 30 variables of the environment, each where it is
needed; there is no `Config` yet. Both are work for `daemon.rs` and belong together.

