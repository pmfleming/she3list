# Native host-helper migration (0.3)

Implementation/commit scope: `/home/laufan/Projects/update-daemon` and `/etc/nixos`.
No activation, live vendor profile switch, approval reset or update-service run was
performed. Host configuration started at `4ee9801`; worker at `3482431`.

## Ownership and compatibility

The two host Python implementations are removed. This worker owns v1 rebuild
manifests, vendor discovery/lifecycle, recipes and launchers. The obsolete Rust
host-flake AI engine is also removed. The host retains schedules, machine policy,
pinned packaging inputs, Pi extensions and bootstrap packages. Native `local-build`
remains the source graph/snapshot authority.

| Boundary | Result |
| --- | --- |
| Manifest v1 | Sorted, spaced, ASCII-escaped Python JSON hashes preserved; independent Python-generated fixtures include an actual old-helper manifest |
| Native approval | Existing compact identity encoding and durable journal format unchanged; never substituted with manifest encoding |
| Source safety | Original `.approval-root` distinguished from resolved root; remote pin drift, changed revision/files/modes/lock, hidden index edits and parent-link replacement prevent approval |
| Missing original lock | Capture can complete, but verification cannot approve without a regular captured lock |
| Privilege | Source inspection/read-only status unprivileged; mutations root-only; approval drops privileges for native verification without reacquiring deployment lock |
| Runtime inputs | Immutable Nix configuration, executables, helper and CA bundle; no production `--config`, executable, transport or state-path override |
| Transport | Official HTTPS endpoints, custom immutable CA roots, no environment proxy, bounded HTTPS redirects, existing 2,000,000-byte body limit, 30-second request timeout, job cancellation |
| Vendor isolation | Four-tool bounded concurrency, independent locks/failures; no Git, host-flake evaluation or source-worktree access |
| Durable vendor state | Existing directories, receipts, holds, atomic current/previous links and stationary generation GC roots retained; escaping/dot-parent pointers rejected |
| Commands | update/check/rollback/resume/stale/status; `ai-update`/`ai-stale` aliases now use vendor engine; usage errors remain 2, operational failures 1, busy batch 75 |
| Reporting | Job schema v1 and existing paths, boot/PID/start identity, finalized timestamps, 4-hour freshness and 6-hour notification throttling |
| Outcome vs health | Successful targeted command can return zero while aggregate job health reflects another tool's failure |
| Launchers | All six names and vendor → legacy → bootstrap precedence preserved |
| Migration/rollback | No state reset/conversion; do not mix generations with pending journals; recipe relocation may trigger one checked rebuild |

Intentional presentation change: human-readable `ai-tools status` labels timestamps
as Unix seconds. JSON names and units remain compatible. The historical shell
helper stays solely because the external `nixos-capture` checkout still consumes
it; current host tests no longer do. That separate checkout also still calls the
old `mkPackage` interface. It is not migrated in this change: before evaluating it
against 0.3, remove `sourceStateHelper`, supply its host-owned `piExtensions` and
`fallbacks`, and coordinate its host wiring as in `/etc/nixos`. No deprecated
argument shim or implicit Pi-extension fallback was added to conceal that API
change.

## Validation record

Evidence directory: `/tmp/update-rust-migration.6mx55Y9Z` (ephemeral; not a runtime
input). [TESTING.md](TESTING.md) maps all eight old identity and 30 old vendor tests
to native scenarios and gives reproduction commands.

Passed:

- Original Python suites and baseline Rust suite, captured before implementation.
- `cargo fmt --all --check`, locked Clippy with warnings denied, **73 default Rust
  tests**, and the separately enabled real-Nix/native-local-build graph test.
- Independent golden hashes, old manifest and old vendor receipt/state parsing;
  localhost TLS and offline provider/checksum/integrity failure matrices.
- Nix-sandboxed worker build, same 73 native tests, packaged empty-environment
  runtime probe, unprivileged status and mutation rejection.
- Separate-output native host test driver; rebuild and deployment-lock suites,
  native approval/refusal, source mutations during checks and pending-state guards.
- Six-launcher precedence/argument tests; Nix formatting, deadnix and statix.
- Empty-environment real source preflight/prepare/verify against a temporary
  nonempty pinned graph. An initial empty-input fixture hit local-build's existing
  “lock root has no inputs” restriction; the representative fixture uses an input.
- Real vendor builds/sandbox checks: Claude **2.1.294**, Codex **0.161.0**, Pi
  **1.1.0**, T3 **0.0.45**. Packaged native validation repeated the complete
  isolated lifecycle: check/no-change, first-install bootstrap rollback, holds and
  explicit resume, previous-generation rollback, injected Pi-only build failure
  with other tools succeeding, recovery and two-generation retention. Registered
  Nix roots were checked at their stationary generation paths. The commit snapshot
  also rechecked all four real profiles after final malformed-pointer hardening;
  temporary vendor/bootstrap roots were then removed. No host source checkout
  exists at the configured fixture source path.
- Full host flake evaluation, `rebuildPreflight`, `rebuildChecks` and system toplevel
  build **on one frozen dependency graph**, with only the host/worker migration
  overlaid. No remote pins in the live lock changed. Earlier unrelated Shelllist
  readiness fixes are present in that already-validated dependency baseline.
- Before/after host projections: services, timers, desktop settings, Nix policy and
  ordinary packages unchanged. Expected launcher-store-path changes propagate
  through Home Manager session variables and its generated fontconfig profile.

### Current-worktree limitation

A fresh `local-build preflight /etc/nixos` still refuses unrelated untracked files:

```text
nm-daemon/docs/quality-five-followup.md
shelllist/activity/NotificationValidation.qml
shelllist/docs/daemon-opportunities-2026-10-08.md
shelllist/docs/qml-maintenance-2026-10-08.md
shelllist/qml/Shelllist/Ui/ChoiceEditSession.qml
```

These were neither staged nor ignored. Frozen-graph success is **not** validation
of subsequent concurrent project changes. Resolve tracking through those owners,
then run the normal current-graph checks/rebuild. Deployment and restored baseline
approval remain unverified; they require interactive `rebuild`. Starting a live
update service is a separate operational decision, not a migration test.

## Size and dependencies: an explicit tradeoff

Physical tracked `.rs`, `.nix`, `.sh`, `.py`, `.ts`, `.js` lines, both repositories;
blank/comment lines included, docs/data/lockfiles excluded. `tests/` and the separate
launcher test recipe count as tests. Moved files count once on each side.

| Scope | Before | After | Change |
| --- | ---: | ---: | ---: |
| Host production | 4,869 | 3,723 | −1,146 |
| Worker production | 2,882 | 4,521 | +1,639 |
| **Combined production** | **7,751** | **8,244** | **+493 (+6.4%)** |
| Combined tests | 3,641 | 3,976 | +335 |
| Combined total code | 11,392 | 12,220 | +828 (+7.3%) |
| Rust `src/` lines | 2,040 | 3,387 | +1,347 |
| Direct Cargo dependencies | 7 | 10 | +3 |
| Direct dev dependencies | 0 | 1 | +1 |
| Packages in Cargo.lock | 43 | 147 | +104 |

New direct dependencies are minimal-feature `reqwest` (rustls), `futures-util` and
`base64`; test TLS also uses `rustls` directly. Lockfile totals include optional and
other-platform packages, not just linked Linux runtime code. Typed state/protocols,
explicit compatibility encoding and bounded native HTTPS account for much of the
increase. **This migration is not a total line-count reduction.** It consolidates
ownership and process/state handling and removes two production language helpers.

The explicit Python runtime/probe input is removed, and neither implementation
invokes Python. The complete worker store closure still includes Python through
Nixpkgs Git's ancillary helpers, including the Git used by `local-build`; removing
that transitive dependency would require separate packaging work. The testSupport
output is not in the production output closure.

## Rust quality evidence

Same rust-quality-lens executable/configuration on a pre-migration archive and the
final tree. Intrinsic metrics below cover `src/` function records, not test cases.
They compare Rust to Rust, **not Rust complexity scores to deleted Python scores**.

| Metric | Before | After |
| --- | ---: | ---: |
| Function records | 113 | 180 |
| Cognitive complexity sum / max | 138 / 11 | 236 / 16 |
| Cyclomatic complexity sum / max | 558 / 33 | 865 / 23 |
| Halstead effort sum / max | 1,159,339.74 / 105,426.65 | 1,954,437.47 / 99,504.41 |
| Maximum hotspot score | 172.65 | 117.71 |
| Escape-hatch records | 0 | 0 |
| Clone records / duplicated lines (whole measured tree) | 5 / 70 | 9 / 112 |
| Whole-tree duplication | 1.71% | 1.76% |
| Mean locality / minimum | 99.62 / 97 | 98.66 / 94 |
| Mean leverage | 27.50 | 30.53 |

Locality/leverage reports are **incomplete syntax-only evidence**: semantic identity
was unavailable. Do not interpret those small changes as demonstrated architectural
improvement. Aggregate complexity and duplication increased with the expanded Rust
scope; worst cyclomatic/effort hotspots decreased. No lint suppression, unsafe code,
production override, dual-engine switch or test quota was introduced to obtain
these results. Absence/error handling is shared; provider decoding and domain state
remain explicit rather than hidden behind a generic update framework.
