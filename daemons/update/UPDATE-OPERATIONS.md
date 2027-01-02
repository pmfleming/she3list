# Update operations

## Failed vendor builds

Build failures persist with the release/recipe/nixpkgs fingerprint (and Pi
extensions for Pi), error tail, derivation when available, and attempt timestamps.
Explicit builder failures without transport/resource symptoms are suppressed for
unchanged inputs. Unknown/transient failures back off from 30 minutes to one day.
Discovery continues; changed inputs are immediately eligible. Cancellation and
lock contention do not blacklist inputs. Other tools continue independently.

`sudo ai-tools retry TOOL` clears automatic suppression and tries again. It refuses
a rollback hold; use `resume` explicitly first. `check` preserves unresolved build
failure status. Stderr remains in the journal and its bounded tail is saved in
status. Old status records without failure metadata remain readable.

## Baseline diagnostics

`source preflight` includes a prediction for configuration eligibility. Dirty
sibling worktrees remain supported. Captured manifests include optional per-file
identities for path-specific refusal reasons; old v1 manifests still verify.
`source prepare` also returns `sourceManifest` for display-only deployed-source
comparisons. These records never authorize a deployment.

## Source-owner inspection

Privileged committed-source capture re-enters the installed worker once as the
configured source owner (`source archive ROOT DEST`). All Git object reads happen
inside that unprivileged process, rather than opening a PAM session per blob.
The parent validates and copies the export into a root-private directory and
checks source/lock hashes before using it. Other transaction-boundary inspections
remain separate so a long build never reuses stale verification. Git hardening,
symlink validation, cancellation and the shared deployment lock are unchanged.

## Durable desktop history and notification ownership

Each finite worker job keeps a display record in the ledger (`updates-turso-v1.db`)
as well as the latest per-lane status. Rapid runs have distinct IDs.
Terminal records capture bounded tool diagnostics and before/after versions;
`changed` describes this run, not a tool's retained activation phase. History
retention is 90 days / 1,000 completed or abandoned runs, pruned on terminal
publication; live jobs are never pruned. Quiet runs keep only the newest 96 within 7 days, so they cannot evict meaningful
runs: routine checks (clean, scheduled, no-change `current`/`skipped` runs; the
newest per lane is always kept) and the middle of a streak of identical problems
for one lane and operation (same outcome, first error line and failed-component
incidents; the streak keeps its first and latest occurrence). The session
daemon applies the same `retain` plan to what it shows. History publication errors are logged
separately and do not replay or relabel an already verified deployment.

The package argument `notificationOwner` defaults to `"desktop"` for coordinated
Shelllist Updates deployments. The embedded config's `notification_owner` is
written into each run. `desktop` disables the old worker AI-tool notify-send path;
the update daemon reads the ledger and asks bar to show meaningful success and failure.
For a staged migration or rollback explicitly select `notificationOwner =
"legacy"`. Old configs without the field remain legacy. Never switch ownership by
probing whether a desktop happens to be running. Deploy the matching desktop
backend before changing an installed worker to desktop ownership.

The ledger is display-only. It cannot authorize staging/activation, restore an
approval, bypass a rollback hold or change deployment locking. Manual rebuilds
outside the worker have no invented ledger entries. The desktop reads a
bounded projection with `session::Overview` at the update daemon's socket; `update-worker
status` prints the full diagnostics of the baseline and the generations.

## Read-only overview and alerts

`update-worker status` prints rebuild history, active/booted/
profile systems, queued versus checked versus boot-staged updates, baseline
validity/age, every tool, job outcomes, and systemd's actual next timer times.
It needs no sudo and never repairs, approves or stages anything. Missing or
invalid data is explicit; old approvals have unknown age. A differing profile
alone is not proof of completed boot staging, especially during a transaction.
Run identity includes boot ID and process start time so PID reuse cannot hide an
abandoned rebuild/worker. Rebuild history respects the user's XDG_STATE_HOME.
Human output uses UTC dates with relative times, indented tool diagnostics and
compact job summaries. Repeated job errors refer back to the tool details. Programs of
ours do not read this text: they ask for `reader::Report`, which has the complete
diagnostics and numeric timestamps. The system
report has `last_successful_check` from the successful delayed-check marker and
`staged_since` from matching staging approval evidence; neither is inferred from
a historical run. Missing timestamps are absent. Reports have a
three-second overall deadline, cancelling their owned subprocess groups before
the three and a half seconds that the session waits. The shared history decoder bounds
component fields and rejects control characters in incident identifiers; those
identifiers are display/recovery metadata, never execution authority.

In legacy-owner mode, notifications are deduplicated by unresolved per-tool incident and bounded by
`notify_interval` (six hours in the host package). Non-build keys use the first
error line, never the changing diagnostic body. Recovery clears an incident; a
new failed fingerprint or recurrence can alert once the minimum interval passes.
This also delays alerts for a different tool during that interval; status and the
bar remain immediate. Throttling, a missing desktop bus or delivery failure never
acknowledges a pending alert. Per-tool failures remain visible during skipped builds.

Validation: workspace/all-target Rust suite, fingerprint/backoff unit test,
end-to-end suppression/recipe/retry/hold test, and clippy with warnings denied.
