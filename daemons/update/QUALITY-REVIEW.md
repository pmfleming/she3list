# Post-migration quality review

Baseline: `2cc5595`. Scope: update-daemon only; no host policy, dependency versions,
production overrides, live profiles or deployed generations changed.

## Findings and changes

- **Vendor batch orchestration mixed execution and aggregate reporting.** Separate
  reporting policy, reuse per-tool reports and centralize bounded failure state.
  An ordered priority table preserves blocked/stale → available → activated →
  current precedence, independently of the targeted command's exit status.
- **Identity and Git inspection were duplicated.** Tree/manifest code now shares
  the typed file-entry representation and hardened Git inspection. The Python-v1
  and native approval **hash encoders remain distinct**, with golden fixtures.
- **Packaging fingerprints lived in profile I/O.** Move this pure calculation to
  the release model, reducing profile-module dependencies and keeping Pi-only
  extension invalidation explicit.
- **System readiness and build policy obscured the main state transition.** Isolate
  retained-ready validation; use one frozen-lock/host-target builder for both
  candidate realization and independent verification. Retain write ordering,
  quarantine, approval checks, transaction recovery and next-boot-only staging.
- **Redundant paths and allocation.** Normalize AI aliases when parsing rather than
  cloning operations in dispatch; split Pi registry completion/checksum parsing;
  borrow existing integrity strings. Remove the unused `Status::finish(code)`
  wrapper, impossible npm split failure, repeated lock parsing, redundant Option
  defaults and duplicate absence/path validation. Keep explicit aggregate outcomes.
- **Fixtures duplicated setup and effects.** Share command capture, staged-profile
  changes, consumer flake construction, call logging and pending-upgrade setup.
  Vendor pointer assertions now read filesystem links independently of the SUT.
  Existing assertions remain; sparse-status identity/default checks and matching
  build/verification target assertions strengthen coverage.

No generic update framework, new dependency, lint suppression, threshold adjustment
or production test switch was introduced. The historical shell helper remains
because the separate nixos-capture checkout still consumes it; it is not dead code
merely because this worker no longer invokes it. Internal Rust enum/type/helper
APIs changed; the installed CLI and durable state formats are preserved.

## Comparable measurements

Same copied local `rust-quality-lens` executable, configuration and toolchain on a
baseline archive and the edited tree. Intrinsic metrics cover `src/` function
records (180 → 185); clone coverage includes the measured Rust tests. Physical code
counts include blank/comment lines in tracked `.rs`, `.nix`, `.sh`, `.py`, `.ts`,
`.js` files; docs/data/lockfiles are excluded. Tests and launcher tests are counted
separately. Files were not excluded or moved outside measurement to improve scores.

| Metric | Before | After |
| --- | ---: | ---: |
| Cognitive complexity sum / max | 236 / 16 | 224 / 9 |
| Cyclomatic complexity sum / max | 865 / 23 | 860 / 18 |
| Halstead effort sum / max | 1,954,437.47 / 99,504.41 | 1,880,892.85 / 61,140.32 |
| Mean locality | 98.58 | 98.74 |
| Mean observed leverage | 31.58 | 32.11 |
| Clone records / duplicated lines | 9 / 112 | 1 / 10 |
| Duplication percentage | 1.76% | 0.16% |
| Escape-hatch records | 0 | 0 |
| Rust production lines | 3,387 | 3,363 |
| All production code lines | 4,521 | 4,497 |
| Test code lines | 3,197 | 3,220 |
| **Total code lines** | **7,718** | **7,717** |

The total line-count reduction is **only one line**: this is effectively flat,
not a size-reduction success. The useful gains are smaller hotspots, substantially
less duplication, shared policies and stronger tests. The remaining clone is a
short pair of negative CLI/parser tests; a generic assertion framework is not
justified merely to eliminate that last heuristic finding. Escape hatches were
already zero and remain zero. No claim is made that all public library APIs have
been proven dead or live outside this repository.

Locality/leverage gains are small and **partial evidence**. Rust-analyzer
2026-04-27 resolved 246/403 baseline references and 250/405 final references; the
rest remain unresolved. Do not interpret these scores as complete architecture
proof or compare them directly to the earlier syntax-only migration report.

## Verification and remaining boundary

Passed:

- `cargo fmt --all --check` and locked all-target Clippy with warnings denied.
- **74 default tests**, plus the separately enabled real-Nix/native-local-build
  local-graph regression. No tests or assertions were dropped to meet a quota.
- Nix-sandboxed worker build/tests, launcher checks, host rebuild/approval and
  deployment-lock integration checks.
- Full host `rebuildPreflight`, `rebuildChecks` and system toplevel build on the
  prior frozen dependency graph with this worker overlaid.

The first host integration run caught a missing-argument diagnostic regression
from flattening job parsing. The required approval/check/argument diagnostics were
restored; the unchanged host tests then passed. This was not bypassed by changing
host expectations.

Fresh `local-build preflight /etc/nixos` remains blocked by four unrelated untracked
Shelllist files (NotificationValidation.qml, ChoiceEditSession.qml and two existing
October 8 review documents). They were left untouched. Frozen-graph checks do not
validate later concurrent project edits. No live update service, activation or
vendor update was run for this refactor.

Evidence (ephemeral): `/tmp/update-worker-review.r9gFDIQA`, including the baseline,
raw before/after reports, `comparison.json`, test/Clippy logs, real graph regression
and `host-build-final.log`. RQLens 0.1.0 binary SHA-256:
`09b72768d645f97886ae4b22ced05553bbcac988fac290745e66f97405e94053`.
