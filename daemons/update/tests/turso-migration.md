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

Validation: session suite 57 passed, one pre-existing ignored performance probe;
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

Validation: 60 session tests pass, one existing performance probe ignored, including a real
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

## Stage 6 — migration qualification

The private-bus test now publishes through the real worker, removes the JSON
history/job projections, replaces the service owner and reads the completed run
from Turso. Manual database/WAL writes invalidate the watcher; report replay
retries failed imports without duplicating records or changing deployment outcomes.
The storage boundary preserves orphaned sidecars and refuses to create a new
database over them. Downgrade export covers both legacy namespaces and migrated
observations, rejects active writers/pending recovery, and never lets stale JSON
override a migrated release cache. These regression tests pass.

Qualification uses a native local-build snapshot of the eleven-repository host
graph. The complete host flake evaluates with `nix flake check --no-build`; the
Nix quality, application inventory, daemon ownership, generation retention,
rebuild source identity and deployment lock checks pass. The packaged worker and
manual rebuild wrapper build successfully. The worker package runs the entire
Rust workspace plus the moved script suites inside the Nix sandbox. Workspace
Clippy passes with warnings denied. bar-daemon-core passes 274 tests (four
pre-existing opt-in probes/helper entries ignored); the actual Qt update-panel
suite passes 49 tests. Host assertions bind the session executable and its status
worker to the same package. No actual Qt interaction behavior was changed.

The migration is an implementation/configuration change, not a live activation.
Deploy the matched host generation through its normal checked rebuild. The
session service then owns monitoring, reads and desktop delivery; the next
producer publication imports legacy observations transactionally. Existing
journals, approval, hold and profile evidence keep their existing authority.
For rollback, use the stopped-writer/export procedure in contracts/storage.md.
