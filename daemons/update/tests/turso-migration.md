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

## Stage 4 — observation storage

Added shelllist-update-store with the pinned embedded Turso engine. System history
and current jobs publish together; release observations use source keys; manual
completed reports and session delivery bookkeeping have separate user stores.
The migration retains JSON compatibility exports and provides an explicit
root-only export-state command with writer/recovery exclusion. Safety state
(including vendor failure/hold/profile state) keeps its existing recovery owner
and format. See contracts/storage.md for the authority and downgrade rules.

Eight real database tests cover read-only committed WAL under non-writable paths,
no-create reads, schema/link rejection, idempotent import, transaction failure,
database-full rollback, process death without destructors, concurrent subprocess
writers and live-run retention. The complete Rust workspace passes, including
71 native worker tests and the existing ignored opt-in Nix fixture. Manual
report import preserves outcomes and private log identity without the JSON ledger.
Clippy with warnings denied, producer-to-reader tests, bar compilation, report
tests and the shared dependency audit pass. Turso requires the worker's ICU
family to align with 2.4 and exact rand/rustix transitive lock exceptions;
original worker HTTP dependency resolutions otherwise remain preserved.

## Stage 5 — consumer cutover

bar-daemon now forwards every update request to the session owner and mirrors its
bounded state signals. It marks the view unavailable on owner loss and reconnects;
it no longer opens update files or embeds update monitoring. The host enables
the matched session package with immutable worker and per-user frontend paths.
Application inventory/provider metadata, deployment locking, rollback and
generation retention implementations/tests now belong to update-daemon; machine
choices remain host policy. Rebuild restarts include the separated session owners.

Validation: private D-Bus snapshot/signal/owner-loss tests, all six bar session
separation tests, the session suite and both projects' Clippy checks pass. The
actual Qt update-panel suite passes 49 tests. A sandboxed Nix package build passes
the entire Rust workspace and moved rebuild-report, rebuild-source identity,
deployment-lock and generation-pruning tests, and installs update-daemon,
update-ledger and update-worker together. Build-input alignment passes. No live
deployment, service restart or update operation was performed.
