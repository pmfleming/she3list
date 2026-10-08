# Rust migration checkpoints

Local commits only; no GitHub push, service activation or live update jobs.

1. `8981c83` — Rust durable writes/locks, strict jobs/status and process-group
   supervision. Six initial native regression tests.
2. `fa94778` — Native AI updates and unprivileged validated Git snapshots.
   Safe staging, stable GC roots, durable profile receipts and notifications.
3. `293f73b` — Native system effects and write-ahead transactions, including
   verified-revision publication, full approval preimages and fail-closed source
   checks. Native CLI implemented; old packaging still active at this checkpoint.
4. Packaging/parity — Switch Nix packaging to the native binary, preserve the
   approval alias and cross-repository historical tests, expand native regression
   coverage and document the migration boundary. Validation: 40 native tests,
   35 historical Python tests, shell state-machine regressions, Nix package/check
   builds, Clippy with warnings denied, and Rust/Nix formatting. See README for
   activation steps; none have been performed.
5. Test consolidation — Retire the Python implementations and shell suite; keep
   52 Rust tests from the 77-test working-tree baseline (nearest integer to 67%).
   Rust subprocess fixtures replace embedded Python/Bash doubles. Native worker
   orchestration is shared with the CLI without adding configuration overrides.
   See `TESTING.md` for the count, retained contracts and intentionally retired
   tests. External host consumers of the historical shell engine are unchanged.

Review findings addressed in native code:
- Root Git execution: source reads/helpers run as the configured user; executable
  Git features are disabled for native reads.
- Archive symlink overwrite: no tar extraction; paths/links validated, staged lock
  files atomically replaced instead of followed.
- Orphaned descendants: process groups cleaned even after leader exit.
- Approval races: transaction uses the verified revision, never a new HEAD.
- Incomplete rollback: original approval metadata (including absent values) is
  journaled and restored.
- Failed Git status treated as clean: errors propagate; native file comparison
  also catches edits hidden by index flags.

Additional protections include durable committed/cleanup separation, explicit
legacy-transaction refusal, retained local-source GC roots, clock-rollback catchup
and refusal to overwrite unrelated live-lock edits during recovery.

The 0.2 checkpoints above intentionally left the host's rebuild-manifest helper
external. Version 0.3 supersedes that boundary:

6. Host-helper integration — Native v1-compatible manifest capture/verification,
   independent vendor release discovery/profiles, shared process/state primitives,
   native `ai-tools` and host test-driver integration. The former host Python
   implementations and the obsolete host-flake Rust AI engine are removed.
   `local-build` remains external and owns graph discovery/snapshotting. See
   `HOST-HELPERS.md` and the current `TESTING.md` for evidence and limitations.
   Real vendor tests used temporary profiles only, never live services.

Local deployment code remains trusted; this worker is not a sandbox for malicious
NixOS/project definitions. The shell helper is still retained for the separate
`nixos-capture` consumer, but the current host no longer uses it as a test oracle.
