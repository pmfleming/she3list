# Test suites

The Rust tests are those of the worker, of the session daemon and of the two crates of records,
and run with the worker package. The Nix launcher derivation and external host and vendor
checks are separate packaging checks.

## Coverage map

| Rust tests | Essential contracts |
| --- | --- |
| `tests/cases/manifest.rs` | Durable hash oracles, capture/verify races, hidden edits, modes/symlinks, lock projection and helper failures |
| `tests/cases/vendor.rs` | Provider metadata trust, complete integrity digests, isolated profiles, aggregate outcomes, holds, rollback, retention and interruption |
| `tests/cases/http.rs` | Real loopback TLS, redirects, status/body limits, cancellation and deadlines |
| `tests/cases/process.rs` | Output bounds, environment isolation, process groups, cancellation before/after spawn and abandoned futures |
| `tests/cases/source.rs` | Git failures/hooks, escaping trees/submodules, regular locks and FIFOs |
| `tests/cases/state.rs` | Atomic persistence, inode/directory trust and status contracts |
| `tests/cases/system.rs` | Quarantine, approval, source/lock races, independent verification, next-boot staging and recovery |
| `tests/cases/transaction.rs` | Staging preconditions, complete preimages, every recovery phase, retry, unrelated edits and cancellation-safe cleanup |
| `tests/cases/worker.rs` | CLI/config trust boundaries, runtime/root guard, family/deployment locks, status failures and lanes |
| `tests/cases/reader.rs` | What `update-worker read` answers over the connection that it was started with |
| `tests/cases/update.rs` | One update from the plan to the next start, and building ahead: on a change, once for each plan, and never installed. What begins on which power, and a low battery, with UPower played on a private bus |
| `tests/cases/power.rs` | What is warned, what waits and what goes on where UPower is not there, does not answer or does not know, what a computer without a battery does, and what the journal says of it |
| `tests/cases/turned_off.rs` | Building in the background is turned off while such a build runs: the warning, what is stopped and what is not, the two at the same moment, two people at once, and root's program that is ended before the stop or in the middle of it. Root's program and the build are processes of their own, and the test plays systemd |
| `tests/cases/services.rs` | Root's three programs as processes: who may ask, what the journal says where a choice cannot be read or the ledger had to be opened again, the end when they are told to end, and the installed programs for who is not root |
| `nix/tests/units.nix` | The same programs in their units in a virtual machine: the sandbox of each, what people with other accounts are answered, UPower that does not start and begins no build until it has, and a build in the background that is stopped (`nix build .#checks.x86_64-linux.update-units`). `tests/units/ask_root.rs` asks there |
| `nix/tests/modules.nix` | What the module makes of a configuration with UPower and of one that turns it off, without a virtual machine (`nix build .#checks.x86_64-linux.update-modules`) |
| `tests/cases/largest.rs` | The largest answers that the bounds of the worker allow, against the limit of each method |
| `tests/cases/source_graph.rs` | Changed local graphs, stable snapshots, remote-only persistence and live-lock preservation |
| `src/actions.rs`, `src/policy_service.rs`, `src/status.rs` and the other modules | Who may ask root for what, what the Nix modules declare, the plan, the status and its text |
| `crates/shelllist-update-status` | What a record must meet, its size, and which runs are kept |
| `crates/shelllist-update-store` | The ledger, and the socket of the observations with a caller of another person |
| `crates/shelllist-update-session/src` | The history with its limits, the overview, what the desktop is told |
| `crates/shelllist-update-session/tests/session` | The daemon as a process on a private bus, beside a worker and a root that are played: every method and stream, the refusals, the time between an installation and the restart with the session manager played, calls under way at the end, one notification for a run |

| Python tests | Tests | Essential contracts |
| --- | ---: | --- |
| `scripts/test_build_cache_service.py` | 12 | Unprivileged/immutable operation, root validation, discovery boundaries, deduplication, failure isolation and real dry-run preservation |
| `scripts/test_trim_build_cache.py` | 11 | Budget/priority, dry-run hardlink accounting, Cargo lock inodes, source/review protection and filesystem boundaries |
| `scripts/test_ecosystem_cache.py` | 13 | Builder/age/tracking eligibility, activity races, flock/POSIX locking, shared-cache allowlists and fail-closed inspection |
| **Python total** | **36** | |

## Reproduction

```sh
cargo test --locked -p update-worker -p shelllist-update-session \
    -p shelllist-update-status -p shelllist-update-store
cargo clippy --locked --all-targets -p update-worker -p shelllist-update-session \
    -p shelllist-update-status -p shelllist-update-store -- -D warnings
cargo fmt --check -p update-worker -p shelllist-update-session \
    -p shelllist-update-status -p shelllist-update-store
```

Name the packages: `--workspace` would merge the features of every crate in the
repository. Add `-- --list` to the first call to see the tests without running them.

Default Rust tests need Rust/Cargo, Git and util-linux. They use temporary
checkouts, real local Git, an independent Rust subprocess fixture and offline
metadata. TLS tests bind only to loopback, with a committed **public test-only**
localhost key/certificate. They need no provider credentials, root or live
profiles. Tests that need a bus start `dbus-daemon` with one of their own. Golden fixtures contain Python-generated bytes and hashes, but Rust
tests do not invoke Python. Python cache tests use only temporary directories;
no test prunes real workspace caches.

`tests/support/effects.rs` is a harness-free Cargo example. `cargo test` builds it
as `examples/test-effects`; `--all-targets` (including `cargo llvm-cov`) builds it
only as `test_effects-HASH` in its build directory, which the native tests also accept, so coverage
needs no extra step. Before a selected `--test native` run on a clean tree, and after each
change of the worker, build it. The tests refuse one that is older than what it was made
from:

```sh
cargo build --locked --example test-effects
```

The tests of the session daemon start the example `played-worker` of their crate in the same way.
Before `--test session` alone:

```sh
cargo build --locked -p shelllist-update-session --example played-worker
```

Use matching target/profile flags for the build and test commands. The fixture's
private sidecar configuration is not a production environment override. Unexpected
commands fail closed rather than forwarding to real Nix. Fixtures hard-link the
executable: replace a fixture entry before changing its permissions or contents.

Nix builds run the same Rust suite and isolated Python files. The worker package
publishes the fixture in `testSupport`, not the installed production output.
Host rebuild tests use `testDriver`/`testConfig` passthru with private scripts.
Production entry points still use embedded configuration and privilege checks.

## Shared helper integration

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/native/local-build \
  cargo test --locked delayed_update_preserves_committed_symlinks
```

Use the **unwrapped** executable (`localBuild.unwrappedProgram`) when Nix must be
intercepted on the fixture PATH; packaging supplies `localBuildTestHelper`.
Without this variable the default scenario uses the independent Rust double.

For the network-free real-Nix graph regression, with Nix store access:

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/native/local-build \
  cargo test --locked source_preparation_resolves_changed_local_graphs_with_real_nix -- --ignored
```

This exercises stale sibling pins/follows, current dirty graph resolution,
repeatability, remote-only pruning and unchanged live locks. Outputs are already
realised fixture source paths; no packages or live profiles are activated.

Real vendor validation remains opt-in, using the explicit private driver in
[nix/VENDOR.md](nix/VENDOR.md), never live update services. Host helper boundaries
are documented in [HOST-HELPERS.md](HOST-HELPERS.md). The test
counts there are snapshots, not the current suite inventory.
