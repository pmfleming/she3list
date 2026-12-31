# Test reduction review

Baseline: `fd4fcbb` (before any test edits). Production code, dependencies, test
runners, discovery rules and packaging checks are unchanged.

## Counts and target

| Discoverable test entries | Before | After | Removed |
| --- | ---: | ---: | ---: |
| Rust libtest (including the existing opt-in test) | 89 | 76 | 13 |
| Python unittest | 78 | 36 | 42 |
| **Registered total** | **167** | **112** | **55** |
| **Default runnable total** | **166** | **111** | **55** |

The nearest integer to `167 × 0.67 = 111.89` is **112** (32.93% fewer registered
entries). Excluding the unchanged opt-in test, `166 × 0.67 = 111.22` rounds to
**111** (33.13% fewer default tests). Both interpretations reach their rounded
67% target. The reduction is across the codebase, not separately per language.

Counts use Cargo `--list` and unittest discovery, as at baseline. Input-matrix
rows/subtests are not separate registered entries. No tests were hidden behind
new ignores, filters, decorators, renamed helper functions or discovery changes.
The standalone Rust effects example has no tests; the separate Nix launcher
check derivation and externally owned host/vendor checks remain unchanged.

## Removal and consolidation decisions

| Area | Before → after | Decision / retained owner |
| --- | ---: | --- |
| Manifest | 8 → 6 | Remove the old Python-authored capture interoperability scenario and its unused manifest fixture. Keep durable byte/hash oracles and native capture/verify races. Put invalid-number cases beside valid encoding oracles. |
| Public readiness | 6 → 5 | Remove migration-specific missing-projection setup and legacy mirror-file assertions. Keep current DTO/publication contracts. Dirty-baseline invalidation remains in the display-not-authority test. |
| System | 16 → 13 | Saved-system mismatch joins the verification rejection matrix; helper mutation joins discovery failure cases; manual candidate retention/reuse is covered by the public candidate lifecycle. |
| Transaction | 8 → 7 | Remove direct publication-versus-HEAD duplication: post-boot recovery still verifies the captured revision, and the all-phase preimage matrix remains. All staging guard, retry, cancellation and unrelated-edit cases stay. |
| Vendor | 24 → 20 | Remove a repeated Antigravity lifecycle (generic all-provider activation, failure isolation and shared rollback cover it), sparse optional-field serialization assertions, and rollback-as-toggle requirements. Bootstrap fallback and mandatory tool identity remain asserted in lifecycle/corrupt-state tests. Targeted versus aggregate outcomes join check-only/freshness coverage. |
| Process | 6 → 5 | Before-spawn cancellation joins the existing running-cancellation/abandonment matrix; normal exit, deadline/grace, output bounds and environment isolation stay independent. |
| Worker | 8 → 7 | Replace private serde-field enumeration with focused unsafe-config probes in runtime validation. Keep positive/negative CLI parsing, immutable config/root boundaries, family/deployment/state contention and publication failures. |
| Cache scheduler | 26 → 12 | Consolidate configuration/root rejection, disabled operation, discovery/deduplication and partial-failure workflows. Retire exact mock-only ecosystem/shared argument-forwarding assertions; exercise configured retention and shared budgets through real cleanup behavior instead. Keep dry-run/source preservation, linked worktrees, bare repositories and partial discovery errors. |
| Cargo caches | 24 → 11 | Share budget/priority, profile/inode, dry-run/hardlink, source-protection and filesystem-boundary fixtures. Drop exact Git argument construction and a standalone glob-exclusion helper detail; keep actual Git/CLI integration, lock contention, review/source protection and dry-run non-mutation. |
| Ecosystem/shared caches | 28 → 13 | Consolidate repeated eligibility, activity timing, build-system and shared allowlist scenarios. Test flock, POSIX locks and inode retention as one blocked→unlocked lifecycle. Keep RQLens bundled-source protection and fail-closed inventory/process inspection. |

The two HTTP tests, four source tests, four state tests, two DTO tests and real-Nix
graph regression remain separate and intact. Provider-specific metadata and
integrity rejection matrices remain; only their duplicated generic lifecycle was
removed. Version parsing still tests overflow in every component and numeric
ordering, but no longer freezes leading-zero acceptance or maximum-integer
ordering as future requirements.

Consolidations are input matrices or common observable lifecycles, not wrappers
calling the old test functions. Some assertions were deliberately retired; a lower
entry count does not imply that every former edge assertion remains. The goal is
essential behavior and failure coverage, not preservation of implementation layout
or full backwards-compatibility testing.

## Coverage and validation evidence

Before/after runs use the same unchanged production source and toolchain. Rust
coverage covers `src/` and workspace-crate `src/` (including the unchanged in-source
DTO tests); Python tracing covers the three production cache scripts.

| Observed execution | Before | After |
| --- | ---: | ---: |
| Rust covered source lines | 2,562 / 2,757 (92.93%) | 2,563 / 2,757 (92.96%) |
| Rust covered regions | 4,209 / 4,947 (85.08%) | 4,213 / 4,947 (85.16%) |
| Rust covered functions | 340 / 355 (95.77%) | 340 / 355 (95.77%) |
| Python executed production lines | 369 | 369 |

All baseline-hit Rust source coverage points and Python line sets remain hit.
The audit restored the missing-output-directory case, positive CLI parsing and
per-component overflow failures inside retained tests rather than adding entries.
Coverage is supporting evidence, not proof of equivalent assertions or all paths.
Child-process execution is not included in these coverage totals; its behavior is
still checked by the subprocess, cancellation and CLI tests. The Rust standalone
fixture was built without coverage instrumentation to avoid LLVM runtime variables
violating the tested environment allowlist; both runs used the same procedure.
With cargo-llvm-cov and matching LLVM tools available, in each isolated snapshot:

```sh
export CARGO_TARGET_DIR=/tmp/worker-coverage
cargo llvm-cov clean --workspace
cargo build --locked --example test-effects --target-dir "$CARGO_TARGET_DIR/llvm-cov-target"
cargo llvm-cov --no-rustc-wrapper --no-clean --workspace --all-targets --locked \
  --json --output-path /tmp/worker-coverage.json
```

The explicit no-wrapper mode makes Cargo fingerprint the instrumentation flags,
preventing reuse of the fixture build's uninstrumented library artifacts. Source
coverage was compared using cargo-llvm-cov 0.8.5, Rust 1.95.0 and LLVM 21.1.8.

Six temporary in-memory Python mutations were detected by assertions in the new
suite: disabled root rejection, target boundary, age gate, late-activity recheck,
POSIX locking and shared-checkout protection. These are safety smoke checks, not
an exhaustive mutation score. No production files were modified for them.

Passed: all 111 default tests, the opt-in real-Nix graph test, doctests, locked
workspace/all-target Clippy with warnings denied, formatting, and the three Python
files under isolated (`-I`) execution. No live update, activation or cache pruning
was run. Nix sandbox/host integration were not rerun.

Ephemeral evidence: `/tmp/update-worker-test-reduction/`, including baseline and
edited snapshots, discovered test lists, verification logs, LLVM JSON reports,
Python trace line sets, mutation results and comparison data. Current coverage
ownership and reproduction commands are in [TESTING.md](TESTING.md).
