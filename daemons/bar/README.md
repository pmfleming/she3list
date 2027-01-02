# bar-daemon

The session service is split into independently restartable processes. Each has a socket of its
own, the [binary one](#the-sockets), and answers only its own methods and streams.

| Executable / user service | Responsibilities | Session bus name |
| --- | --- | --- |
| `bar-daemon` | Media, audio, brightness, hardware OSD, theme, search | none |
| `notification-daemon` | Notification server, history, privacy and toast routing | `org.freedesktop.Notifications`, for all programs |
| `power-daemon` | Battery, profiles, sleep, lid and critical-battery policy | none |
| `compositor-daemon` | Workspace lifecycle, display policy, geometry and preferences | none |
| `activity-daemon` | Agenda, locations, weather, clocks and timezone | none of its own |

Each executable supports `daemon`. Each owns a
correspondingly named socket in `XDG_RUNTIME_DIR`. Shelllist connects directly to each owner. Enabling
`services.bar-daemon.enable` installs and starts all five services under the
configured session target, with separate failure/restart lifetimes. A service
that ends with an error is started again for as long as it takes, after waits that
grow from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).
The idle service does the same. Only the
compositor process exits on compositor session replacement. Display and activity
processes observe logind sleep transitions independently of power policy.

Deploy the matching package and Shelllist together, stop the old monolithic
service, and start the five new services. Persistent paths and helper/polkit IDs
are unchanged; no data copy is needed. The store of the agenda has a lock, so only one
program writes it. While another one has it, also a legacy monolith, the activity owner
runs without an agenda and says so in `activity.changed`. Start it again when the other
one has stopped. For offline agenda maintenance, stop
`activity-daemon.service` and prevent its activation during maintenance.
Workspace shortcuts and maintenance commands remain `bar-daemon workspace ...`
and `bar-daemon agenda ...`; idle callbacks address the power owner.

Each session process has its own assembly crate. Shared policy and transport code live
in `bar-daemon-core`, which has no PipeWire or udev dependency. What is said on the
sockets is in [`api/bar`](../../api/bar/README.md), which callers use too.
Native providers depend on the small `bar-native-api` contract: only status and
notifications link PipeWire, and only power links udev. An ELF dependency test
checks these boundaries for the actual executables, including debug builds.
Snapshots remain local to each process; there is no cross-process atomicity.
Update notifications go over the socket of `notification-daemon`, each with a name that it keeps;
other alerts use the standard notification interface. External notification
servers retain their summary-only delivery semantics.

The Cargo workspace also contains independent `bar-battery-helper` and
`bar-location-daemon` packages. The root battery service links only its small
contract crate and the daemon framework, excluding PipeWire and Turso. Build and
test the complete distribution with `cargo build --workspace` and
`cargo test --workspace --all-targets`.

## Updates

Everything about updates is asked at the [update daemon](../update/README.md). It hands a
notification over with `notifications.notifyUpdate`, and a click on that one asks it to show the
run. That is all that is left here.

## What is whose

The shell owns layout, rendering, animation, input, and system-tray menu hosting. The daemons own session/system integration, normalized state, policy, and effects.

## Current domains

- Activity summaries and bounded range queries across multiple local ICS files/directories, persistent local todos, and configured world clocks
- Hyprland monitor/workspace snapshots, normalized active-window state, and Lua-aware workspace focus
- MPRIS discovery, observed-playback recency, explicit player pins, conservative content classification and session-local control-mode overrides, artwork/timing, seek correction and playback actions
- Native PipeWire default-output volume/mute and default-input mute state, with bounded output adjustments
- Backlight discovery, watched sysfs state, and permission-safe bounded adjustment
- Native Linux power-supply monitoring, ThinkPad charge protection, recoverable charge-once, health/cycle telemetry, and configurable deduplicated alerts
- power-profiles-daemon state, driver metadata, degradation state, and validated profile changes
- systemd-logind sleep capabilities, active inhibitors, confirmed lock-before-suspend/hibernate actions, shared/separate idle profiles, and read-only ThinkPad sleep diagnostics
- Native Freedesktop notification server with expiry, actions, DND, active state, and embedded Turso 0.8.4 history; resilient SwayNC fallback adapter
- systemd-timedated timezone, city, abbreviation, and current UTC offset

Notification storage now uses typed relational rows in `notifications-turso-v2.db`;
old SQLite and Turso v1 history, settings, policies and delivery keys are not
imported. Deploy matching Shelllist sources for session-state retirement on
reconnect. If `BAR_DAEMON_NOTIFICATION_DATABASE` is
set, change it to a nonexistent file in a dedicated state directory before
cutover. See [notification storage and cutover](docs/notifications-storage.md).

Activity location clocks derive their current offset, abbreviation and map regions
locally from IANA timezones at one projection instant, independently of weather
availability or cached forecast offsets. Invalid/missing zones retain row identity
but publish `clock_unavailable: true`; consumers must not display numeric defaults
as UTC. Weather cache, retry and availability semantics are unchanged.

The package also provides **`bar-location-daemon`**, a separate Rust system service
for GeoClue-first timezone updates and bounded failure retries. Confirmed GeoClue
IP results are accepted directly; other results require matching canonical IP
and GeoClue timezones, with no distance limit. It replaces
the former Python location updater, not the session daemon's read-only timezone
observer. Enable `nixosModules.location-timezone` with
`services.location-timezone.enable = true`; see [location/timezone](docs/location-timezone.md).
The embedded boundary library requires Rust 1.88+ and ships ODbL data attribution.

## Development builds

The framework and the update crates are in this repository. From the repository
root:

```sh
nix develop --command cargo test --all-targets --locked -p bar-daemon
nix build .#bar-daemon
```

See [Building and testing the daemons](../README.md).

## Usage

```sh
bar-daemon daemon
BAR_DAEMON_NOTIFICATION_BACKEND=swaync bar-daemon daemon # temporary fallback
bar-daemon debug sleep-diagnostics # read-only kernel/swap/ThinkPad evidence
bar-daemon debug lock-state        # read-only Hyprland lock-notification probe
```

See [`docs/architecture.md`](docs/architecture.md) for ownership and recovery boundaries, [`docs/quality-policy.md`](docs/quality-policy.md) for metric baselines, [`docs/battery.md`](docs/battery.md) for ThinkPad setup, policy, and migration details, [`docs/power-sleep.md`](docs/power-sleep.md) for logind and Hyprland sleep integration, [`docs/activity-module-plan.md`](docs/activity-module-plan.md) for the Activity roadmap and configuration, and [`docs/protocol.md`](docs/protocol.md) for what the messages do not say themselves.

## Offline Agenda export and restore

Manually stop the daemon and prevent automatic restart first; these commands
never control services. Explicit absolute paths are required, with private owned
directories (0700); there is no default live store path.

```sh
bar-daemon agenda export --store-dir /absolute/private/agenda --output /absolute/private/backups/agenda.json
bar-daemon agenda restore --store-dir /absolute/private/agenda-recovered --input /absolute/private/backups/agenda.json
```

Export requires an existing valid, unlocked store and a new output file outside
it. Restore requires a **nonexistent** destination directory and a private backup
file; neither command overwrites existing files. Logical backups preserve
records, revisions, source metadata and operation receipts, including committed
WAL data through the store engine—not a copy of a live DB file. Keep the original
backup, legacy migration backup and provider configuration; stale JSON alone is
not lossless rollback. Verify recovery in a separate directory before manually
selecting it and restarting. See [the recovery runbook and isolated checks](tests/agenda-maintenance.md).

## The sockets

Each of the five daemons listens on a socket of its name in `$XDG_RUNTIME_DIR`, such as
`power-daemon.sock`, and speaks the frames of the framework, see
[how both sides behave](../../framework/contracts/socket-connection.md). The folder and the socket
must be private (`0700`), and a caller must have the same user id. If it cannot listen, the daemon
ends. A second daemon ends too, before it has touched anything. Both ends are the same build, and
another one is turned away at the opening. The daemon does not start by being called: the target of
the session starts it.

`bar.snapshot`, `power.snapshot`, `activity.snapshot`, `notifications.snapshot` and
`compositor.snapshot` have the state of all streams of their daemon, read at one moment. Every state
has a `publication`, an `epoch` and a `revision`: a higher revision of the same epoch is newer, and
another epoch is another start of the daemon. What a method answers has none, because it is what
this one call did and not what there is now. A state that is equal to the one before is not told. A
watch begins with the whole state. What a caller hears that is slower than the changes is in
[`api/bar`](../../api/bar/README.md#what-a-slow-caller-hears): a gap in the revision is no loss.

When what observes a state has stopped, the state says so with `available` and `error`, and stays so
until the daemon is started again.

A longer change of the battery belongs to the connection that began it. Nobody else can see or
cancel it. When the connection ends it is cancelled, and no other one begins before it is
known what became of the battery. After a crash nobody knows, and nothing is done again by itself.

A change of the agenda, of the cities, of where the computer is or of the notifications goes on when
its caller goes away, and the daemon waits for it before it ends. When nobody can say whether it was
made, the answer is `Unconfirmed`. Then ask `agenda.receipt` with the name of the change, or
`location.status`; of the notifications, read the state or the history again.

It is the same for the workspaces and the displays. Ask `workspace.operation.get` with the name of a
launch or of a close, and read the state of the displays again. A workspace that was lent stays so
until `workspace.lease.release`, also when its caller goes away. A layout that is being tried goes
back by itself when nobody keeps it in time, also after a crash. The work areas are only looked for
while somebody watches `workarea.changed`. `compositor-daemon` belongs to one session of the
compositor: when that is gone, the daemon ends with an error, and the next one is for the next
session.

Of the players, the sound, the screen and the colours it is the same once more. A player has two
seconds to say that it has done something, and after that the answer is `Unconfirmed`. The lights of
the keyboard are only looked for while somebody watches `osd-hardware.changed`. `theme.resolve` only
shows colours, and `theme.configure` tells them to everybody. A list for `search.query` belongs to
the connection that gave it, and goes with it.

### What is still JSON

No message between the daemons and their callers. What they read and write besides that is, and
`clippy.toml` closes their crates to more of it: every place that is left says what dictates it.

| What | Where | Goes with |
|---|---|---|
| The answers of Hyprland, and the settings given back to it | `hyprland.rs`, `display_policy.rs`, `display_policy/focus.rs` | stays: Hyprland wants it so |
| The name of a default device | `bar-audio-native` | stays: PipeWire gives it so |
| What the web says: the forecast, places, the title of a video, where a network is | `activity/weather.rs`, `activity/place_search.rs`, `media/youtube.rs`, `bar-location-daemon` | stays: the services answer so |
| What SwayNC says of itself | `activity/notifications/swaync.rs` | stays: SwayNC prints it so |
| The request to the clipboard | `activity/notifications/context_actions.rs` | job 6, when `clip` moves |
| What the location service says on the system bus, and its public file | `timezone.rs`, `bar-location-daemon` | the move of the system side |
| The fields of an entry, of a receipt, of a place and of its forecast | `activity/agenda_store`, `activity/location_store.rs` | job 12, state into the store |
| The fingerprint and the size of an entry, which are those of its JSON in the store | `activity/agenda.rs`, `activity/agenda_adapter.rs`, `activity/agenda_service.rs` | job 12, state into the store |
| The files of the policies, the displays, the workspaces, the battery and the location service | `paths.rs`, and through it `sleep_policy.rs`, `sleep_policy/critical.rs`, `power/automation.rs`, `battery/config.rs`, `display_policy.rs`, `display_policy/focus.rs`, `display_policy/layout.rs`; `workspace/journal.rs`, `battery/history.rs`, `bar-location-daemon` | job 12, state into the store |
| The file of an export of the agenda, and the files from before the store | `activity/agenda_store` | job 12, state into the store |

The file of the calendars, `activity.json`, is written by its owner. Tests have more of it, where
they make up one of these files, an answer of Hyprland (`display_policy/output.rs`), or the colours
of the library that `theme.rs` is measured against.

### Where the tests look

The tests start the real programs, on a private bus and in folders of their own. Where hardware is
looked for, a variable says another place: `BAR_DAEMON_BACKLIGHT_ROOT`,
`BAR_DAEMON_POWER_SUPPLY_ROOT` and `BAR_DAEMON_LED_ROOT`.

## Browser media sources

MPRIS content URLs provide offline service labels for YouTube, Vimeo, SoundCloud,
Spotify, Pocket Casts and Audible without replacing the browser's control target.
Only explicit content metadata or unambiguous URL patterns classify content;
unknown sources remain usable. Online lookup is off by default. To fill missing
YouTube title/channel/artwork, set `BAR_DAEMON_YOUTUBE_METADATA=1` in the daemon's
service environment and restart it. This sends recognized video IDs to YouTube
without cookies, page scraping or browser extensions. Playback never waits for
lookup. See [media source metadata](docs/media.md) for additive wire fields,
bounds, caching, supported paths and privacy boundaries.

## Isolated Chromium media apps

Chrome publishes one MPRIS player per browser process, not per app window. Use a
separate `--user-data-dir` for each audio app and export these optional labels in
its launcher before starting Chrome:

```sh
export SHELLLIST_MEDIA_IDENTITY='Pocket Casts'
export SHELLLIST_MEDIA_DESKTOP_ENTRY='com.laufan.pocketcasts'
```

The desktop entry ID is the installed filename without `.desktop`. Both values
must be present; the ID accepts ASCII letters, digits, dots, underscores and
hyphens (starting with a letter/digit), and each value is limited to 128 bytes.
The daemon resolves the browser's actual D-Bus owner PID, reads only that process's
environment for the labels, and never logs or persists process data. If Chromium
has dropped these labels, the daemon also recognizes the isolated Pocket Casts
and Audible launcher convention: `--class=com.laufan.pocketcasts` or
`com.laufan.audible`, a matching absolute `--user-data-dir` ending in
`chrome-web-apps/<class>`, and an HTTPS `--app` URL on `play.pocketcasts.com` or a
supported Audible regional host. All three must agree. Native NUL-separated argv
and Chromium's flattened process title are supported; ambiguous values fail
closed. Shared-profile `--app-id` PWAs and ordinary browser tabs are not inferred.
Missing, invalid or inaccessible hints fall back to the player's own identity.
These are presentation hints, not trusted authorization or playback routing
information. No browser profile contents, cookies or history are read.

Player IDs and controls remain tied to the original MPRIS service. Track titles,
authors/hosts, albums, artwork and seek support come from Chrome/the site's Media
Session implementation; no browser history, cookies, or page scraping is used.
Players may only appear after playback starts. Regular Chrome is unchanged.

## Brightness control

Observation and adjustment share one service and lock, including readback and state
publication. Adjustments use requested sysfs brightness (not lagging hardware
feedback), round to the nearest raw level, and stay between 1% and 100%.

On the default `/sys/class/backlight` root, failed direct writes fall back to
`brightnessctl`, with a two-second timeout and child termination on cancellation.
`BAR_DAEMON_BACKLIGHT_ROOT` overrides the root for **both** observation and control;
any explicit override disables the helper fallback so fixture writes cannot reach
real hardware. The override is read once at service startup.

Run the isolated regression tests with `cargo test brightness`; they use temporary
backlight files and fake helpers, never the host backlight.

## Development

Hyprland IPC comes from the framework's `crates/shelllist-hyprland`. No separate
Hyprland checkout is needed.

```sh
nix develop ../..
cargo fmt --check
cargo clippy --all-targets -- -D warnings
# Every bar crate, including the private PipeWire and native idle fixtures. The
# dev shell supplies PipeWire and HYPRIDLE_TEST_BIN.
bash tools/quality-fixtures.sh
bash tools/quality-fixtures.sh coverage
nix build --no-link ../..#bar-daemon
```

The Nix check `bar-daemon` runs all default-feature tests, including the ignored
PipeWire and native idle fixtures. The native test uses a private Wayland display, test-owned D-Bus
configuration, mock logind, and an isolated home; it cannot suspend the host.
The patched Hypridle package is shared with Shelllist, not separately vendored:
see [`packaging/hypridle/README.md`](packaging/hypridle/README.md).
The real Qt workspace handoff test is separately opt-in because it requires an
isolated compositor and Qt environment unavailable in the package sandbox. Supply
`WORKSPACE_TEST_HYPRLAND`, `WORKSPACE_TEST_PARENT_DISPLAY`, `WORKSPACE_TEST_DBUS`,
`WORKSPACE_TEST_QML`, and `WORKSPACE_TEST_QT_PLUGINS` (plus optionally
`WORKSPACE_TEST_CXX`), then run:

```sh
cargo test --locked --features native-workspace-handoff --test workspace_handoff -- --ignored
```

Nix reads tracked files only: `git add` new source files before building.
