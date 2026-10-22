# update-daemon

A **Rust, finite update worker** for NixOS. systemd supplies scheduling; there is
no resident polling loop, network server or arbitrary-command endpoint. Nix
supplies immutable configuration, executable paths, packaging inputs and CA trust.

## Local build cache

The independent `build-cache-trim` service applies the shared
[4 GiB Cargo cache policy](BUILD-CACHE.md) at system shutdown/reboot, with a
60-second timeout. The NixOS module is exported as `nixosModules.buildCache`;
the host supplies a non-root user and workspace roots. Git repositories and
worktrees are discovered on every run, automatically including new checkouts.
It also removes recognized non-Cargo outputs after 14 days and can bound shared
npm, Gradle, rqlens, and other development caches. Installed dependencies and
source/review data are preserved. It runs packaged code as that user, never
through the privileged update worker.

Use `build-cache-trim --dry-run` to preview all configured repositories, or
`python3 scripts/trim-build-cache.py --dry-run` for this checkout alone.
See [service configuration and operations](BUILD-CACHE.md#shutdown-service).
The Python maintenance tool is not a runtime dependency of the Rust worker.

## Commands and privileges

```text
update-worker status [--json]
update-worker source preflight ROOT
update-worker source prepare ROOT DESTINATION MANIFEST
update-worker source verify ROOT MANIFEST
update-worker check-delayed [manual|auto]
update-worker run-delayed
update-worker catch-up-delayed
update-worker apply-delayed
update-worker approve-current /absolute/successful-rebuild-manifest
update-worker ai-update
update-worker ai-stale
update-worker check-runtime

ai-tools update|check [claude|codex|antigravity|pi|t3|all]
ai-tools rollback TOOL
ai-tools resume TOOL
ai-tools retry TOOL
ai-tools stale
ai-tools status [--json]
```

Source operations are **unprivileged** and reject direct root invocation. Status,
help/version and runtime probing are also unprivileged; mutations require root.
`delayed-nixos-update` remains an alias for rebuild compatibility. `ai-update` and
`ai-stale` now invoke the independent vendor engine, not the retired host-flake AI
updater. `ai-tools check` discovers releases without building or activating them.

See [update operations](UPDATE-OPERATIONS.md) for failed-input suppression,
manual retries, baseline diagnostics, status history and incident notifications.
Read-only rebuild telemetry follows the user's `XDG_STATE_HOME`.

The installed mutation commands have no configuration-file, executable, endpoint or state
path override. Subprocesses receive a clean environment, a fixed PATH and HOME
from the executing account (not the caller's environment). Source Git reads and
helpers invoked by root run through `runuser` as the configured source owner.

## Ownership

- `manifest.rs`, `encoding.rs`: v1 rebuild capture/verification and Python-compatible
  hash encoding; the original and resolved local-build roots remain distinct.
- `source.rs`, `tree.rs`: hardened Git inspection, validated private snapshots,
  non-following traversal and integration with the native `local-build` helper.
- `vendor/`: bounded HTTPS release discovery, checked independent profiles,
  rollback holds, tool status and notifications. See [vendor operations](nix/VENDOR.md).
- `system.rs`, `transaction.rs`: quarantine, approval, verification, next-boot
  staging and durable rollback.
- `fs.rs`, `job.rs`, `process.rs`, `worker.rs`: durable writes/locks, status,
  process supervision, cancellation and finite job orchestration.
- `nix/`, `package.nix`: vendor recipes/launchers, Rust packaging and regression checks.

The worker and rebuild-manifest operations are **native Rust and never invoke
Python**; the explicit Python runtime/probe dependency is removed. Nixpkgs Git
(including the Git used by `local-build`) still brings Python transitively for its
ancillary helpers, so the entire store closure is not Python-free. `local-build`
still owns graph discovery/snapshotting; its functionality is not duplicated here. The host owns machine policy, schedules, pinned packaging
nixpkgs, deployed Pi extensions and fallback packages.

## Safety and compatibility

### System sources and approval

Git disables fsmonitor, hooks, replacement objects, external attributes/diffs and
user configuration; inspection failures propagate rather than appearing clean.
Snapshots copy Git blobs without tar extraction. Escaping/cyclic/dangling links,
submodules, parent-link substitutions and non-regular locks fail closed. Native
file comparisons catch tracked edits hidden by Git index flags.

Approval binds the captured revision, configuration fingerprint, original lock and
active system. Capture uses `local-build prepare --capture-root`; remote-pin drift
during disposable resolution makes the manifest ineligible. Dirty sibling projects
remain supported. Verification returns captured values, followed by fresh native
revision/lock/live-tree checks before approval publication.

Manifest v1 and native durable approval hashes have **different encodings**. The
former retains Python's sorted, spaced, ASCII-escaped JSON; the latter retains the
existing compact Rust representation. Golden fixtures guard both. No approval
reset or state conversion is required for the 0.3 migration.

The atomic, fsynced write-ahead journal includes the original lock, system profile
and all approval metadata, including absence. Recovery restores that complete
preimage and never overwrites an unrelated live-lock edit. A durable committed
phase separates publication from repeatable cleanup. System staging calls
`switch-to-configuration boot`, never `switch`. Approval refuses pending journals;
it does not recover transactions or reacquire rebuild's deployment lock.

### Vendor profiles

Vendor updates never inspect Git, resolve local projects, evaluate the host flake
or alter the system profile. Each tool has its own lock and stationary generation
GC roots; one failure does not cancel the other tools. No vendor code executes in
the privileged worker. Nix verifies downloads and gates activation with sandboxed
smoke/extension checks. Holds are written before rollback so a timer cannot undo
it. Published profiles remain authoritative if later status writes fail.

The current/previous/generations/hold/status layout is compatible with the former
host Python updater. Old shared profiles are retained only as launch fallbacks.
Recipe relocation may legitimately cause one checked rebuild of unchanged releases.
No old flake-based receipt is adopted as a vendor-generation receipt.

This is **not a sandbox for hostile deployment sources or independent vendor
provenance verification**. Source contributors and official release/registry
accounts remain within the deployment trust boundary.

### Concurrency, cancellation and status

Atomic schema-v1 JSON under `/var/lib/nixos-delayed-updates-v2/jobs/` remains readable
by bar-daemon/Shelllist: `system.json`, `ai-tools.json`, `ai-tools-stale.json`.
Records retain boot/PID/start identity, phases, timestamps and bounded error text.
Detailed per-tool status is available with `ai-tools status --json`.

The overall `update-worker status --json` report additionally observes the
configured local Git repository (not a machine-wide inventory). Its 750 ms read
compares cached tracking refs, suppresses lazy fetching/optional index writes,
and fences concurrent changes. Shallow graphs and absent upstreams leave distance
unknown. Local observation time is not a remote-check timestamp; status never
fetches or pulls. AI tool status recomputes installed-versus-latest-known comparison
from the installed receipt, version and packaging fingerprint rather than trusting
a saved comparison field. Current/newer/ahead/rebuild/unknown, stale discovery,
holds and execution phase remain separate. No application release inventory or
exact system release distance is inferred from successful jobs.

System timer collisions skip; interactive approval and AI family collisions return
75 without replacing the active owner's status. Vendor batch commands share the
existing AI family lock with older generations. Rollback/resume use the same
per-tool locks as updates. A targeted success can exit zero while aggregate status
still records an unrelated tool's failure. Stale reporting returns zero for stale
or failed tools and never installs updates.

Each external command owns a process group. Cancellation grants TERM grace and
then kills descendants even if the leader already exited; normal completion and
abandoned futures also clean descendants. HTTP operations are bounded by size,
timeout, redirects and cancellation. Transaction rollback has its own bounded
cleanup runner. Keep systemd units on `KillMode=mixed` with a three-minute stop
budget for descendants that leave their group.

## Build, test and deploy

```sh
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

See [TESTING.md](TESTING.md) for coverage, real-local-build integration and isolated
fixtures, and [HOST-HELPERS.md](HOST-HELPERS.md) for this migration's validation and
measurement record. The subsequent [quality review](QUALITY-REVIEW.md) records
refactoring decisions, comparable RQLens metrics and validation limits.
Plain Cargo builds support help/version; operational binaries
require the Nix-embedded configuration. No production configuration override is
provided for testing.

`lib.mkPackage` takes the host's `pkgs`, host/user, manual-input exclusions,
`localBuildHelper`, `piExtensions` and `fallbacks`. `localBuildTestHelper` may supply
the unwrapped helper for sandbox fixtures. `deploymentLockFile` defaults to
`/run/lock/nixos-deployment/lock`. The obsolete `sourceStateHelper` and unused
`deploymentLockHelper` arguments are removed. Package passthru exposes `tests`,
`vendorAiTools` and explicit test-only `testDriver`/`testConfig`; the `testSupport`
output is not installed with the production commands.

Validate the coordinated host/worker graph with `local-build`; deploy with an
interactive `rebuild` and confirm baseline approval. Update jobs are real effects,
not smoke tests. Never mix worker generations while `transaction.json` exists.
Any legacy `apply-transaction/` must first be recovered with the previous deployed
worker. Preserve old generations and vendor roots during rollback; do not erase
holds or approval state to make migration pass.

The historical shell engine under `helpers/` remains for the external
`nixos-capture` consumer. Neither this worker nor the current `/etc/nixos` tests
install, invoke or test it. See [MIGRATION.md](MIGRATION.md) for historical context.
