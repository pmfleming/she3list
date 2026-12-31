# System observation reader qualification — 2026-11-11

The old same-process test did not exercise root-owned Turso coordination from a
user session. A readonly connection still needs writable `-tshm`, explaining the
history permission error and unavailable system job/release observations.

The new regression keeps a writer alive with committed WAL data. Its client is a
separate process with UID/GID 65534; each request is served by a fresh UID 0
process. The direct client database open fails, but the actual authenticated
socket client receives history, jobs and releases. Database contents and file
ownership/modes are preserved. The test also runs with the fixture filesystem
mounted read-only and only `-tshm` writable. It asserts the database and WAL
cannot be opened for writing even by the reader's UID.

This was executed successfully in private Linux user and mount namespaces using
the account's existing subordinate UID/GID mapping. It required no sudo or live
system changes. UID 0 here is namespace root, not host root. The test covers
process, UID and mount boundaries; it does not claim live systemd activation.

## Executed checks

- `cargo test -p shelllist-update-store -p shelllist-update-session -p update-worker --lib`:
  **105 passed** (15 store, 61 session, 29 worker). Four opt-in tests skipped:
  three existing resource probes and the cross-UID test executed separately below.
- Cross-UID/mount regression: **passed**, including separate reader processes,
  root peer authentication, committed WAL visibility and failed direct access.
- Protocol coverage rejects unsupported/trailing requests, absent or non-root
  servers, oversized/truncated/wrong-version replies, explicit errors and stalled
  connections. Missing and empty namespaces remain distinct; corruption fails
  authoritatively. Private `-tshm` mode and symlink substitution are checked.
- Clippy across all targets of those three packages with `-D warnings`: passed.
- Rust formatting, Nix formatting and Git whitespace checks: passed.
- NixOS module evaluation against a snapshot of the current local input graph:
  socket activation and hardened service configuration evaluate successfully.

To repeat the boundary regression, first build the test executable as the normal
user with `cargo test -p shelllist-update-store --lib --no-run`. Set
`store_test_binary` to the executable path printed by Cargo, then run:

```sh
OBSERVATION_TEST_PARENT_USER=$(readlink /proc/self/ns/user) \
OBSERVATION_TEST_PARENT_MNT=$(readlink /proc/self/ns/mnt) \
unshare --user --map-auto --map-root-user --mount \
  env OBSERVATION_TEST_READONLY=1 "$store_test_binary" \
  --exact public::tests::cross_uid_reader --ignored --nocapture
```

The test uses public temporary fixture parents rather than the dev shell's
potentially private TMPDIR, and checks namespace separation before mounting.
Fixture mounts and files are removed at completion. Systems without subordinate
UID mappings need a suitable isolated test environment; do not weaken live file
permissions to substitute for the test.

## Deployment boundary

The live service has not been installed or restarted, and the existing database
has not been modified. A coordinated normal `rebuild` must deploy the system
socket, reader executable and matching worker/session clients. That workflow
also handles the other pending version-provenance UI changes. No full NixOS
package build, activation or live panel acceptance is claimed here.

The privileged endpoint exposes only the three operations in
[the executable contract](../contracts/observation-reader.md). User-private
manual history, logs and notification bookkeeping retain their existing paths.
