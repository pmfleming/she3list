# Five follow-up improvements

Baseline: `70695f6` (the preceding reviewed refactor, checkpointed separately).
Each numbered improvement is implemented and committed independently. Evidence
and logs are under `/tmp/update-worker-next-five/`.

## 1. Allocation-free unique GitHub asset selection

`src/vendor/discovery.rs` inspects at most two matching assets rather than
collecting a vector and indexing it. Missing and ambiguous assets retain the
same diagnostic. Discovery tests cover missing/duplicate archive and checksum
assets, as well as normal releases.

Validation: workspace/all-target tests, strict locked Clippy, formatting and
RQLens hotspots/clones. No dependency or public wire-format changes.

## 2. Validate complete npm integrity digests

`src/vendor/discovery.rs` decodes SRI values into a bounded stack buffer and
requires 32 bytes for SHA-256 or 64 bytes for SHA-512. Both canonical padded and
unpadded encodings remain accepted; truncated digests, wrong digest lengths,
invalid trailing bits and excess padding are rejected. Full-length fixture
integrities replace the old one-byte placeholder; stored and fetched integrity
paths have regression coverage.

Validation: workspace/all-target tests, strict locked Clippy and formatting.
This deliberately tightens acceptance of malformed vendor metadata, not valid
release receipts. No dependencies were added.

## 3. Stream Python-v1 JSON through serde

`src/encoding.rs` uses a small serde formatter instead of recursively collecting
strings, joining arrays and sorting temporary object-entry vectors. The locked
serde_json configuration uses ordered BTreeMap keys; existing golden oracles
verify sorting, escaping, spacing and hashes. Integer-only identity inputs remain
mandatory, including nested values. Unicode fragments are escaped directly into
the output buffer without allocating a formatted string for each UTF-16 unit.

New frozen Python-generated oracles cover every ASCII character, DEL, Unicode
boundaries/surrogate pairs, empty containers, integer extremes and nested key
ordering. Python independently revalidated all five oracle cases. Formatting,
strict locked Clippy and all workspace/all-target tests pass. No external Python
interpreter is needed by the Rust tests.

## 4. Allocation-free stable version parsing

`src/vendor/model.rs` pattern-matches exactly three components and the end of the
iterator before parsing numeric fields. There is no temporary vector, indexed
access or scan through an arbitrary number of extra components. Existing ASCII
stable-version rules, leading-zero handling and numeric ordering are preserved.
Tests add empty/extra/signed/whitespace components, overflow in every position,
maximum-u64 ordering and leading-zero equivalence.

Validation: formatting, strict locked Clippy and workspace/all-target tests.

## 5. Reject invalid transaction staging before effects

`Transaction::stage` now requires the prepared phase and lock bytes matching the
verified candidate hash before installing any lock or changing any journal phase.
Caller-held deployment/state locks remain required. Tests exercise a mismatched
prepared lock and every non-prepared phase, including committed replay. Rejected
calls preserve journal bytes, in-memory phase, live lock, profile, absent approval
and boot state, and issue no Nix commands. Existing system tests cover valid
staging and failure recovery.

Validation: formatting, strict locked Clippy and workspace/all-target tests.
The final run also passed doctests, the opt-in real-Nix/local-build graph test,
and all 78 Python cache-policy tests. There are now 88 default Rust tests
(86 integration + 2 DTO tests), up from 85 at the checkpoint. No existing tests
or assertions were removed. No live service, update, activation or cache cleanup
was run; Nix sandbox packaging and host integration were not rerun.

## Final evidence and tradeoffs

Same RQLens executable/configuration/toolchain and measurement scope as
`QUALITY-REFACTOR.md`, compared with checkpoint `70695f6`:

| Metric | Checkpoint | After five improvements |
| --- | ---: | ---: |
| Production cognitive sum / max | 238 / 10 | 237 / 10 |
| Production cyclomatic sum / max | 929 / 19 | 931 / 19 |
| Production Halstead effort sum / max | 1,979,410 / 62,071 | 1,976,063 / 62,071 |
| Encoder-module Halstead effort sum | 36,392 | 17,881 |
| Mean locality / observed leverage | 99.08 / 20.77 | 99.08 / 20.77 |
| Clone records / duplicated lines | 2 / 22 | 2 / 22 |
| Escape-hatch records | 0 | 0 |
| Production Rust physical lines | 3,630 | 3,640 |
| All production / test code lines | 5,633 / 4,466 | 5,643 / 4,585 |
| Total code lines | 10,099 | 10,228 |

These are allocation/validation improvements, **not a broad complexity or size
reduction**: added guards and regression tests increase cyclomatic complexity and
line count. No measured architecture-score or clone-count improvement is claimed.
Source analysis remains partial: rust-analyzer resolves 277/448 references before
and 277/449 after; unexpanded wire enums and incomplete Cargo helper fingerprints
remain reported. No exclusions, thresholds or suppressions were added.

Raw before/after reports, per-step verification logs, `summarize.py` and
`comparison.json` are in `/tmp/update-worker-next-five/`. Each improvement has its
own commit; the preceding refactor was checkpointed separately rather than folded
into improvement 1.
