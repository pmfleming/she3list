# Six-stage quality campaign (2026-10-30)

Clean baseline: `7c3432f22ea82ebcd941f6ce8bcd562e2724d130`.
Only update-daemon was changed. Public APIs, wire formats, dependency versions,
approval/retry/rollback guards and live settings are preserved.

## Evaluator and scope

- RQLens source: `/home/laufan/Projects/rust-quality-lens`,
  `dfe016202134f1ea5fc5fd0e0c5da73c4b2b32b0`.
- Build: `CARGO_BUILD_JOBS=2 cargo build --manifest-path ../rust-quality-lens/Cargo.toml --locked --bin rqlens --target-dir /home/laufan/Projects/update-daemon/target/quality-campaign/lens-build`.
- Binary SHA-256: `01d6fc618b42fdb6ae1da404bd539d060f60d0694b7c8fa76181449278a738f6`.
- Unchanged `rqlens.toml` SHA-256: `579492e4207454cdd682d754eb874bcfedc2640faa3cd4d30d941252252dd3af`.
- Unchanged Cargo.lock SHA-256: `7f925b85293dd269251a307e019f1e84fa2345cdba986856d0c50b462e7ab1b7`.
- Reused recorded Nix-store environment: Rust/Cargo 1.95.0,
  rust-analyzer 2026-06-15, Python 3.13.14. No flake/pin changes.
  All expensive Cargo commands use `CARGO_BUILD_JOBS=2`.
- Identical before/after commands: `$RQLENS measure PRODUCER --config rqlens.toml`,
  for `hotspots`, `clones`, `escape-hatches`, `locality`, `leverage`.

Function aggregates exclude test files/modules. LOC counts physical lines,
including comments/blanks, in Rust/Nix/Python/shell/JS/TS; docs/data/lockfiles are
excluded. In-source tests, helpers and `nix/launcher-tests.nix` count as tests.
No thresholds, exclusions, waivers or lens sources were changed.

## Initial refactor and ranked next five

The ranking was recorded after stage 0, before implementing the five follow-ups.
Each row is a separate implementation commit. All stages passed formatting,
strict locked workspace/all-target Clippy and `git diff --check`.

| Stage / commit | Evidence, reason and change | Relevant executed tests |
| --- | --- | --- |
| Initial / `dcff645` | Keep validated application source identities typed through status projection; remove JSON-to-Source round trip and swallowed conversion failures. Inventory loading and release presentation retain separate ownership. | Workspace/all-target: 100 passed, one ignored |
| 1 / `b739c50` | Vendor batch was the highest remaining effort hotspot (120,200). Consume corresponding `Tool::ALL` snapshots and move prior versions, removing search/clone work. Mixed-success history now checks all five identities, before/after versions and actual-change flags. | Native `cases::vendor::`: 19 passed |
| 2 / `666f482` | Frozen capture read/hashed the entire tree twice. Reuse one map for fingerprint and file details; retain independent live matching and public `frozen_identity`. Existing ten-scenario owner checks stored-map consistency; golden encoding oracles remain. | Native `cases::manifest::`: 9 passed; `cases::system::`: 10 passed |
| 3 / `dc8feed` | Inventory/cache loading validates thousands of identities. Split GitHub owner/project once without a vector, preserving exact ASCII/component/tag rules. Add four malformed identities and four 100/101-byte boundary rows. | Library `application_releases::`: 9 passed |
| 4 / `ce9241e` | GNOME parsed numeric versions twice. Carry checked keys through maximum selection, retaining stable-series/archive checks and lexical ties. One ASCII scan plus numeric parsing retains empty/overflow rejection. Add a leading-zero tie row. | Library `application_releases::`: 9 passed |
| 5 / this commit | Share existing offline Metadata and one private test Config constructor. Runtime PATH stays disabled until the native fixture opts in. Read history by exact job ID with the existing fixture reader; name cache expiry/retry boundaries. | Final workspace/all-target: 100 passed, one ignored; Python: 28 passed |

Native filters above use `cargo test --locked --test native FILTER`;
library filters use `cargo test --locked --lib FILTER`.
Stage logs are `target/quality-campaign/stageN-*`; final-stage logs are `final-*`.
Native configuration defaults are preserved; metadata-only unit tests inherit
common unused path/timer defaults. No production test override was introduced.

All existing scenarios/assertions remain; no test functions were removed/renamed.
New checks cover output field omission, captured-map consistency, mixed-success
history, identity boundaries and numeric ties. Registered Rust tests remain 101
(100 default + one opt-in), plus 28 Python methods. These are function/method
counts, not distinct-behavior counts or branch-coverage percentages.

## Comparable results

| Metric | Baseline | Final |
| --- | ---: | ---: |
| Production function records | 281 | 279 |
| Cognitive complexity sum / max | 425 / 12 | 421 / 12 |
| Cyclomatic complexity sum / max | 1,386 / 24 | 1,383 / 24 |
| Function Halstead effort sum / max | 3,446,483 / 120,200 | 3,433,515 / 116,990 |
| Vendor batch function effort | 120,200 | 108,408 |
| Locality mean, all / production modules | 97.47 / 97.49 | 97.27 / 97.47 |
| Observed leverage mean, all / production modules | 30.41 / 39.43 | 30.60 / 39.71 |
| Clone records / duplicated lines | 10 / 130 | 9 / 113 |
| Escape-hatch records | 0 | 0 |
| Production Rust clone/cloned call sites | 18 | 17 |
| Production Rust / all production LOC | 5,508 / 7,522 | 5,489 / 7,503 |
| Test / total code LOC | 5,114 / 12,636 | 5,130 / 12,633 |
| LLVM covered / reported lines | 3,965 / 4,309 (92.02%) | 3,943 / 4,287 (91.98%) |
| LLVM covered / reported functions | 523 / 549 (95.26%) | 516 / 541 (95.38%) |

Tradeoffs: production drops 19 lines, tests grow 16, total drops three. Shared
fixture bodies shrink while guard assertions grow tests. Locality falls slightly.
The initial projection's cognitive complexity falls 4 to 1, but merging its
bodies increases summed function effort 46,128 to 50,685; the typed boundary and
removed conversions justify this. Overall effort falls chiefly through vendor
reporting. These are syntax heuristics, not measured runtime/developer effort.

Both LLVM reports retain 344 uncovered lines; line percentage falls slightly as
covered code shrinks. Default report scope includes in-source unit tests. Cleared
environments send child profiles outside the default report search directory;
those raw profiles are archived separately. No numeric branch coverage or
whole-program dead-code proof is claimed. Generic wire codecs, exported APIs and
known legacy artifacts were preserved rather than abstracted/deleted for metrics.

RQLens inventory remains partial for the same two unexpanded `wire_enum!`
invocations. Collected references resolve 709/709 before and 721/721 after; this
does not establish complete generated-code inventory.

## Validation and limitations

Baseline and final normal suites passed 100 Rust tests and 28 Python methods.
The real-Nix/local-build graph test remains explicitly ignored. Final commands:

```sh
cargo build --locked --example test-effects
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
cargo test --workspace --locked --doc
python3 -B -m unittest discover -s scripts -p 'test_*.py'
git diff --check
$RQLENS verify --config rqlens.toml
```

All six executed verify command gates passed after rebuilding normal artifacts:
format, check, Clippy, tests, doctests (zero registered), rustdoc. Its JSON was
inspected; verify's exit code alone is report-only. Six existing metadata warnings
remain: license, repository, contributing, code of conduct, security policy,
changelog. Eleven optional audit/supply-chain/API/feature/mutation/flakiness/
Miri/fuzz/sanitizer checks are skipped, not passing. No full strict gate is claimed.

Coverage: cargo-llvm-cov 0.8.5 / LLVM 21.1.8, same workspace/all-target scope.
An initial invocation nested instrumentation commands and recursively launched
wrappers; only this repository's wrappers were terminated. The corrected initial
instrumented run failed the strict environment test because LLVM injects
`__LLVM_PROFILE_RT_INIT_ONCE`. No assertion or production allowlist was weakened.
Both successful instrumented runs explicitly filter only that test: 99 passed,
one filtered, one ignored. Normal tests include the environment guard.

```sh
CARGO_LLVM_COV_TARGET_DIR="$PWD/target" CARGO_LLVM_COV_BUILD_DIR="$PWD/target" \
  cargo llvm-cov clean --workspace
(
  eval "$(cargo llvm-cov show-env --sh)"
  cargo build --locked --example test-effects
  cargo test --workspace --all-targets --locked -- \
    --skip cases::process::subprocess_environment_is_allowlisted
)
CARGO_LLVM_COV_TARGET_DIR="$PWD/target" CARGO_LLVM_COV_BUILD_DIR="$PWD/target" \
  cargo llvm-cov report --summary-only --json --output-path target/quality-campaign/final-coverage.json
```

Baseline clean initially used the tool's default coverage directory; report
scope/directory were identical. After instrumentation, normal artifacts were
cleaned with `cargo clean -p update-worker -p shelllist-update-status`, the fixture
rebuilt, and all verify command gates passed. Coverage-mode failures/skips do not
count as normal test passes. Nix sandbox/launcher checks and live host/vendor
acceptance were not run. No activation, restart, real cache pruning or push.

## Evidence locations

All raw/generated evidence is ignored under `target/quality-campaign/`:
`env.sh`, `summarize.py`, `comparison.json`, `before/`, `after/`,
`baseline-coverage.json`, `final-coverage.json`, `verified-checks.json`,
`baseline-*`, `stageN-*`, `final-*`, and archived `raw-baseline/`, `raw-final/`.
The checked-in baseline/this report retain the measurements if caches are pruned.
