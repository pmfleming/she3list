# Focused quality refactor (2026-10-15)

Baseline: `9ea3302afa63d3ae451c4b92469685b184ee7cd2`. No dependency, CLI,
configuration, durable wire-format, host-policy or deployment changes.

## Review and changes

- **Repeated snapshot work:** `src/tree.rs` now supplies the sorted entry map to
  both native approval and Python-v1 manifest encoders. The encoders remain
  distinct. Live Git inspection borrows NUL-separated names instead of collecting
  and cloning paths; ancestor-symlink checks remain intact. Existing Unicode,
  executable-bit, symlink and golden-hash tests still pass.
- **Split transaction ownership:** staging now lives beside rollback in
  `src/transaction.rs`; both share profile installation. Durable phase ordering,
  cancellation-independent rollback, journal reloading after failure and boot-only
  activation are unchanged. Transaction creation now also rejects non-executable
  original switch scripts before journaling, using the existing switchability
  policy; a regression test covers this intentional stricter precondition.
- **Repeated vendor decoding/allocation:** one checked hex-to-SRI decoder serves
  SHA-256 and SHA-512. Discovery uses exhaustive dispatch rather than an
  unreachable fallback. Claude's version and the latest release receipt are moved
  instead of cloned; input names are borrowed, and bootstrap paths are cloned
  only after selection. Release-version parsing is skipped when no installed
  version needs comparison (discovery already validates the release).
- **Nested public validation:** readiness uses an early absent-candidate return;
  malformed candidate fields have additional tests. The wildcard test import is
  explicit. Queue age uses one clock sample and checked subtraction, preserving
  the future-timestamp quarantine rule.

The remaining release borrow is fallible, not an unwrap/expect. Remaining clones
include required owned public projections and shared runner cancellation handles.
No public API was declared dead merely because external consumers are unknown.
The historical helpers and legacy status files remain compatibility boundaries.

## Comparable RQLens evidence

Same local executable/configuration/toolchain, measured before editing and after
verification. Function aggregates cover `src/` and workspace-crate `src/`, excluding
in-source test functions; records increase 197 → 199. Clone/locality/leverage scans
include tests. Physical code lines include tracked Rust/Nix/shell/Python/TS/JS,
including blanks/comments, excluding docs/data/lockfiles; in-source tests are
counted as tests, not production.

| Metric | Before | After |
| --- | ---: | ---: |
| Cognitive complexity sum / max | 248 / 15 | 238 / 10 |
| Cyclomatic complexity sum / max | 930 / 19 | 929 / 19 |
| Halstead effort sum / max | 2,013,531 / 61,140 | 1,979,410 / 62,071 |
| Mean locality | 99.08 | 99.08 |
| Mean observed leverage | 20.77 | 20.77 |
| Clone records / duplicated lines | 3 / 40 | 2 / 22 |
| Duplication percentage | 0.57% | 0.32% |
| Escape-hatch records | 1 | 0 |
| Production Rust clone-call sites | 13 | 10 |
| Production Rust physical lines | 3,660 | 3,630 |
| All production code lines | 5,663 | 5,633 |
| Test code lines | 4,438 | 4,466 |
| **Total code lines** | **10,101** | **10,099** |

Limits: total size is effectively flat, cyclomatic improvement is small, and
maximum effort increases slightly in vendor orchestration after replacing the
deep receipt clone with a checked borrow. Shared policies improve responsibility
locality and internal reuse, **not the measured file-level architecture scores**.
Remaining clones are bounded public JSON decoders and negative parser tests;
introducing a generic framework solely to eliminate them is not justified.

These are partial heuristic measurements, not verified architecture/dead-code
proof. Rust-analyzer resolved 278/447 before and 277/448 after references.
Unexpanded `wire_enum!` items and an incomplete Cargo project/helper dependency
fingerprint are explicitly reported by RQLens. No exclusions, thresholds or
suppressions were added to improve results.

## Verification

Passed formatting, locked workspace/all-target Clippy with warnings denied,
**85 default Rust tests**, doctests, the separately enabled real-Nix/local-build
source-graph regression, and **78 Python cache-policy tests**. No existing tests
or assertions were removed. No live update, activation or cache pruning was run;
Nix sandbox packaging and host integration were not rerun.

Ephemeral evidence: `/tmp/update-worker-refactor/` (raw reports, comparison script,
`comparison.json`, tool PATH and verification logs). Local lens checkout:
`/home/laufan/Projects/rust-quality-lens`, revision
`7461a919f6b93cefc3066feb9a3fb9336ca30396`; executable SHA-256
`e208b3dfaf07157c016691faee6de51b0b4e2e5b9880c2205c5514b2d190a3af`.
