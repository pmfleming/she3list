# Update ownership/Turso migration evidence

## Stage 1 — public contract ownership

The read request DTOs and current-state DTOs now live in
shelllist-update-status::api. bar-daemon imports the state types without changing
their JSON representation. Ownership contracts cover the session/worker split,
read-only requests, provenance, retention, recovery and downgrade boundaries.

Validation: `cargo test -p shelllist-update-status --locked` passes all six tests;
`cargo check -p bar-daemon-core --locked` passes in the bar development environment.
The workspace build-input audit passes (Rust 1.95.0, 10 locked roots, 52 shared
dependencies). No storage migration, deployment or live service action occurred.

## Stage 2 — implementation ownership

Moved the history/search/catalog, overview, job reconciliation, bounded readers,
watchers, tray and notification policy into shelllist-update-session, including
their behavioral tests. bar-daemon temporarily embeds the new crate through a
transport/publication adapter. Notification policy tests use a recording delivery
port; native notification-engine persistence remains tested in bar-daemon.
Moved manual rebuild orchestration, reporting and their tests from the host into
this project; the host supplies paths through lib.mkRebuild. Shared framework
source is supplied to Nix packaging and the host follows its existing input.

Validation: session suite 57 passed, one pre-existing ignored subprocess helper;
real private-bus tray registration/activation/restart passes. Manual rebuild
report tests and shell/Nix parsing pass. bar-daemon-core compiles through the
adapter. Shared dependency audit passes with 53 dependencies. Existing session
separation tests passed all six cases before extraction. Full host rebuild
orchestration and package qualification remain stage 6 gates. No live effects.

## Stage 3 — session/worker separation

Added the user-only org.laufan.UpdateDaemon1 service and a bounded transport
client. It accepts read API methods and panel opening only, rejects unknown
effect commands, limits request bytes/concurrency/deadlines, and emits state
changes. Privileged worker entrypoints and their immutable configuration remain
separate. The new Nix session module is opt-in until consumer cutover. Existing
system/tool unit definitions and their shared service composition moved from the
host to update-daemon without changing schedules or execution semantics.

Validation: 60 session tests pass, one existing helper ignored, including a real
private D-Bus call/signal/service-loss test. Clippy with warnings denied passes;
new and changed Nix modules parse. The service was not started on the live bus.
