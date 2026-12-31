# RustQualityLens review and refactor (2026-10-23)

Baseline: `f99a9c839de025dc80004a083999373258edb171`.

## Findings and changes

1. **Status rendering was the largest complexity hotspot** (cognitive 29,
   cyclomatic 31, Halstead effort 179,791). Tool diagnostics, timer rendering,
   and job-file projection now have separate responsibilities. Text projection
   borrows strings; rendering no longer models formatting into a String as a
   fallible operation. Diagnostic indentation does not allocate per line.
2. **Application checks depended on the status presentation layer, which called
   back into application checks.** Inventory now lives in
   `src/application_releases/inventory.rs`. Both checking and reporting consume
   the same validated, bounded, sorted inventory; checking no longer serializes
   it to JSON and deserializes the source identities again. Cache refresh moves
   existing entries and source identities rather than cloning them, and sorts
   precomputed attempt times instead of repeatedly searching during sorting.
   The unused Entry Clone implementation and unnecessary crate-visible Source
   re-export are gone. The cache wire format, fairness, request cap, retry
   intervals, last-known versions, and atomic publication remain unchanged.
3. **Process identity and bounded-read policy were duplicated.** `src/job.rs`
   now owns stat parsing and liveness checks alongside identity creation;
   status and history reuse them without allocating field vectors. Missing,
   malformed, or unreadable identity evidence fails closed. `src/fs.rs` supplies
   one bounded reader retaining the regular-file/no-final-symlink policy and
   each caller's size limit and diagnostic. History pruning uses early exits.
4. **Vendor aggregation reread and reconciled the same states twice.** Outcome
   and component reporting now use one snapshot. Incident identity belongs to
   ToolState and shares its attention predicate with problem reporting; testing
   whether an incident exists no longer formats and discards a problem string.
   Owned installed versions move into components. Phase projection consumes the
   serde string and propagates errors instead of silently inventing an empty
   phase. Build failure handling is flatter and retains the cancellation rule.
5. **Git header parsing nested policy and allocation.** It now dispatches on
   header names, borrows header values, and isolates distance validation. Rename
   continuations remain raw paths, not possible branch headers.
6. **Nine escape-hatch records were test wildcard imports**, not unsafe code.
   They are replaced with explicit imports. No suppressions, exclusions,
   dependency changes, or public wire-format changes were introduced.

No legacy deployment artifacts or public DTO APIs were declared dead solely
because this checkout has no apparent caller. Remaining clones include public
wire decoders and test fixtures; they were not replaced with a generic framework
just to change a score. Deployment/rollback ordering was not changed.

## Comparable evidence

Same RQLens executable, project configuration and Rust 1.95.0 toolchain before
and after. Complexity covers authored non-test Rust functions, including the
build script and workspace crate. Function records increase 269 → 281; some
improvement comes from separating responsibilities, not deleting decisions.
Halstead effort is a syntax heuristic, not developer hours.

| Metric | Before | After |
| --- | ---: | ---: |
| Cognitive complexity sum / max | 456 / 29 | 425 / 12 |
| Cyclomatic complexity sum / max | 1,393 / 31 | 1,386 / 24 |
| Function Halstead effort sum / max | 3,677,390 / 179,791 | 3,446,483 / 120,200 |
| Mean observed leverage, all modules | 24.08 | 24.49 |
| Mean observed leverage, non-test modules | 30.86 | 31.43 |
| Mean locality, all modules | 98.42 | 98.30 |
| Mean locality, non-test modules | 97.79 | 97.79 |
| Clone records / duplicated lines | 12 / 158 | 10 / 130 |
| Escape-hatch records | 9 | 0 |
| Production Rust clone/cloned call sites | 25 | 18 |
| Production Rust physical lines | 5,537 | 5,508 |
| All production code lines | 7,551 | 7,522 |
| Test code lines | 5,041 | 5,114 |
| Total code lines | 12,592 | 12,636 |

**Not every requested metric improved.** Production locality is flat and the
all-module locality mean falls slightly, with explicit test dependencies now
visible. The presentation/check dependency cycle is removed, but that is not a
measured locality-score improvement. Total code grows by 44 lines: production
shrinks by 29 while regression tests and explicit imports add 73 test lines.
No existing tests or assertions were removed. Vendor batch remains the largest
function-effort hotspot, and Profiles::status retains cyclomatic complexity 24.

Physical lines include blanks/comments in Rust, Nix, shell, Python, JS and TS;
docs, data, generated artifacts and lockfiles are excluded. In-source test
modules and the separate application test file are counted as tests.

Measurements remain **partial** because RQLens does not inventory the two
unexpanded `wire_enum!` invocations. Rust-analyzer resolved all collected
references (552/552 before, 592/592 after), not all possible generated code.
These are heuristic/source observations, not proof of absence of dead code.

## Validation and reproduction

Passed:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test --workspace --all-targets --locked`: **100 passed**, one ignored
- `cargo test --workspace --locked --doc` (no doctests registered)
- `python3 -B -m unittest discover -s scripts -p 'test_*.py'`: **28 passed**
- `git diff --check`

New regression coverage checks exact read bounds, directories/symlinks/FIFOs,
proc comm delimiters and truncated identity records, boot/start mismatches,
invalid Git distances, and header-looking rename continuations. Existing tests
cover cache cancellation, fairness, last-known versions, vendor failures and
cancellation, rendering, history, and deployment recovery.

The opt-in real-Nix graph test, Nix packaging/VM tests and coverage were not run.
No live update, activation, notification delivery or cache pruning was invoked.

Local lens checkout: `/home/laufan/Projects/rust-quality-lens`, revision
`7461a919f6b93cefc3066feb9a3fb9336ca30396`; executable SHA-256
`606229744191af27c6c3652691f61984b9ba30c3a942c5968d9b6b4f15bcc9f2`.
Focused producers: `hotspots`, `clones`, `escape-hatches`, `locality`, `leverage`,
`api-health`, using the unchanged `rqlens.toml`.

Raw reports, comparison JSON, summarizer, environment and validation logs are
retained locally under `target/rqlens/quality-review/` (ignored by Git); the
working evidence directory is `/tmp/update-quality-review/`.
