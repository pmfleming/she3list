# bar-api

The messages of the five session daemons of `daemons/bar`, as types. Each has a socket of its
own, and they are built and changed together. So this is one crate with a module for each
daemon, and what they share is beside the modules. All of it is on the binary socket, and nothing of
it is JSON.

The general pattern is in [`../README.md`](../README.md). This file has what is particular to `bar`.

## Who answers what

| Daemon | Module | Methods | Streams |
|---|---|---|---|
| `bar-daemon` | `status` | `bar.snapshot`, `media.*` (3), `audio.*` (3), `brightness.*` (2), `theme.*` (2), `search.*` (3) | `media.changed`, `audio.changed`, `brightness.changed`, `osd-hardware.changed`, `theme.changed` |
| `activity-daemon` | `activity` | `activity.*` (3), `locations.*` (3), `location.*` (5), `todos.*` (3), `agenda.*` (8) | `activity.changed`, `timezone.changed` |
| `power-daemon` | `power` | `power.snapshot`, `battery.*` (11), `powerProfile.*` (4), `powerSleep.*` (8) | `battery.changed`, `battery.operation`, `power-profile.changed`, `power-sleep.changed`, `sleep-policy.changed` |
| `compositor-daemon` | `compositor` | `compositor.snapshot`, `workspace.*` (8), `displayPolicy.set`, `displayFocus.*` (2), `displayLayout.*` (3), `displayProfiles.set` | `workspaces.changed`, `workarea.changed`, `compositor.changed`, `display-policy.changed` |
| `notification-daemon` | `notifications` | `notifications.*` (21) | `notifications.changed`, `notifications.active.changed` |

What is asked about updates is not here: the update daemon answers it.

| In a module | What |
|---|---|
| `status` | `media`, `audio`, `brightness`, `theme`, `search` |
| `activity` | `location`, `weather`, `sky`, `calendar`, `agenda` |
| `power` | `battery`, `operations`, `profile`, `sleep` |
| `compositor` | `workspaces`, `displays` with `output`, `layout`, `profiles` and `focus` |
| `notifications` | `active`, `history`, `center`, `settings` |

`published` is for all: the number of a state, and which start of the daemon it belongs to. A module
has one `declare_api!` for what one part of its daemon answers, with a number for the table that no
other one of the crate has. The words of a launch that `app-daemon` also keeps, such as `Lease`, are
in `workspace_wire` of `shelllist-daemon-core`.

## What a slow caller hears

Of most streams only the newest state: a gap in the `revision` is no loss. `battery.changed`,
`power-sleep.changed` and `osd-hardware.changed` tell every step, and say `Missed` when one is left
out. Any stream says `Missed` to a caller with too much unread, and then the whole state comes. The
rule is in the section "State" of [`src/lib.rs`](src/lib.rs).

## The tests

Every module has `examples` with a message of every kind and everything optional in it. The
declaration writes the tests that one side reads what the other writes, and that the types keep the
rules of the socket. `tests/meaning.rs` has what the types do not say: what may be dropped when a
caller goes away, that the longest answers fit, and that what the daemons keep in files is read as
before.

`daemons/bar/tests/session` starts the real daemons in a folder of the test, and asks each of them
for every method and every stream.

## The other small crates of `bar`

| Crate | What for | |
|---|---|---|
| `bar-native-api` | What the parts with PipeWire and udev give to the daemon *in the same process*: traits and tokio channels, no message | stays; `AudioState` in it is from here |
| `bar-location-api` | The rules for a place and the names of time zones, for `activity-daemon` and the location service of the system. Needs the table of all zones | stays; its types moved here |
| `bar-battery-helper-api` | Names and limits of the helper that runs as root, on D-Bus | stays. A program of the system must not get the messages of the session |

## What does not fit the pattern

* **A state that is not kept as it is sent.** The daemon keeps a display as Hyprland describes it,
  and makes `output::Output` from that. So `DisplayPolicyState` has a parameter, and an answer
  with the wrong one does not compile.
* **Types that are also files.** The sleep policy, and layouts and profiles of displays, are read
  from files of the daemon with `deny_unknown_fields`. A field that they lose is a file that is not
  read any more.
* **Search** has no caller: a user interface in Rust can call `shelllist-search` itself.

## Library and binary

| Program | `run` in a library | Main is thin | Missing |
|---|---|---|---|
| `bar-daemon` | `bar_status::run` | no: also the commands `workspace`, `agenda`, `idle`, `debug`. They call the library, so this is fine | `stop` |
| `notification-`, `power-`, `compositor-`, `activity-daemon` | `bar_<name>::run` | yes | `stop` |
| `bar-battery-helper` | `bar_battery_helper::run` | yes | `stop`, paths as parameters |
| `bar-location-daemon` | `bar_location_daemon::run(state, runtime, tzdata)` | yes | `stop` |

None takes `stop`: they listen for signals inside, each session daemon in its module of
`bar-daemon-core/src/daemon`, the helper in its `lib.rs`, and the location service in `bus.rs`.
There, a signal also begins an orderly end (finish writes, give inhibitors back), so `stop` has to go
through the same way. The five session daemons also read about 30 variables of the environment, each
where it is needed; there is no `Config` yet. Both belong together.
