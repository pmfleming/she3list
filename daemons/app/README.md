# app-daemon

Rust application catalog, Hyprland window identity, process-tree CPU and resident-memory accounting, and activation policy for the Shelllist launcher.

```sh
nix develop
cargo test --profile store --locked -p app-daemon    # the database is too slow unoptimised
cargo test --profile store --locked -p app-api       # the messages of its socket
nix build .#app-daemon
```

Run these from the repository root; see [Building and testing the daemons](../README.md). Hyprland IPC comes from the framework's `shelllist-hyprland` crate; no vendored copy or separate Hyprland checkout is needed. Without Nix, install the pinned Rust plus `sh`, `sleep`, and `dbus-daemon`. Runtime launching needs UWSM or a user systemd manager plus the configured launch helpers.

`app-daemon daemon` serves `$XDG_RUNTIME_DIR/app-daemon.sock`, and that is its only door: no D-Bus interface and no lines of JSON. Resource collection is isolated behind an injectable Linux provider so procfs, cgroup, and energy edge cases can be tested without relying on the host.

After an error the unit `app-daemon.service` starts the daemon again. It never gives up, and waits longer each time, from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).

The messages of the socket are the crate [`app-api`](../../api/README.md) in `api/app`; its one table, `app_api::applications`, names every method and stream. The daemon is a library, `app_daemon::run(config, stop)`; `src/main.rs` adds the command line, logging and signals. Its data are in the [project store](../../store/README.md); [how it was moved there](docs/move-to-the-project-store.md) also says what works without the database.

`applications.execute` answers as soon as the operation is accepted. What becomes of it follows under the number of the same call: a whole state for `running`, and one for `completed`, `failed`, `cancelled` or `unknown`, and then the end. Whoever wants it later watches `applications.operation` with the `id`, or asks `applications.operation.status`. An operation that is over still has a state there: the latest 256 are kept for up to 15 minutes. An id that is unknown, expired or of another connection is refused with `NoOperation::NotKnown`. `applications.operation.cancel` ends an operation that is under way; to stop watching it does not. There are at most 128 active operations, and 32 for a connection; one more is `NotDone(Busy)`.

**Keep the connection until the operation is over.** When it ends, its operations are cancelled. A launch that was handed over is not undone.

Use each application's `revision` as `expected_revision` for row actions. This target-scoped number covers the full desktop entry (including launch/action metadata), saved preferences, compositor availability, and the target's window identities/placements. Titles, focus order, resource samples and unrelated applications do not invalidate it. The `revision` of a page and `applications.revision` are about the whole state, and are accepted as a stricter condition. If it does not match, the action is refused with `NotBegun::Changed` **before an operation is accepted**. Read the state again and let the person decide again; never repeat an action by itself.

With a `request_id` a launch can be asked for twice and is done once, also on a new connection. The same key for something else is `NotBegun::KeyUsed`, and one that belongs to a connection that is still there `NotBegun::KeyOfAnother`.

Entries marked `DBusActivatable=true`, including entries without `Exec`, use the bounded `org.freedesktop.Application.Activate`/`ActivateAction` protocol first. Startup/activation tokens are forwarded. If activation fails and a valid Exec fallback exists, normal launcher handoff is used; otherwise the operation reports the activation failure.

Other graphical launches, terminal applications, and desktop actions pass their desktop IDs directly to `uwsm-app -t service` (the fast, drop-in client for `uwsm app`) and run in unique units in `app-graphical.slice`. Service-mode handoff returns after the application executable starts instead of keeping the operation open for the process lifetime. This lets UWSM interpret `Terminal`, `Path`, and desktop-action metadata itself.

When UWSM is unavailable, `systemd-run` isolates graphical `gtk-launch` handoffs in independent scopes, and terminal/parsed commands in `Type=exec`, `ExitType=cgroup` services. Desktop `Path` and terminal actions are honored. Applications survive stopping or restarting the daemon's service. Launcher handoffs are bounded to ten seconds and nonzero launcher exits are failures; diagnostic capture is bounded. After a checked launch handoff, a `running` operation carries `launch_backend`/`launch_scope` before window placement finishes. The owning client's operation-status read retains that receipt, so a chooser can hide without losing the operation, as long as its connection stays. Focus completion acknowledges compositor dispatch; close completion means a close request was sent, not that the window disappeared (the application may ask to save). Consumers must reconcile window snapshots before reporting windows closed. If neither manager helper exists, unmanaged direct spawning is permitted only outside service cgroups; otherwise launching fails explicitly rather than attaching applications to the daemon's lifecycle. The `systemd-run` fallback requires a working user manager.

Window identity first uses verified live PID/start-time ownership captured at launch or recovered from an active application service. It survives cgroup migration and feeds the same window grouping, resource accounting and action-target resolver. Without that evidence, resolution uses a specific application cgroup, then `StartupWMClass`, desktop-ID and unique reverse-DNS suffix matching. Conflicting verified claims remain unmatched rather than falling back to a guessed catalog owner. This keeps isolated Chromium web apps and terminal-hosted applications attached to their launcher row despite generated Wayland app IDs or host-named scopes. Desktop entries marked `X-Shelllist-LaunchOnly=true` never claim windows or resources. See [application ownership](docs/application-ownership.md) for recovery, boundaries and limitations.

Application queries rank exact names, desktop IDs, prefixes, substrings, metadata, and short acronyms in descending tiers, and can filter the five Shelllist categories: Shell, Browser, Code, Media, and Text. Results expose `match_score`, `match_kind`, `runtime_score`, and the compatible combined `score`, so launchers can explain or customize their ordering.

Query ownership fallback (including procfs reads), ranking and resource projection
run off the async executor against immutable `Arc` snapshots. Settings/resources
publication locks are released before worker execution. At most two projection
jobs may be queued/running, including jobs whose callers have stopped waiting;
framework admission bounds the asynchronous waiters. Snapshot publication cannot
mutate an in-flight query, and stale action revisions still reject before effects.
The service tests gate the worker pool to verify read responsiveness, lock release,
snapshot isolation and permit retention after caller cancellation. This does not
change ranking, demand cadence or history persistence.

Per-application preferences are persisted in `$XDG_STATE_HOME/she3list/she3list.app.db` (default `~/.local/state/she3list/`) and the resource history in `she3list.apphistory.db` beside it. Both start empty: nothing is imported from the files of earlier versions, and they are left alone. The list of installed software is put together anew at each start. The daemon runs without its databases too. `applications.persistence` says whether they are there and, if the one with the preferences is damaged or gone, what a person can choose; `applications.persistence.choose` carries that out, and `applications.persistence.changed` tells of every change. A damaged history begins empty without a question. Where nobody knows whether its file can be read again, the state has a question of its own, and `applications.history.answer` takes the answer: wait, or begin empty ([which cases](docs/move-to-the-project-store.md#the-question-about-the-history)). `applications.catalog` supplies the same records attached to launcher queries; `applications.settings.update` saves a preference, and the catalog has the new category at once. Categories map directly to default workspaces: Shell→1, Browser→2, Code→3, Media→4, and Text→5. The selected workspace overrides launch context. Same-application operations are serialized and use a fresh pre-launch snapshot. Launch, non-running activation, and desktop actions share the same workspace policy. The daemon moves/focuses only an unambiguous new window with verified application identity and process provenance, leaving existing instances in place. Provenance includes the launch unit's MainPID and members, stable D-Bus owner, and established singleton processes captured before handoff; observed PID/start-time identities and descendants survive cgroup migration without accepting recycled PIDs. UWSM remains the preferred launcher, not the workspace-policy owner. A move is successful only after a compositor snapshot confirms the requested workspace.

Launch operations with workspace context have a `placement`: `workspace_id`, `status` (`Pending`, `Placed`, `Unavailable` or `Failed`), and perhaps a `reason`. It stays in the state of the operation. `Completed` with a placement that is `Unavailable` or `Failed` means the application **did start** but placement did not succeed; consumers must show the warning without replaying the launch. Ambiguous multi-window launches, singleton handoffs without a new window, unavailable baselines and unprovable ownership leave windows untouched. Launch-only shortcuts do not claim placement. Launch failure remains an ordinary failed operation without a launch receipt. See [placement safety and validation](docs/workspace-placement.md).

## The socket

The daemon listens on `$XDG_RUNTIME_DIR/app-daemon.sock` and speaks the frames of the framework, see [how both sides behave](../../framework/contracts/socket-connection.md). The folder and the socket must be private (`0700`), and a caller must have the same user id. If it cannot listen, the daemon ends. A second daemon ends too, before it has touched anything.

Both ends are the same build. Another one is turned away at the opening, before anything is asked. The daemon does not start by being called, also not over D-Bus: who finds nobody there is told so. `graphical-session.target` starts `app-daemon.service`, and nothing else does, apart from a person and the restart after an update.

When a connection ends, its watches end and its unfinished operations are cancelled. Completed launches are not undone. After a crash in the middle of a handoff nobody knows what became of it, and the state says so (`unknown`). Nothing is ever launched again by itself, and a new connection does not see the operations of an old one, except through the `request_id` of a launch.

Every state of an operation has a `revision` of its own, given together with the state. It goes up through the phases, cancelling included, and the `id` is never used twice. The numbers of `applications.changed` and its like only name a content: another number means that something has changed, and not what comes first.

What the daemon still reads and writes as JSON is not said between its callers and itself, and `clippy.toml` closes the crate to more of it. Only the first is the format of a foreign program. The others are leftovers of our own, each with the job it goes with:

| What | Where | Goes with |
|---|---|---|
| The answers of Hyprland | `hyprland.rs` | stays: Hyprland gives them so |
| The workspaces that `bar-compositor` lends, over D-Bus | `service/workspaces.rs`, `service/action.rs` | job 7, when `bar` moves |
| The journal of the launches, a file | `service/workspaces.rs`, `service/operations.rs`, `service/action.rs` | job 12, state into the store |
| The text of a stored point | `history/payload.rs` | job 12, state into the store |

## Validation

`cargo test --locked --all-features` includes private D-Bus/compositor integration tests. They create their own bus configuration, isolated HOME/XDG roots, command fixtures, and Unix sockets; no host desktop service is activated. Coverage includes metadata refresh, D-Bus-only activation/actions, operation recovery/ownership, launch failures, the real ten-second handoff timeout, cancellation, shutdown persistence, and compositor recovery.

`tests/session/` talks to the real daemon over its socket, with the types of `app-api`: every method and stream, refusals, operations of other connections, a reader that hangs, and a daemon that is killed in the middle of a handoff. The shell's own client is tested against the finished daemon by the Nix check `ui-client-real-daemon`.

An opt-in, two-case test uses the real user systemd manager to verify that service-mode executables and scope-mode GTK handoffs survive stopping their host service. It creates only uniquely named temporary fixture units/processes and cleans them up:

```sh
cargo test --locked --test systemd_lifetime -- --ignored isolated_
```

This test is excluded from sandbox builds; the private-bus tests run normally in the Nix check phase. Neither suite launches a real graphical application.

## Resource metrics

The daemon samples applications independently of API queries: every two seconds while somebody watches (has a watch on `applications.resources.changed`) or has asked something in the last 15 seconds, and once a minute in the background. It discovers the current user's identifiable systemd/UWSM/Flatpak application cgroups and stable D-Bus application services even when no window exists. Whole-cgroup metrics require that the unit itself resolves to the application; a PID inside an unrelated launcher service uses process-tree accounting instead. Window PIDs and observed descendants provide the fallback; their PID/start-time identities remain tracked after windows or parent processes exit, until the processes exit or their PIDs are reused. Processes explicitly owned by a different application scope are excluded from the parent's accounting. Verified launch roots and their descendants can retain their logical application across a host-named scope migration, but sharing that scope alone never grants ownership of its other members. Previous scope memberships are removed before applying verified ownership, and incomplete or mixed cgroup coverage uses process counters rather than borrowing whole-scope totals. Launch-only entries never claim scopes.

Background applications participate in resource history and energy summaries and are exposed as `running: true` with `running_count: 0` (that count describes windows). Changes in the set of running targets publish application revisions. Unknown services and never-observed, unmanaged windowless processes are deliberately not guessed from executable names: accurate attribution requires a known application unit or a previously observed window/process tree. Every result includes its attribution method, sample interval, process coverage, capability flags, and whether processes are shared by multiple application targets.

After resume, logind notifications wake resource sampling immediately. A CLOCK_BOOTTIME/CLOCK_MONOTONIC comparison also detects sleep before/after each blocking sample, including when the signal connection is unavailable. CPU, cgroup, GPU, network and energy deltas are re-baselined; the first interval has zero duration and is not added to history. Completed disk footprints/workers are retained. Wall-clock changes are not treated as sleep.

Window snapshots and dispatches use the shared bounded Hyprland command socket directly, without spawning `hyprctl`. Window mutations require a valid `HYPRLAND_INSTANCE_SIGNATURE` and a reachable socket for that exact instance; missing/stale sessions never redirect mutations to another compositor. Read-only snapshots retain discovery fallback. Event connection/read failures are logged and restore recovery polling, including failures at startup. Relevant client/focus/workspace events are coalesced for 75 ms; layer, keyboard-layout and submap events do not trigger snapshots. Healthy event delivery uses 30-second window reconciliation and five-minute catalog reconciliation; failures retain five-/thirty-second fallback polling. Reconnect and resume trigger immediate refreshes. Catalog watches cover missing-root parents and symlink ancestors so Nix profile switches do not wait for the slower timer.

Catalog watchers are optional accelerators. Initialization, watch-registration, and runtime failures retain catalog/window reconciliation and retry watcher installation with 1–30 second exponential backoff. A closed event stream never terminates the other state trackers.

`cpu_percent` follows `top` semantics (100% is one logical CPU), while `cpu_percent_of_machine` is normalized to the whole machine. Cgroup `cpu.stat` and `io.stat` deltas are preferred for specific application scopes, preserving completed work from short-lived children; PID start times and `/proc/stat` deltas provide the fallback and avoid PID-reuse errors and wall-clock/suspend skew. Process and thread counts plus major-fault rates are also reported. Procfs sampling is two-stage: the daemon reads lightweight process identity and CPU fields globally, then reads expensive memory, I/O, fd, and DRM details only for attributed processes. Memory details refresh every ten seconds and file footprints every thirty seconds; socket discovery still runs on every sample. Application-directory scans run separately on a bounded two-worker pool and never block publication of CPU, memory, GPU, or network samples.

Memory prefers proportional set size from `/proc/<pid>/smaps_rollup`, avoiding repeated charging of shared pages in multi-process applications. RSS is the fallback. RSS, PSS, private memory, and swap remain separately available, and `memory_source` identifies the source used by the compatible `memory_bytes` field.

GPU usage comes from DRM client counters in `/proc/<pid>/fdinfo`. DRM clients duplicated across file descriptors or processes are counted once. `gpu_percent` is aggregate engine occupancy and may exceed 100%; `gpu_busy_percent` is the busiest engine and is capped at 100%. Resident and allocated GPU memory are reported separately. Capability metadata distinguishes an idle supported GPU from unavailable DRM accounting.

Physical storage I/O comes from `/proc/<pid>/io`; logical cached I/O, operation counts, cancelled writes, and normalized rates are also exposed. Open and memory-mapped files are deduplicated by device and inode. Referenced-file footprint is split between temporary/cache paths and other files.

Application-owned disk space is measured separately by scanning matching directories under XDG config, data, state, cache, runtime, and Flatpak application roots. `disk_space_permanent_bytes` covers config/data/state, `disk_space_temporary_bytes` covers cache/runtime data, and `disk_space_total_bytes` is their sum. This is application data footprint, not package-installed size; unidentified directories and arbitrary `/tmp` names are intentionally not guessed. Directory measurements refresh asynchronously every five minutes, retaining the last completed measurement while a refresh runs or fails. Each walk has a cooperative two-second / 100,000-entry budget, does not follow symlinks or cross filesystem boundaries, and never publishes a partial size. Slow filesystem syscalls can hold a disk worker beyond the time budget but cannot block the resource sampler. Before the first successful scan, disk-space accounting is reported as unavailable.

Network connection count is derived from unique sockets held by the attributed processes, discovered anew on every resource sample independently of the file-footprint cache. Receive and transmit rates aggregate Linux INET_DIAG lifetime counters for the application's known TCP socket inodes, then report interval deltas. Newly opened sockets in already observed processes include their initial bytes; startup, newly attributed processes, and recovery establish a baseline instead. This is best-effort sampled accounting: connections that open and close entirely between samples, and final bytes after the last observation, cannot be recovered. UDP and Unix sockets remain connection-only because Linux does not expose equivalent per-socket lifetime byte counters. Network-namespace totals are never misreported as process traffic.

Energy remains an estimate. Linux powercap/RAPL package energy is attributed by observed CPU-time share and marked low confidence. Battery discharge is exposed only as system power context because it includes the display, radios, storage, and idle losses; it is no longer assigned to individual applications. `energy_source`, `energy_confidence`, and `attributed_fraction` describe every value.

Some kernels expose RAPL `energy_uj` counters as root-only. The unprivileged user daemon reports energy as unavailable rather than inventing a value. On NixOS, access can be explicitly granted to desktop users in the `video` group (this relaxes the kernel's energy-counter side-channel protection):

```nix
services.udev.extraRules = ''
  ACTION=="add|change", SUBSYSTEM=="powercap", TEST=="energy_uj", ATTR{enabled}="1", RUN+="${pkgs.coreutils}/bin/chgrp video /sys%p/energy_uj", RUN+="${pkgs.coreutils}/bin/chmod 0440 /sys%p/energy_uj"
'';
```

Apply the rule by rebooting or by retriggering the `powercap` subsystem after rebuilding. Power is otherwise available only while a battery reports an actual discharge rate; charging and AC-only measurements are not treated as system consumption.

Resource history is aligned to wall-clock buckets of one minute, or of 15 seconds while somebody watches, and retained for 24 hours in the daemon's database. Points are therefore at uneven distances; each has its `duration_ms`. [What a panel does to be counted as watching](docs/history-storage.md#what-a-panel-has-to-do-to-be-counted-as-watching). Points include averages, peaks, sample count, coverage, and mixed-source metadata. Each new point also includes per-metric `availability`: a capability is true only if it was available for every observed sample in that bucket. Unsupported or mixed-availability buckets render as gaps, while supported idle measurements remain zero. Older records without this metadata have unknown optional capabilities. A compact one-minute application-energy table in the same database is retained for seven days and powers `applications.energyOverview` without keeping a week of full resource samples. Expired partial buckets are finalized even after an application exits.

Unfinished buckets live in memory, and completed ones for five to six minutes while nobody watches. They commit incrementally in transactions; timestamp-indexed deletes enforce retention, cursor queries seek through the database, and summaries/energy totals aggregate in SQL. Shutdown commits partial buckets. Without the database nothing is recorded, and the history says so instead of looking empty. See [history storage](docs/history-storage.md) for durability and recovery details.

History is returned oldest-first. The answer has a `next_cursor`; pass it back to retrieve the next page or poll for points recorded after the last response.

Callers should also give `until_ms` to freeze a window during pagination.
Every page includes a `summary` for the **entire selected window**, even an empty
incremental page: window bounds, a revision, and per-metric availability, mean,
peak, observed milliseconds and temporal coverage. Means are weighted by observed
`duration_ms` (clipped at the window boundary), not by bucket count. Peaks retain
the maximum recorded inside participating buckets; a partial bucket cannot locate
a peak more precisely. Summaries include observations overlapping either window
boundary, even when a bucket ends after `until_ms`. Returned points and cursors
remain filtered by bucket-end timestamps; a summary-only overlapping bucket does
not advance the cursor. Missing measurements yield null statistics, not zero.
Legacy capability normalization happens in the daemon before points are returned.

For a sorted energy summary across applications, call `applications.energyOverview`. The response contains attributed mWh, relative shares, desktop names/icons, and source/confidence metadata. It includes only energy the sampler can attribute (currently RAPL CPU-time share).

Cursors belong to their target application. One of another application is refused as `Invalid`, and one that has expired with `NoHistory::CursorOver`. A cursor expires when its referenced bucket is pruned, even if that application has newer history; cursors referencing retained buckets remain valid. Finalized buckets are sorted and unique, including after restart or a backward wall-clock adjustment. If a restart merges new samples into a previously returned partial bucket, or clock rollback backfills older buckets, existing cursors explicitly become stale: restart pagination without a cursor to obtain the corrected history. Normal appends and restarts without rewrites preserve cursor validity while the referenced bucket remains retained.

The shared software catalog asks the update daemon at its socket for what is installed (`session::Software` of `api/update`), once a minute, and joins packages to desktop IDs by explicit mapping or exact Nix store ownership. It preserves active-profile and declared versions separately, keeps what was said last, marked as old, when that daemon cannot say it again, and publishes `applications.catalog.changed` independently of runtime sampling. Updates consumes this API rather than maintaining its own app identity list. Ownership, bounds and coordinated deployment are in `contracts/software-catalog.md` in the repository of the older QML shell, which is not part of this one.
