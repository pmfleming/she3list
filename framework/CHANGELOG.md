# Changelog

## Unreleased

- Let 512 callers onto the binary socket instead of 16, and warn in the journal each time
  their number rises to 64 (`FrameLimits::connections`, `FrameLimits::many_connections`).

- Bound what all callers of a binary socket have together: 1024 watches
  (`FrameLimits::all_watches`), 256 MiB of states and events that are not written
  (`FrameLimits::all_unsent_bytes`), of which one caller may have 128 MiB
  (`FrameLimits::unsent_bytes`), 192 MiB of requests (`FrameLimits::all_request_bytes`) and 192 MiB
  of answers (`FrameLimits::all_answer_bytes`). The sum for 512 connections is in
  `contracts/socket-connection.md`. The journal has a warning each time one of them is used up.

- Cut off a caller of a binary socket that has not caught up after 30 seconds
  (`FrameLimits::behind`), or whose request is not whole 30 seconds after its header
  (`FrameLimits::request`).

- Do not serve a daemon whose tables declare more than half of what there is for a state, a
  request or an answer: `FrameListener::serve` and `serve_connection` give an error at
  once. A program of one connection has all limits of a daemon, each process for itself.

- Tell systemd after a healthy minute that the next failure counts as the first:
  `Shutdown::wait` sends `RESTART_RESET=1` once a listener of the framework has taken
  connections for a minute. The unit needs `NotifyAccess=main`, and the first call in `main`
  is `take_notify_socket`, in a plain `fn main` before the runtime. It takes `NOTIFY_SOCKET`
  out of the environment, so that no program a daemon starts can speak to systemd in its
  name. `notify_socket` gives the address to a daemon that goes on as another program.

- `Shutdown::wait` no longer says that the start is over, because a daemon may wait from its
  first moment. The limit of ten seconds on a start that was asked to stop ends when the daemon
  has heard of the stop or answers on its socket.

- Serve the tables of an api with `serve_tables!`, and give `States` for a stream: a daemon
  writes nothing between its `Handler`s and the listener. A stream of a declaration names its
  `handler:` as a method does. `app` is the first daemon on the binary socket, and
  `docs/move-to-the-socket.md` says how to move the next.

- Refuse with types out of code that speaks `anyhow`: `refuse`, `say` and `refusal`. A change
  that the database does not confirm is `Unknown::Unconfirmed`.

- Serve an api on the binary socket with `frames::FrameListener`, and call it from a command
  line with `BlockingCaller`. A daemon has this door or the one for lines of JSON, at the
  same path. `tests/sample_daemon.rs` of `shelllist-daemon-tokio` is a whole daemon to copy.

- Declare an api for the binary socket with `declare_api!` and `on: socket;`: numbers,
  limits, types all the way and the tests that each type crosses the socket. The opening
  comes from `socket::build_script` and `on_socket!`; `sample-api` shows all of it. The form
  for lines of JSON stays as it is.

- Move Shelllist's fuzzy matcher into the shared `shelllist-search` library.
  Preserve scoring, Unicode normalization and prepared-catalog reuse; bar-daemon
  now owns runtime ranking instead of a frontend-spawned JSONL worker.

- Parse valid Hyprland prerelease/build suffixes without dropping the numeric
  minimum, malformed-version checks or runtime API validation.

- Keep the special-workspace toggle helper and its API check in private
  acceptance; unused test APIs no longer gate production mutations.

- Preserve numberless named workspace identities in events, workspace/monitor
  reads and literal destination selectors. Capture real private 0.57.1 named
  JSON/events and verify numbered pin guards still reject named destinations.

- Document the complete Hyprland IPC contract and add opt-in Nix-wired private
  acceptance. Compile every Lua builder without effects, construct dispatchers
  without dispatch, and exercise live pinned replacement/state/prefix guards
  and special-workspace event decoding. Remove unused `guarded_close`.

- Make the shared connect/exchange deadline configurable and back off reconnects
  from one to eight seconds, resetting after a healthy stream. Add prefix-scoped
  reference release for bar journal recovery after pin-before-admission crashes.

- Share window/workspace display fields and a single-turn status batch across
  app/bar and portal consumers. Preserve optional special-workspace identity,
  required snapshot identity, default unfocused rank, per-window address
  filtering and explicit absence of an active window.

- Use typed Lua builders and one checked execution path for all Rust compositor
  mutations. Require Lua configuration, Hyprland 0.57.1 and the builder API set;
  cache only successful checks for the exact client session. Remove legacy
  command retries from consumers and Lua/legacy branches from Shelllist.

- Replace raw Hyprland event strings with typed, exact-name notifications and
  explicit loss delivery. Custom clients keep their session identity; diagnostic
  discovery never rebinds reads or commands. App/bar daemons drain normal
  shutdown and return an error when their configured compositor is replaced.

- Add downcastable IPC delivery errors, exact single-command acknowledgements,
  validated window addresses and client-owned event watching. Connection and
  exchange share one deadline; configured signatures never redirect requests.

- Record the successfully deployed Hyprland 0.57.1 upgrade after the Mesa/libc
  repair, and validate snapshot/work-area decoding against a redacted capture
  of the actual upgraded desktop. Physical recovery validation remains pending.

- Validate the coordinated Phase 1S upgrade preparation against Hyprland 0.57.1
  and Quickshell 0.3.2 on the approved Qt. Record local commits, checks, display
  stack versions and deployment blockers; activation waits for user approval.

- Accept Hyprland 0.57 special workspaces without numeric IDs, preserving their
  names/addresses and resolving geometry by identity without treating absence as
  workspace zero. Decode bounded IPC text lossily while retaining JSON errors;
  reject monitor identifiers containing batch delimiters before pinning windows.
  Captured 0.56.2/0.57.1 fixtures and nested acceptance evidence cover the upgrade.

- Include current and initial application classes in workspace window snapshots
  for presentation; missing class fields remain compatible with older snapshots.

- Add guarded local workspace selection with optional focused-window movement;
  recheck destination existence and focus context atomically before dispatch.

- Add guarded observation and replacement of pinned Hyprland windows, distinguishing address reuse and preserving focus. Destination ownership, process provenance, and handoff deadlines remain daemon policy.

- Add `shelllist-hyprland::monitor` for typed, syntax-validated Lua monitor commands. Explicit enable/disable and mirror-reset semantics are shared by bar-daemon's manual layout and automatic docking paths; policy, persistence, safety checks and observed confirmation remain daemon-owned.

- Replace the Python local-build utility and its tests with the `shelllist-local-build` Rust workspace crate. The native CLI preserves source-policy and JSON/command contracts, with 21 Rust regression tests (including all 13 former Python scenarios). Use `tools/local-build` or the rebuilt installed `local-build`; the checkout launcher requires Cargo, while the packaged binary only needs Git/Nix. Nix checks, CI, and active sibling entrypoints now use the native tool.

- Share operation/subscription response correlation through `CorrelationPolicy::operation_id`, and add `OwnedOperations::drain` for clone-free bulk claims.
- Remove unused legacy `OwnedTaskRegistry::cancel_all`/`cancel_owner` and `wait_for_owner_loss`/`wait_for_owner_name_loss` APIs after auditing all local consumers. Use managed owner lifetimes, `cancel_owned`, `shutdown`, or an explicit connection-scoped `OwnerLossMonitor::wait`. This is a source API removal; deployed D-Bus/JSONL contracts are unchanged.

- Consolidated `shelllist-hyprland` into a separate workspace crate, preserving its API and tests. App/bar daemons share it through the framework; no standalone checkout or vendored copy is needed.

- Reused established fuzzy matching and edit-distance implementations in the search service.
- Reduced JSONL and output actor branching while preserving ordered output behavior.
- Consolidated related core identity and envelope modules to improve locality.
- Removed output cloning, repeated D-Bus watch logic, wildcard imports, and test panic paths.
- Added a reproducible Rust Quality Lens configuration.

## 0.1.0

- Added the `shelllist-daemon-core` runtime-independent crate.
- Added the `shelllist-daemon-tokio` D-Bus, JSONL, ownership, shutdown, and subscription crate.
- Moved `shelllist-search` into the workspace without changing its binary or JSONL contract.
- Added versioned API/event envelope builders, protocol fixture helpers, monotonic IDs, and secure atomic JSON state helpers.
- Added a shared ordered JSONL client runner with configurable correlation, cancellation, and call-failure policies.

- Add optional typed monitor attributes (explicit VRR, bit depth, color preset,
  SDR brightness/saturation) through `monitor::command_with_advanced`. Existing
  `command` output is unchanged. Validation bounds numeric inputs and rejects
  arbitrary color strings; callers retain capability checks and observed-state
  confirmation/rollback ownership.
