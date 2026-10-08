# Rust quality review

Historical 0.2 refactor measurements. See [QUALITY-REVIEW.md](QUALITY-REVIEW.md)
for the current post-migration review, and [HOST-HELPERS.md](HOST-HELPERS.md) for
native host-helper/vendor migration measurements with a different scope.

## Baseline and method

Baseline: the working tree **after** the 52-test Rust migration, not Git HEAD.
The migration's Python/shell deletions are not counted as gains from this review.
Measurements used local `../rust-quality-lens/target/debug/rqlens`, revision
`d23a6e72ed4520f192f9c14edb3de0401e0311d0`, and Rust/Cargo 1.95.0.
Configuration is in `rqlens.toml`.

Local, ignored evidence lives in `target/rqlens/before/` and
`target/rqlens/current/`; the original source snapshot is in
`target/refactor-before/`. These directories are not release artifacts.

## Results

Production complexity totals sum function records under `src/`; module means
use the twelve production modules, including the entry points. Lower complexity,
duplication and LOC are better; higher locality/leverage scores are better.

| Measurement | Before | After |
| --- | ---: | ---: |
| Production cognitive complexity, sum | 232 | 138 |
| Production cognitive complexity, maximum | 23 | 11 |
| Production cyclomatic complexity, sum | 624 | 552 |
| Production cyclomatic complexity, maximum | 31 | 27 |
| Production hotspot score, sum | 2,976.02 | 2,094.21 |
| Production hotspot score, maximum | 210.45 | 140.50 |
| All-function cognitive complexity, sum | 385 | 267 |
| All-function cyclomatic complexity, sum | 904 | 854 |
| All-function hotspot score, maximum | 293.10 | 167.83 |
| Token clone groups / duplicated lines | 9 / 85 | 1 / 12 |
| Production locality, mean / minimum | 99.00 / 91.00 | 99.75 / 97.00 |
| Production leverage, minimum | 46.50 | 52.50 |
| Shared test fixture leverage | 62.00 | 80.00 |
| Production leverage, mean | 68.08 | 67.88 |
| Rust lines, `src/` | 2,078 | 2,023 |
| Rust lines, `src/` + `tests/` + `build.rs` | 4,011 | 3,990 |
| Build-script unwrap/expect findings | 3 | 0 |
| Escape-hatch findings | 0 | 0 |
| Registered tests | 52 | 52 |

LOC counts physical lines, including comments/blanks. The reduction is modest:
55 production lines and 21 Rust lines overall. Production function count grows
from 91 to 113: smaller cohesive functions, not just fewer lines, were the goal.
Hotspot scores are a structural proxy for reading/maintenance effort, **not**
measured developer hours or a calibrated effort estimate.

Leverage is mixed, not a universal gain. `system` improves 46.5 → 52.5 and
`worker` 55 → 58, while `source` falls 69 → 61 and `ai` 58 → 55.5. Moving generic
hashing out of source handling and removing system-to-AI utility dependencies
reduces their inbound reuse counts; private tree traversal adds a source
dependency. Those boundaries were retained rather than restoring inappropriate
coupling to improve the mean. The remaining clone is a short test-only profile
symlink replacement in two distinct failure scenarios.

## Changes and preserved contracts

- `Source`/`Stage` own snapshot preparation, lock projection, helper workspaces
  and identity. Private `tree.rs` shares non-following traversal for validation,
  copying, fingerprinting and live comparison. The old `graph.rs` is removed.
- `fs.rs` owns bounded regular-file reads, hashing and JSON persistence; job
  timestamps/collision policy stay with jobs. System operations own deployment
  and state locks; approval still avoids reacquiring the caller's deployment lock.
- Command output and exit handling are scoped futures with RAII process-group
  cleanup. Worker signal/deadline handling likewise has no detached listener.
  Cancellation still grants TERM grace before killing descendants; rollback uses
  an independent bounded cleanup runner.
- Borrowed command arguments avoid intermediate `OsString` copies. Runner clones
  share their immutable PATH. Unneeded `Clone` derives are removed, status labels
  borrow static strings, and AI receipts use a typed record.
- One integration harness compiles shared fixtures once, removing the blanket
  `allow(dead_code)`. Effect dispatch is split by responsibility with typed
  sidecar metadata. There are no new lint suppressions or unsafe blocks.
- Durable approval, queue, ready, journal and status formats remain compatible.
  An independently fixed fingerprint assertion guards the historical sorted-JSON
  identity encoding. The process matrix now also covers abandoned futures.
- Tests still cover quarantine, verification races, symlink preservation, source
  trust, complete rollback preimages, recovery, cancellation and publication
  failures. The fake helper's tree copier remains independent of production code
  so identical defects cannot make both sides of an identity check agree.

No whole-program dead-code proof is claimed: compiler/Clippy checks cannot prove
that every exported library API is needed. The historical shell helper is kept
for known external consumers, not deleted to lower LOC.

## Validation and reproduction

Passed all 52 tests locally with the actual shared helper, Clippy with warnings
denied, formatting, and the sandboxed Nix package build (also 52 tests).
`rqlens verify` also passed its format, compile, Clippy, test, doctest and rustdoc
gates. Seven project-metadata/policy warnings remain (license, repository,
contributing, code of conduct, toolchain policy, security policy and changelog);
optional audit/mutation/fuzz/Miri checks were not run. No live update, activation,
commit or push was performed.

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/local-build.py \
  cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check

RQLENS=../rust-quality-lens/target/debug/rqlens
for metric in hotspots clones escape-hatches reliability locality leverage module-cohesion map; do
  "$RQLENS" measure "$metric" --config rqlens.toml
done
```

For clean-tree verification using explicit `--test native` or `--all-targets`,
first build the subprocess fixture with `cargo build --locked --example
test-effects`, using matching profile/target options; see [TESTING.md](TESTING.md).
This also applies before `"$RQLENS" verify --config rqlens.toml`.

Complexity, locality, leverage and clone artifacts report complete measurement
inputs. The aggregate map lacks a correctness-review artifact and coverage data;
its total risk remains **unknown**, not zero. Passing tests are not a coverage
percentage or proof of correctness. No runtime performance improvement or
whole-program effort reduction is inferred from these structural measurements.
