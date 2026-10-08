# Native regression tests

The current suite has **74 default Rust tests plus one opt-in real-Nix test**.
The host's eight Python identity tests and 30 vendor tests have been replaced by
native scenarios, not wrapped or run from Rust. The pre-migration worker had 53
default tests plus one opt-in test; obsolete host-flake AI cases were retired or
moved to their actual system-source owner. Counts are not a quota or coverage %.

| `tests/cases/` | Tests | Contracts |
| --- | ---: | --- |
| `manifest.rs` | 7 | Independent Python v1 fixtures, real Git, capture/verify races, modes/symlinks, original/resolved locks, helper failures, system lock projection |
| `vendor.rs` | 21 | Release trust, Pi integrity, independent profiles, holds, rollback, retention, sparse status/required identity, CLI and interruption |
| `http.rs` | 2 | Loopback TLS, HTTPS/redirect/status/body limits, cancellation/deadline |
| `process.rs` | 6 | Output bounds, allowlisted environment/account HOME, errors, descendant cleanup and abandoned futures |
| `source.rs` | 4 | Git failure/hook protection, unsafe trees, submodules and regular locks |
| `state.rs` | 4 | Atomic persistence, lock inode/directory trust and public status schema |
| `system.rs` | 16 | Quarantine, approval, source/lock races, verification, symlinks, next-boot staging and catch-up |
| `transaction.rs` | 6 | Full/absent preimages, every journal phase, recovery retry, unrelated edits and cancellation-safe cleanup |
| `worker.rs` | 8 | CLI/config boundaries, native runtime/root guard, family/deployment locks, status failures and lanes |
| `source_graph.rs` | 1 opt-in | Current dirty local graphs, stable snapshots, remote-only persistence and live-lock preservation |

## Reproduction

```sh
cargo test --locked -- --list
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all --check
```

Default tests need Rust/Cargo, Git and util-linux. They use temporary directories,
real local Git, a Rust subprocess fixture and offline metadata. TLS tests bind only
to loopback, using a committed **public test-only** localhost key/certificate; no
external services, provider credentials, real builds, root or live profiles are
used. Nix package builds run the same suite.

`tests/support/effects.rs` is a Cargo example, compiled by `cargo test`. Explicit
`--test native`/`--all-targets` selections on a clean tree require first building
`cargo build --locked --example test-effects` with matching target/profile flags.
Its private sidecar configuration never comes from production environment
variables. Unexpected commands fail closed instead of forwarding to real Nix.
The shared offline metadata fixture records exact URLs; it cannot contact vendors.

The package publishes the fixture in a separate `testSupport` output, not the
installed production output. Host rebuild/locking tests explicitly render private
scripts and configure this driver. They exercise real native source verification,
approval and lock ordering rather than the historical shell/Python updater.
`testDriver` and `testConfig` passthru identify those test artifacts. The production
CLI still loads only its embedded configuration and enforces privilege boundaries.

### Shared helper integration

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/native/local-build \
  cargo test --locked delayed_update_preserves_committed_symlinks
```

Use the **unwrapped** executable (`localBuild.unwrappedProgram`): the fixture must
intercept Nix on PATH. Nix packaging supplies it via `localBuildTestHelper`.
Production uses the wrapper with pinned runtime tools. Without the test variable,
the default scenario uses the independent Rust helper double.

For a network-free real-Nix local-graph regression, with Nix store access:

```sh
UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=/absolute/path/to/native/local-build \
  cargo test --locked source_preparation_resolves_changed_local_graphs_with_real_nix -- --ignored
```

This test was moved from the retired AI engine to source preparation. It reproduces
an obsolete sibling pin/follows failure, then checks current dirty graph resolution,
repeatability, remote-only pruning and unchanged live locks. Outputs are already
realised fixture source paths; no packages or live profiles are built/activated.

## Python contract coverage map

Names below omit the former `test_` prefix. Matrices retain individual scenarios;
combining test entry points does not remove their assertions.

### Eight rebuild identity tests

| Former scenarios | Native replacement |
| --- | --- |
| `unchanged_and_lock_only_dirty_configuration`, `commit_during_build`, `lock_change_during_build`, `dirty_sibling_does_not_gate_approval`, `untracked_configuration_rejected` | `manifest_rejects_changes_after_capture_and_preserves_original_lock`; host rebuild integration also mutates files/commits/locks during checks |
| `dirty_configuration_never_approved_by_later_commit` | `dirty_capture_does_not_become_eligible_after_commit` |
| `native_cli_is_executed_without_interpreter`, `prepare_captures_before_disposable_lock_rewrite` | Native helper protocol fixture requires `--capture-root`; original/resolved-lock and bad-output/failure matrices; packaged empty-environment real-helper validation |

Additional golden tests verify actual Python-produced manifest data and hash bytes,
including Unicode/escaping, sorted keys, symlinks and executable bits. The native
system approval hash has its own independently fixed historical assertion.

### Thirty vendor tests

| Former scenarios | Native replacement |
| --- | --- |
| `atomic_launch_and_failed_build_preserves_current`, `failed_realisation_removes_candidate_not_active_root`, `checksum_failure_is_closed` | Failed-build/receipt matrix; receipt checks and isolated per-tool activation |
| `first_vendor_install_can_rollback_to_bootstrap` | Bootstrap rollback/toggle scenario |
| `targeted_success_is_not_failed_by_an_unrelated_tool` | Separate targeted CLI outcome and aggregate health scenario |
| `abandoned_candidate_root_is_cleaned_on_next_attempt`, `builder_does_not_evaluate_a_flake_or_move_gc_root` | Retention and no-worktree scenarios, strict fake-Nix arguments, plus opt-in real registered-root validation |
| `rollback_remains_held_until_resume` | Rollback/hold/resume scenario and aggregate held-phase matrix |
| `pi_failure_cannot_block_other_tools`, `unrelated_untracked_work_has_no_effect` | Per-tool failure isolation with the host Git directory removed |
| `corrupt_tool_state_does_not_abort_other_updates`, `busy_owner_is_not_overwritten` | Corrupt-state/busy-lock matrix and unchanged active-owner bytes |
| `stale_report_never_updates_or_fails_the_timer`, `network_failure_does_not_refresh_successful_check` | Read-only stale/network-failure scenario |
| `latest_check_is_not_activation_and_no_implicit_downgrade`, `checked_and_activated_times_are_separate` | Check-only/current-link/freshness/downgrade scenario |
| `no_change_skips_build_and_only_pi_depends_on_extensions` | No-change and packaging-input fingerprint invalidation scenario |
| `receipt_and_link_recover_installed_version_without_status` | Receipt/link recovery, including failure after profile publication |
| `bootstrap_stale_and_error_output`, `precedence_and_stale_reporting` | Bootstrap/future/expired/failed state, aggregate available/activated/current/held phases, native JSON status; separate Nix launcher precedence/argument tests |
| `all_github_sources_and_exact_pi_integrity_completion` | All-provider discovery and exact-version registry request assertions |
| `pi_lock_validation_and_existing_integrity`, `pi_registry_completion_rejects_tarball_mismatch`, `pi_rejects_non_registry_dependency_even_in_hashed_lock` | Pi signed-installer matrices, registry-only/no-link rules, exact tarballs, existing/invalid integrity types |
| `github_rejects_wrong_tag_url_and_conflicting_checksums`, `github_rejects_prerelease_and_absent_digest`, `corrupt_checksum_manifest_fails_closed` | GitHub draft/prerelease/tag/URL/digest/checksum/duplicate-asset matrices |
| `stable_version_validation`, `claude_version_and_checksum_required` | Stable-version/SRI and Claude-manifest matrices |
| `subprocess_timeout` | Shared process deadline/descendant cleanup plus whole vendor-job cancellation |

## Retired and retained historical coverage

Old AI tests requiring host-flake evaluation, managed-input lock caches and shared
profile receipts no longer describe the deployed vendor engine. System quarantine
still needs managed-lock comparison, so its malformed/renamed/shared/aliased-node
matrix remains in `manifest.rs`. Local-graph coverage remains in `source_graph.rs`.
System transaction, source trust, process, status and locking cases are retained.

The earlier 0.2 migration consolidated 77 heterogeneous tests into 52 native tests;
that historical target is not applied to this migration. See [MIGRATION.md](MIGRATION.md).
The historical shell helper remains solely for the external `nixos-capture`
consumer; current host tests no longer source it.

Real vendor validation is opt-in and uses the explicit private driver described in
[nix/VENDOR.md](nix/VENDOR.md), never live update services. See
[HOST-HELPERS.md](HOST-HELPERS.md) for migration results and
[QUALITY-REVIEW.md](QUALITY-REVIEW.md) for the subsequent refactor validation.
