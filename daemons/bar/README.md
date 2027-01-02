# bar-daemon

The session service is split into independently restartable processes. Each has a socket of
its own and accepts only its own methods and streams. All but one are on the binary socket
([below](#the-sockets)). `bar-daemon` still speaks bar-api version 2, lines of JSON, with the
existing object path and interface; there `bar.snapshot {}` returns its state.

| Executable / user service | Responsibilities | Session bus name |
| --- | --- | --- |
| `bar-daemon` | Media, audio, brightness, hardware OSD, theme, updates, search | `org.laufan.BarStatusDaemon` |
| `notification-daemon` | Notification server, history, privacy and toast routing | `org.freedesktop.Notifications`, for all programs |
| `power-daemon` | Battery, profiles, sleep, lid and critical-battery policy | none |
| `compositor-daemon` | Workspace lifecycle, display policy, geometry and preferences | none |
| `activity-daemon` | Agenda, locations, weather, clocks and timezone | none of its own |

Each executable supports `daemon`, and `bar-daemon` also `client`. Each owns a
correspondingly named socket in `XDG_RUNTIME_DIR`. Shelllist connects directly to each owner. Enabling
`services.bar-daemon.enable` installs and starts all five services under the
configured session target, with separate failure/restart lifetimes. A service
that ends with an error is started again for as long as it takes, after waits that
grow from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).
The idle service does the same. Only the
compositor process exits on compositor session replacement. Display and activity
processes observe logind sleep transitions independently of power policy.

The extracted executables, user services and sockets use the names above without
the former `bar-` prefix. Deploy the matching Shelllist and restart the session
to replace the old user services. D-Bus identities, configuration variables and
persistent data paths retain their existing names for compatibility.

Deploy the matching package and Shelllist together, stop the old monolithic
service, and start the five new services. Persistent paths and helper/polkit IDs
are unchanged; no data copy is needed. The activity owner refuses agenda startup
while a legacy monolith is still running and holds its old bus name until
shutdown, excluding later legacy startups. The status endpoint uses the distinct
`org.laufan.BarStatusDaemon` name. For offline agenda maintenance, stop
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

## Shelllist Updates

The desktop update monitor exports a genuine `shelllist-updates` StatusNotifierItem
(with native menu and watcher recovery), reads the worker's bounded per-run ledger,
and sends meaningful outcome notifications. `updates.queryHistory` supplies
revision-fenced, searchable pages; `updates.readLog` supplies a bounded read-only
worker journal or private manual rebuild log. `updates.getOverview` reads the
installed worker's bounded, unprivileged status report for deployment/baseline,
installed versions, successful checks and timer schedules, plus unresolved
history issues. Recovery annotations never rewrite historical failures. See
[worker status](docs/update-worker.md) for deadlines and executable configuration.
The catalog also imports the existing
user-owned `nixos-rebuild/history.jsonl` ledger and live markers under XDG state;
`BAR_DAEMON_REBUILD_STATE_DIR` can override that directory. Explicit rebuild
completion notifies even when unchanged; automatic no-change checks stay silent.
Old successful rebuilds import without a popup backlog. No new update execution
API is exposed. `bar-daemon debug update-history` diagnoses these reads without
sending notifications or changing the running system.

Install the matching Shelllist application for the launcher/icon/viewer and the
matching update-worker with `notificationOwner = "desktop"`. Old/legacy records
do not trigger desktop delivery. `BAR_DAEMON_UPDATE_DESKTOP=0` disables the tray and
publisher for rollback; coordinate the worker's switch back to legacy ownership.
`BAR_DAEMON_SHELLLIST` optionally supplies the absolute launcher executable when
it is not on the user service's PATH. Native notifications have transactional
idempotency keys; external notification backends receive summary-only messages
without a claim of exactly-once delivery or retained action support.

Behavior, coverage, migration and evidence are in `docs/updates.md`
in the repository of the older QML shell, which is not part of this one.


Rust status, policy, and action service for a Quickshell desktop bar.

Quickshell owns layout, rendering, animation, input, and system-tray menu hosting. `bar-daemon` owns session/system integration, normalized state, policy, and effects. It exposes `bar-api` version 2 over session D-Bus and through the retained JSON Lines client.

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
- Event-driven NixOS delayed-update readiness and read-only worker job status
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
bar-daemon client
bar-daemon debug protocol-registry
bar-daemon debug sleep-diagnostics # read-only kernel/swap/ThinkPad evidence
bar-daemon debug lock-state        # read-only Hyprland lock-notification probe
```

JSONL example:

```json
{"op":"call","id":"snapshot","method":"bar.snapshot","params":{}}
{"op":"subscribe","id":"subscribe","streams":["audio.changed","media.changed"]}
{"op":"call","id":"media","method":"media.operation","params":{"operation":"play-pause"}}
{"op":"call","id":"media-cycle","method":"media.operation","params":{"operation":"cycle"}}
{"op":"call","id":"media-rewind","method":"media.operation","params":{"operation":"seek","offset_seconds":-30}}

{"op":"shutdown","id":"shutdown"}
```

See [`docs/architecture.md`](docs/architecture.md) for ownership and recovery boundaries, [`docs/quality-policy.md`](docs/quality-policy.md) for metric baselines, [`docs/battery.md`](docs/battery.md) for ThinkPad setup, policy, and migration details, [`docs/power-sleep.md`](docs/power-sleep.md) for logind and Hyprland sleep integration, [`docs/activity-module-plan.md`](docs/activity-module-plan.md) for the Activity roadmap and configuration, and [`docs/protocol.md`](docs/protocol.md) for the complete transport contract.

D-Bus endpoint:

- Bus: `org.laufan.BarStatusDaemon`
- Path: `/org/laufan/BarDaemon`
- Interface: `org.laufan.BarDaemon1`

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

`power-daemon`, `activity-daemon`, `notification-daemon` and `compositor-daemon` listen on a socket
of their name in `$XDG_RUNTIME_DIR`, such as `power-daemon.sock`, and speak the frames of the
framework, see
[how both sides behave](../../framework/contracts/socket-connection.md). The folder and the socket
must be private (`0700`), and a caller must have the same user id. If it cannot listen, the daemon
ends. A second daemon ends too, before it has touched anything. Both ends are the same build, and
another one is turned away at the opening. The daemon does not start by being called: the target of
the session starts it.

`power.snapshot`, `activity.snapshot`, `notifications.snapshot` and `compositor.snapshot` have the
state of all streams of their daemon, read at one moment. Every state has a `publication`, an `epoch` and a `revision`: a
higher revision of the same epoch is newer, and another epoch is another start of the daemon. A
watch begins with the whole state. Of the battery and of sleep every step is told, and a caller that
is too slow hears how many it has missed; of the others it gets the newest.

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

## Direct Unix JSONL ingress

What follows is about `bar-daemon`, which is not on the binary socket yet.

The shared listener serves `$XDG_RUNTIME_DIR/bar-daemon.sock`. Runtime directory
and socket must be private `0700`, canonical and owned by this UID; the framework
checks kernel peer identity. Listener failure fails the daemon, also for D-Bus
users. The socket invokes the same exported in-process service boundary, domain
coordinators and state store. It does not proxy D-Bus or start another set of
state monitors. Event destinations are transport-neutral and each subscription
retains its existing independent domain workers and bounded/coalesced sources.

Ownership follows socket lifetime, never a frontend-supplied string. Subscription
loss releases the demand for the hardware state and forwarders only for that owner. D-Bus ownership uses the
shared connection monitor.

Shelllist independently selects this listener with `SHELLLIST_BAR_SOCKET=1`.
The bridge remains the default; a rebuild alone does not select the socket.
Matching producer/frontend builds and an already-running daemon are required.
There is no automatic bridge fallback after uncertain dispatch. Atomic read/event
ordering and cached current-state recovery apply on both transports. Startup
activation, maximum payload, sustained load, matched release performance,
installed-session and OS-process-crash acceptance remain open.

Private producer tests exercise actual Unix/D-Bus dispatch and validation parity,
mixed subscriptions, unrelated audio bursts, foreign cancellation and independent
cleanup of what is only observed on demand. These are not tests of the full desktop.

## Atomic state publications

Each stream projection carries `_publication: {epoch, revision, previous_epoch?}`.
The same projection is used by `bar.snapshot`, initial subscription and changed
events, captured with its per-domain clock under the state-store lock. Revisions
are positive and at most 2^53 - 1; rollover starts a fresh random epoch and
retains its predecessor through coalescing. Unchanged state does not advance;
explicit history invalidations do. Health failures advance the affected domain's
publication too, without stamping previously captured payloads.

Effect receipts remain unchanged. Successful replies containing a domain also
include a separately captured `data.snapshot` for that domain. Do not treat the
original receipt as current state.
`theme.resolve` is a pure preview; only `theme.configure` publishes live roles.
Consumers remove `_publication` before interpreting domain-only payloads (notably
the string-valued theme role map). Matching frontend/producer builds are required.

Replacement watches may skip revisions. The bounded hardware-OSD stream still
loses historical edges when lagged; a fresh cached read
recovers only current state and must not replay effects. Tests cover atomic
captured reads, health failure, independent clocks, rollover lineage, coalescing,
receipt reconciliation and transition overflow. This is not periodic liveness,
installed-session or release-performance acceptance.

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
