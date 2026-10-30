# Six-stage quality campaign (2026-10-30)

Baseline: `7c3432f22ea82ebcd941f6ce8bcd562e2724d130`, clean working tree.
Only this repository is owned by this worker; no deployment, service restart,
push, dependency update, policy exclusion or public protocol change is intended.

## Evaluator and baseline

RQLens source: `/home/laufan/Projects/rust-quality-lens` at
`dfe016202134f1ea5fc5fd0e0c5da73c4b2b32b0`. Built with
`CARGO_BUILD_JOBS=2 cargo build --manifest-path ../rust-quality-lens/Cargo.toml
--locked --bin rqlens --target-dir target/quality-campaign/lens-build` (the actual
target argument was absolute). Binary SHA-256:
`01d6fc618b42fdb6ae1da404bd539d060f60d0694b7c8fa76181449278a738f6`.
Configuration: unchanged `rqlens.toml`, SHA-256
`579492e4207454cdd682d754eb874bcfedc2640faa3cd4d30d941252252dd3af`.
Cargo.lock SHA-256:
`7f925b85293dd269251a307e019f1e84fa2345cdba986856d0c50b462e7ab1b7`.
Rust/Cargo 1.95.0, rust-analyzer 2026-06-15, Nix-store Python 3.13.14.
The recorded Nix environment from the previous review was reused; no flake
evaluation or sibling pin modification was needed. All expensive Cargo commands
use `CARGO_BUILD_JOBS=2`.

Comparable producers, each run as `$RQLENS measure PRODUCER --config rqlens.toml`:
`hotspots`, `clones`, `escape-hatches`, `locality`, `leverage`.
Artifacts and logs: ignored `target/quality-campaign/`; baseline reports in
`before/`. The environment is recorded in `env.sh`, aggregation in `summarize.py`.
Production metrics exclude functions in test modules and test files; LOC includes
physical lines (comments/blanks included) in tracked Rust/Nix/Python/shell/JS/TS.
In-source test modules, test helpers and `nix/launcher-tests.nix` count as tests.

| Baseline metric | Value |
| --- | ---: |
| Production functions | 281 |
| Cognitive complexity sum / max | 425 / 12 |
| Cyclomatic complexity sum / max | 1,386 / 24 |
| Function Halstead effort sum / max | 3,446,483 / 120,200 |
| Locality mean, all / production modules | 97.47 / 97.49 |
| Observed leverage mean, all / production modules | 30.41 / 39.43 |
| Clone records / duplicated lines | 10 / 130 |
| Escape-hatch records | 0 |
| Production Rust clone/cloned call sites | 18 |
| Production Rust / all production LOC | 5,508 / 7,522 |
| Test / total code LOC | 5,114 / 12,636 |

Baseline checks passed:

- `cargo build --locked --example test-effects`
- `cargo test --workspace --all-targets --locked`: 100 passed, 1 ignored.
- `python3 -B -m unittest discover -s scripts -p 'test_*.py'`: 28 passed.

The ignored test requires the separately supplied real-Nix/local-build helper.
These are executed test functions/methods, not counts of matrix rows or a
coverage percentage. Old test inventory prose is historical and differs from
current discovery. RQLens reports partial syntax inventory because two
`wire_enum!` invocations are unexpanded. All 709 collected dependency references
resolved; this does not prove complete macro inventory or absence of dead code.

## Stage 0: typed application status projection

The initial refactor removes the JSON-to-Source round trip after validated
inventory reads. Inventory owns bounded active-generation loading; application
status owns release projection and preserves nullable fields, source URLs,
staleness, last-known evidence and cache error isolation. No extra abstraction
or alternate wire model is introduced.

Validation: `cargo build --locked --example test-effects`,
`cargo test --workspace --all-targets --locked` (100 passed, 1 ignored),
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo fmt --all --check`, `git diff --check`: passed. The standalone fixture
must be rebuilt normally after instrumented runs; otherwise LLVM's environment
entry also affects ordinary tests. Stage reports: `stage0-*` under the evidence
directory. Application projection cognitive complexity is now 1, versus 4 in
the former decorator plus 0 in its caller; combined effort is lower (final table
below reports whole-project sums, not just this function).

Coverage uses cargo-llvm-cov 0.8.5 with LLVM 21.1.8. An initial command incorrectly
combined `show-env` and a second instrumentation command, recursively spawning
wrappers; only this repository's wrappers were terminated. The corrected method
uses `show-env --sh` in a subshell with ordinary Cargo build/test, then runs
`cargo llvm-cov report` outside that subshell with `CARGO_LLVM_COV_TARGET_DIR`
and `CARGO_LLVM_COV_BUILD_DIR` set to this checkout's `target`.
The first corrected instrumented run exposed LLVM's own
`__LLVM_PROFILE_RT_INIT_ONCE` environment entry in the child fixture; the strict
environment-allowlist test correctly failed. No production allowlist or assertion
was weakened. Instrumented runs explicitly skip only
`cases::process::subprocess_environment_is_allowlisted`; normal runs include it.
The repeated baseline instrumented run passed 99 tests, with this one filtered
and the real-Nix test ignored. Baseline default LLVM report: 3,965/4,309 lines
(92.02%), 523/549 functions (95.26%), including in-source unit tests. This is not
branch coverage. JSON: `target/quality-campaign/baseline-coverage.json`.

## Ranked next five (after the initial refactor)

1. **Consume ordered vendor snapshots.** `vendor::batch` remains the highest
   function-effort hotspot after stage 0 (120,200; cognitive 8 / cyclomatic 16).
   Both snapshots enumerate `Tool::ALL`; consume corresponding previous states
   instead of searching the same five rows and cloning installed versions.
2. **Capture frozen identities once.** `Inspector::capture` reads/hashes the
   entire frozen tree twice to produce configuration and file details. Reuse one
   entry map so those two manifest fields describe the same observation. Keep
   independent live verification, golden encoding and the public identity API.
3. **Bound GitHub identity validation without a vector.** Cache loading validates
   up to 512 identities and inventory loading up to 4096. Split owner/project
   once and keep exact ASCII, component, length and tag-prefix rejection rules.
4. **Parse catalogue numeric keys once.** GNOME selection allocates/parses each
   accepted version twice (filter and maximum selection). Carry its checked key
   through selection, preserving stable-series, archive identity and tie policy.
5. **Reuse the existing offline transport fixture.** The lens identifies duplicate
   application/native `Metadata` fixtures. Share the existing test owner across
   unit/integration/subprocess suites; retain every scenario and assertion rather
   than introducing another test framework or deleting behavior checks.

These target observed work/duplication, not just function size. Generic public
wire codecs and deployment ordering were deliberately left alone: preserving
their explicit compatibility/error contracts is more valuable than removing a
short repeated decoder solely to lower the clone count.

## Stage 1: consume vendor snapshots

Both complete snapshots remain ordered by `Tool::ALL`, including failed reads.
The component projection consumes previous states and moves their installed
versions instead of searching/cloning. No build/hold/retry/notification policy
changes. The existing mixed-success integration owner now also decodes real
persisted history and checks all five component identities, before/after
versions and actual-change flags (four activations, one failed tool).

Passed: `cargo test --locked --test native cases::vendor::` (19 tests), strict
workspace/all-target Clippy, formatting and `git diff --check`; logs `stage1-*`.
Initial refactor commit: `dcff645`.

## Stage 2: one frozen manifest observation

`Inspector::capture` fingerprints and stores one entry map. The public
`frozen_identity` API remains available; final live matching and remote-pin
checks are independent and unchanged. The existing ten-scenario manifest owner
now checks that the stored file map hashes to its configuration fingerprint in
every scenario. Golden Python-v1/hash tests remain independent encoding oracles.

Passed: `cargo test --locked --test native cases::manifest::` (9 tests),
`cargo test --locked --test native cases::system::` (10 tests), strict
workspace/all-target Clippy, formatting and `git diff --check`; logs `stage2-*`.
Stage 1 commit: `b739c50`.

## Stage 3: allocation-free GitHub identity bounds

Validation splits once at the owner separator. Extra separators remain invalid
project characters; empty/dot/dot-dot components, non-ASCII names, unsupported
characters and tag-prefix limits keep their prior rules. The existing provider
owner adds four malformed identities and both sides of the 100-byte bound for
owner and project (eight extra matrix rows, no new registered test).

Passed: `cargo test --locked --lib application_releases::` (9 tests), strict
workspace/all-target Clippy, formatting and `git diff --check`; logs `stage3-*`.
Stage 2 commit: `666f482`.

## Stage 4: carry checked catalogue keys

The latest-release selector accepts `(numeric key, original spelling)` pairs.
Archive parsing supplies a checked key once; GNOME supplies the key already used
to reject development series. Numeric ordering and the original lexical tie-break
are unchanged, with a new leading-zero tie row in the existing archive oracle.
One ASCII scan rejects nonnumeric text; component parsing retains empty-part and
overflow rejection without a second hand-written emptiness/character predicate.
No transport bounds, catalogue allowlists or upstream URLs change.

Passed: `cargo test --locked --lib application_releases::` (9 tests), strict
workspace/all-target Clippy, formatting and `git diff --check`; logs `stage4-*`.
Stage 3 commit: `dc8feed`.
