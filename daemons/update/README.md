# update-daemon

A **Rust, privileged, finite update worker** for NixOS. systemd supplies scheduling;
there is no resident polling loop, network server, arbitrary-command endpoint,
or privileged desktop D-Bus API. Nix supplies immutable configuration and tools.

## Operations

```text
update-worker check-delayed [manual|auto]
update-worker run-delayed
update-worker catch-up-delayed
update-worker apply-delayed
update-worker approve-current /absolute/successful-rebuild-manifest
update-worker ai-update
update-worker ai-stale
update-worker check-runtime
```

`delayed-nixos-update` remains an alias for rebuild compatibility. Only
`check-runtime`, `--help` and `--version` are unprivileged. Runtime configuration is
embedded at build time; caller environment variables cannot select source/state
paths, helpers, executables, or configuration files. Each command gets a clean
runtime environment. There is no shell wrapper around the installed binary.

## Implementation

- `src/main.rs`, `worker.rs`, `job.rs`: CLI, locks, signal/deadline handling, status.
- `src/process.rs`: bounded command execution and process-group cleanup.
- `src/source.rs`, `tree.rs`: unprivileged Git reads, private validated snapshots,
  shared non-following traversal and integration with the local-source helper.
- `src/ai.rs`: AI profile updates, receipts, staleness and notifications.
- `src/system.rs`, `transaction.rs`: quarantine, approval, verification, next-boot
  staging and durable rollback.
- `package.nix`: Rust build, runtime dependencies and regression checks.

The worker itself has **no Python or Bash runtime implementation**. The host's
native `local-build` and Python rebuild-manifest verifier remain external
integration dependencies; both are invoked as the configured source user, not
root. The source helper is executed directly, without a Python interpreter.
All tests and subprocess doubles in this repository are Rust. The historical
Python implementations and shell test suite have been removed. The shell engine
under `helpers/` is **not installed, tested here, or invoked by the Rust worker**;
its path remains temporarily available for external host consumers.

## Safety and trust model

Git and shared source-inspection helpers run through `runuser` as the configured
source owner. Native Git reads also disable fsmonitor/hooks/replacement objects;
inspection failures propagate instead of being interpreted as clean checkouts.
Git objects are copied into private staging directories without extracting tar
archives. Escaping, cyclic/dangling links, submodules and a symlinked `flake.lock`
are rejected. Staged lock replacement never follows an existing symlink.

System approval binds the **captured revision, source-tree fingerprint, lock hash
and system path**. Native file comparisons also detect tracked edits hidden by
Git index flags. Candidate verification is followed by a fresh baseline check.
Transactions retain that verified revision rather than approving a later HEAD.

The atomic, fsynced write-ahead journal includes the original lock, profile and
**all approval metadata**, including absence of old metadata. Recovery restores
the whole preimage; an unrelated live-lock change is not silently overwritten.
A durable committed phase separates publication from repeatable queue cleanup.
System staging uses `switch-to-configuration boot`, never `switch`.

AI extension checks gate the profile build. Nix publishes directly to the stable
`/var/lib/nixos-ai-tools/current` indirect GC root. A durable receipt binds the
profile path, source revision, persistent remote lock hash and fully resolved
lock hash (including content-addressed local sources). AI updates prepare current
local worktrees once through the shared helper, keeping those snapshots and GC
roots alive through both checked builds. Only the pruned remote lock is persisted;
old local Git pins cannot override the current dependency graph. A local edit
invalidates the receipt even without a root configuration commit. Legacy receipts
without the resolved hash force a checked rebuild. Failed/incomplete metadata
cannot silently authorize the fast path. A profile successfully published by Nix
is not rolled back just because subsequent metadata publication fails.

Each external command has its own process group. Cancellation first sends TERM,
then kills the entire group even if its leader already exited; normal completion
also cleans remaining descendants. Output readers and signal listeners are scoped
to their operation; abandoning a command future also cleans its group.
Native transaction rollback gets a separate
bounded cleanup runner. Keep host units on `KillMode=mixed` with a three-minute
stop timeout as a cgroup-level boundary for descendants that leave their group.

**This is not a sandbox for hostile deployment sources.** Local NixOS/project
code and upstream packages are trusted code destined for privileged installation.
Source contributors therefore remain part of the deployment trust boundary.
The Git fix prevents repository metadata from independently executing as root;
it does not make deploying arbitrary NixOS configuration safe.

## Status and concurrency

Atomic, fsynced, world-readable schema-v1 JSON is published under
`/var/lib/nixos-delayed-updates-v2/jobs/`:

- `system.json`
- `ai-tools.json`
- `ai-tools-stale.json`

Status contains the operation, allowlisted phase, timestamps, exit code and
PID/boot/start identity. Error text is generic; subprocess diagnostics stay in the
journal. A completed operation does not necessarily mean an update was installed:
`blocked`, `queued`, `ready`, `skipped`, `current`, `staged` and `activated` differ.

Family locks are nonblocking; contended approval returns 75, timer collisions
skip without replacing active status. AI update/stale checks share a family.
Legacy state locks remain for old-generation overlap. Native system effects also
hold the existing deployment lock. Approval assumes the interactive rebuild
already holds that deployment lock, preserving the established calling contract.

## Migration from 0.1

1. Finish/recover any old `apply-transaction/` with the **previous deployed
   worker** before upgrading. Rust refuses to guess missing legacy transaction
   identity and does not delete it.
2. Build and check the package; then commit and activate the NixOS integration
   through the normal manual rebuild. **Do not run update jobs as smoke tests.**
3. The successful rebuild must invoke the new approval alias. Legacy approval
   files alone do not authorize unattended system updates: the new native
   `approval.json` source fingerprint is required. Old queued candidates are
   deliberately rediscovered and quarantined, not implicitly adopted.
4. The first AI update performs checked builds to establish a native receipt.
5. Do not downgrade or mix updater generations while `transaction.json` exists;
   the old worker cannot recover the native journal.

`lib.mkPackage` retains the host-supplied pinned `pkgs`, host/user names, manual
input list and shared helper arguments. No additional nixpkgs/framework pin is
introduced. An optional `deploymentLockFile` defaults to
`/run/lock/nixos-deployment/lock`; hosts with a different shared lock must supply
it explicitly. `deploymentLockHelper` is accepted but no longer used.
State directories must be root-owned and non-writable by other users. The state
and live configuration must share a filesystem for atomic live-lock replacement.

## Development and tests

With Rust 1.88+, Git, Python (the runtime manifest verifier dependency) and
util-linux available:

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```

The default suite contains **53 Rust tests**, plus one opt-in real-Nix local-graph
regression. The original migration consolidated 77 tests into 52; see
[TESTING.md](TESTING.md) for that historical accounting, current coverage and
instructions for the real-Nix regression. [QUALITY.md](QUALITY.md)
records the subsequent rust-quality-lens review, measurements and tradeoffs.

Default tests use temporary Git repositories, a Cargo-built Rust subprocess
fixture and fake profiles. They do not install updates, invoke real Nix builds,
or require root. The opt-in test resolves local flakes with real Nix and publishes
only already-realised fixture source paths to a temporary profile; it needs no
network or package compilation. The fixture is an example target, never an
installed production binary. The CLI still uses embedded configuration and enforces root privileges; tests
exercise the same job orchestration through the library with isolated fixtures.

`package.nix` runs native tests during the Rust build, including a symlink
preservation regression using the supplied shared local-source helper. To run
that integration locally without real Nix builds:

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/native/local-build \
  cargo test --locked delayed_update_preserves_committed_symlinks
```

Use the unwrapped executable (`localBuild.unwrappedProgram` for the Nix package)
so the fixture can intercept Nix on PATH. Host package checks pass that path via
`localBuildTestHelper`; production still uses the runtime wrapper's pinned tools.
Without this test-only variable, the regression uses the Rust fixture helper. It
covers file, directory and chained relative links through repeated preparation
and next-boot staging; production source-identity checks remain unchanged.

The package's `tests` passthru now points to the tested package derivation rather
than rerunning legacy oracles. Its Rust suite also checks the embedded binary's
read-only runtime probe under an empty environment. Plain `cargo build` produces
an unconfigured binary usable for help/version; production configuration comes
from the Nix build.
