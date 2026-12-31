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
| 1 | Media | `bar-daemon` | `media.operation` | `media.changed` | parameters, results and state; dispatch by hand | planned |
| 1 | Snapshots, subscriptions, the parts of every event | all | `bar.snapshot` | | by hand | planned |
| 2 | Locations, weather, time zone | `activity-daemon` | `activity.refresh`, `locations.*` (3), `location.*` (5) | `activity.changed`, `timezone.changed` | state typed except the texts for display; the parameters inside functions; replies with `json!` | planned |
| 3 | Calendar range, to-dos | `activity-daemon` | `activity.queryRange`, `todos.*` (3) | (the above) | yes | planned |
| 3 | Agenda | `activity-daemon` | `agenda.*` (8) | (the above) | parameters yes; some results with `json!` | planned |
| 4 | Audio, brightness, hardware state | `bar-daemon` | `audio.*` (3), `brightness.*` (2) | `audio.changed`, `brightness.changed`, `osd-hardware.changed` | yes; audio already declared with a macro | planned |
| 5 | Battery | `power-daemon` | `battery.*` (11) | `battery.changed` | yes, except the texts for display; the operations read by hand | planned |
| 6 | Power profile | `power-daemon` | `powerProfile.*` (4) | `power-profile.changed` | yes | planned |
| 7 | Sleep | `power-daemon` | `powerSleep.*` (8) | `power-sleep.changed`, `sleep-policy.changed` | yes; the types are next to code that reads files | planned |
| 8 | Displays | `compositor-daemon` | `displayPolicy.set`, `displayFocus.*` (2), `displayLayout.*` (3), `displayProfiles.set` | `display-policy.changed` | outer types yes; outputs, layouts and focus values are JSON of the compositor | planned |
| 9 | Notifications | `notification-daemon` | `notifications.*` (19) | `notifications.changed`, `notifications.active.changed` | yes; three requests inside functions | planned |
| 10 | Workspaces | `compositor-daemon` | `workspace.*` (8) | `workspaces.changed`, `workarea.changed`, `compositor.changed` | yes; requests are in `shelllist-daemon-core` | planned |
| 11 | Theme | `bar-daemon` | `theme.*` (2) | `theme.changed` | yes | planned |
| 12 | Search | `bar-daemon` | `search.*` (3) | | requests yes, replies with `json!` | planned |
| 13 | Updates | `bar-daemon` | `updates.refresh`; 8 more that it only passes on | `updates.changed` | state in `shelllist-update-status` | planned |

The first rows are what the panels Media and Time and weather need, then what Audio,
Battery and Calendar need.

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
