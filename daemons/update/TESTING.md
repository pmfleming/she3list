# Rust test consolidation

## Scope and count

The baseline is the working tree at the start of this migration, **including the
previously added symlink integration regression**, not the previous Git commit.
Only tests owned by `update-daemon` are counted. The host and `daemon-framework`
are separate repositories; their tests are not modified or counted here.

| Baseline runner | Count |
| --- | ---: |
| Rust `#[test]` / `#[tokio::test]` functions (8 library + 33 integration) | 41 |
| Python unittest methods (25 AI + 10 worker) | 35 |
| Shell state-machine suite entry point | 1 |
| **Total** | **77** |

The shell script had one executable suite entry point, not individually registered
test functions. Assertions, table rows, setup functions, fixture executables and
Nix wrappers are not separate tests. The same counting convention is used after
migration. The migration had no ignored tests or legacy runners hidden behind
Rust wrappers; a later explicit opt-in real-Nix regression is documented below.

Requested retention: `77 × 0.67 = 51.59`; nearest whole-test target: **52**.
Actual retention is **67.53%** (25 fewer tests, **32.47%** reduction). An exact 33%
reduction is impossible for this integer baseline. This is a migration accounting
record, not a permanent quota that should constrain future regression coverage.

## Original migration suite (52 tests)

All cases run through one integration target, `tests/native.rs`. Shared fixtures
are compiled once, without a blanket `allow(dead_code)`.

| Module under `tests/cases/` | Tests | Essential contracts |
| --- | ---: | --- |
| `ai.rs` | 8 | Committed sources, stable profile roots, cache selection, receipts, build gating, metadata failure, staleness, interrupted updates |
| `process.rs` | 6 | Exit/output handling, output bounds, clean environment, descendant cleanup on completion/cancellation/future abandonment, graceful deadline cleanup, pre-spawn cancellation |
| `source.rs` | 4 | Git failure propagation, fsmonitor prevention, unsafe Git trees/submodules, regular live-lock requirements |
| `state.rs` | 4 | Atomic replacement and failure cleanup, lock inode trust/exclusion, state-directory trust, public status schema |
| `system.rs` | 16 | Quarantine, next-boot staging, symlinks/helper integrity, approval, source/lock checks, candidate verification/races, manual readiness, catch-up, committed cleanup |
| `transaction.rs` | 6 | Captured identity, complete preimages across crash phases, rollback retry, journal validation, unrelated live edits, cancellation-safe cleanup |
| `worker.rs` | 8 | CLI/configuration boundaries, runtime probe, family/deployment locks, status-write failure, failed-job status, distinct AI lanes |
| **Total** | **52** | |

List the actual registered tests (no Python/shell test runner needed):

```sh
cargo test --locked -- --list
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```

## Subsequent AI local-source regressions

The current suite has **53 default tests and one ignored, opt-in test**. Added
coverage checks that local snapshot changes invalidate AI receipts without a
configuration commit, persistent locks exclude local pins, and untrusted helper
root changes stop before builds. Existing boundary matrices also cover preparation
and pruning failures, legacy receipts, and mismatched resolved-lock hashes.

`tests/cases/ai_graph.rs` uses **real Nix and the production local-build helper**.
It first reproduces the relative sibling failure with an obsolete pinned consumer
and a removed root `follows` override. It then verifies that AI updates resolve the
current dirty dependency graph, leave the live lock untouched, persist only remote
pins, rebuild on a tracked sibling edit, and reuse unchanged snapshots. The outputs
are already-realised fixture source paths, not compiled packages. No host updates,
network access, root privileges, or service activation are needed. Nix store access
is required, so this is intentionally separate from sandboxed package checks:

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/local-build.py \
  cargo test --locked ai_updates_resolve_changed_local_graphs_with_real_nix -- --ignored
```

## What was retained, combined, and retired

- The Python AI implementation and its 25 tests are gone. Source selection,
  profile/receipt publication, cache projection (including renamed, aliased,
  shared and corrupt nodes), stage cleanup, failure gating, timestamp boundaries
  and notification throttling now exercise the real Rust implementation. Repeated
  extension/profile/update failure tests form one boundary matrix; repeated cache
  and staleness cases form contract-focused matrices, not legacy-test wrappers.
- The Python worker implementation and its 10 tests are gone. CLI validation,
  atomic status, interruption, environment isolation, contention/approval exit
  codes and AI lane behavior now run against native Rust orchestration. The old
  progress-pipe protocol, helper-FD allocation, exact phase callback sequences,
  and legacy bar-signalling source-text checks are deliberately not preserved.
- The shell suite is gone. Non-overlapping contracts were ported: delayed pins
  stay frozen while the managed input advances after quarantine; verification
  must be followed by a fresh baseline check; committing an already approved lock
  may advance the revision; manual checks do not stage a boot; catch-up handles
  missing/recent/expired/future timestamps; rollback restores approval metadata.
- Overlapping native unit/integration tests were folded into behavior suites.
  Low-level path predicate examples are replaced by real malicious-tree tests.
  The GC-root workspace lifetime assertion lives with the symlink integration
  rather than a separate test prescribing an exact workspace count. Legacy
  journal-format compatibility and absence of legacy UI signals are not separate
  test objectives. The production migration guards remain unchanged.
- Crash recovery is strengthened rather than inferred from the old shell oracle:
  full/absent/mixed metadata preimages are restored at every uncommitted phase;
  failed rollback retains its journal; committed recovery only repeats cleanup;
  cancellation cannot disable the cleanup runner.
- Repeated historical runtime/config checks are replaced by native checks. The
  packaged worker's runtime probe is invoked with an empty environment in the
  Rust suite. Package passthru checks reuse the tested package derivation.

## Test isolation and external dependencies

`tests/support/effects.rs` is a Cargo example target compiled alongside tests. It
provides Rust subprocess doubles for Nix, profiles, helpers, Git hooks and process
supervision scenarios. `cargo test` (including a name filter) builds it automatically.
For an explicit `--test native` or `--all-targets` selection on a clean tree, first
run `cargo build --locked --example test-effects` with the same profile and target.
Commands are selected by per-fixture sidecar metadata, not
caller environment. Unexpected operations fail closed; fake Nix never forwards
to the real executable. Fixtures use temporary directories and real local Git.
No root, network, real Nix build, reboot, or service activation is needed for
these default fixtures. The opt-in local-graph regression explicitly bypasses
all subprocess doubles; see above.

`src/worker.rs` contains the orchestration previously in `main.rs`, allowing these
contracts to be tested without adding a production configuration override or
weakening the CLI's root guard. The example is not installed. Tests that signal
jobs signal an isolated Rust fixture process, not the test runner or host service.

The shared source-preparation helper is an **external production dependency**, not
a Python test implementation. Nix builds set `UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER`
so the symlink regression executes that real helper, with Rust Nix doubles. Local
standalone tests use the Rust helper double unless the same variable is supplied:

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/local-build.py \
  cargo test --locked delayed_update_preserves_committed_symlinks
```

The historical shell engine at `helpers/delayed-nixos-update.sh` remains solely
because external host repositories still source that path. No test in this
repository runs it; it is not installed. Migrating those consumers is a separate
cross-repository change, not a reason to keep a duplicate test suite here.
