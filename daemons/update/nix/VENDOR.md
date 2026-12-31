# Vendor AI tools

Native Rust release discovery/orchestration + direct Nix package builds. No
host flake, local worktree, resident daemon, user npm prefix, or vendor installer is involved.
The packaging recipes currently target this host's **x86_64-linux** platform.

## Release sources and trust

- **Claude:** `downloads.claude.ai/claude-code-releases/latest`, then the exact
  version's manifest and `linux-x64/claude` binary. This is the vendor's latest
  public release channel, not its deliberately delayed `stable` channel; numeric
  prerelease versions are rejected.
- **Codex:** latest non-prerelease GitHub release in `openai/codex`, using the
  complete Linux x86_64 musl package (including its companion host/resources).
- **Antigravity CLI:** Google's `antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json`,
  using the versioned Linux x64 archive in `storage.googleapis.com/antigravity-public/antigravity-cli/`
  and its mandatory SHA-512 checksum. Only stable three-component versions and
  numeric build IDs are accepted. The native executable runs as `agy`; wrappers
  set `AGY_CLI_DISABLE_AUTO_UPDATE=1`, including for the nixpkgs bootstrap. The
  vendor package checks that the opt-out still exists and supplies pinned ripgrep.
  This replaces Gemini's updater/launcher without deleting its old profiles or
  user data. Run `agy` for interactive migration/sign-in; see Google's
  [migration guide](https://antigravity.google/docs/cli/gcli-migration/).
  The CLI is distinct from the Antigravity IDE.
- **Pi:** latest non-prerelease GitHub release in `earendil-works/pi`, using its
  official installer package.json/package-lock.json. Missing workspace integrity
  fields are filled from the npm registry for the **exact locked version**.
  Nix imports that lock and installs published npm content offline with lifecycle
  scripts disabled. No source build or guessed dependency hash is necessary.
- **T3:** latest non-prerelease GitHub release in `pingdotgg/t3code`, using its
  Linux x64 CLI archive and amd64 desktop deb. The desktop's self-updater is
  disabled, and its setuid sandbox helper is removed (normal user-namespace
  sandboxing remains enabled; the launcher does not pass `--no-sandbox`).

GitHub asset SHA-256 digests, Claude's platform checksum and Antigravity's SHA-512
checksum are mandatory.
Separately published SHA256SUMS entries are cross-checked where available; Nix
verifies actual downloads against the recorded hashes. Pi dependencies additionally
require registry integrity hashes. This trusts the official HTTPS release/registry
accounts; it is not an independent publisher-signature/provenance verification
system. Compromise of a vendor account remains a supply-chain risk. Do not
interpret automatically recorded hashes as independent approval of vendor code.

The immutable worker configuration contains the packaging nixpkgs store path,
recipe and deployed Pi extension snapshot. Updating vendor versions needs no OS
rebuild. Updating those packaging inputs or the deployed extensions does require
rebuilding the configuration. Only Pi's build identity includes its extensions.
No secrets or provider requests are needed for release discovery or smoke tests.

## State and activation

`/var/lib/nixos-ai-tools/vendor/<tool>/` contains:

- `status.json`: detected release/version, last successful metadata check,
  attempt/finish timestamps, phase and error.
- `generations/<id>/release.json`: exact requested versions, source URLs and hashes.
- `generations/<id>/build.json`: release/recipe/support-input identity.
- `generations/<id>/profile`: **stationary Nix indirect GC root** for a successful
  build. Smoke checks and Pi compatibility checks are part of that derivation.
- `current`, `previous`: atomically replaced symlinks to those profile roots.
- `hold.json`: explicit pause after rollback; only `resume` removes it.

The package itself embeds its release receipt. Status reads the installed version
from the active package, not optimistic metadata written before activation.
Successful release checks and successful installations are separate facts. A
failed download/build/test never replaces `current`. Root-owned per-tool locks
serialize updates and rollback. New launches follow `current`; existing processes
are neither signalled nor restarted.

Activation retains the previous generation. Other generations and interrupted
candidates are pruned under the tool lock; their store paths are reclaimed by the
normal Nix GC. The old shared `/var/lib/nixos-ai-tools/current` is never modified
or removed by this updater, and remains available as a bootstrap fallback.

`ai-tools rollback TOOL` restores the previous profile and holds that tool, so the
next timer cannot immediately reinstall the rejected release. On the first vendor
installation, rollback can return to the retained legacy/system bootstrap instead.
`ai-tools resume TOOL`, followed by `ai-tools update TOOL`, releases the hold and retries. Automatic
downgrades are refused. No automatic rollback after a later runtime failure is
attempted: launch smoke tests cannot prove every provider or UI feature works.

Detailed state is available through `ai-tools status [--json]`; text timestamps
are Unix seconds. JSON field names and timestamp units are preserved. Shelllist continues
to consume the bounded schema-v1 aggregate records under
`/var/lib/nixos-delayed-updates-v2/jobs/`; boot/PID/start identity is preserved.
A failure in one tool does not prevent any other tool's build/activation.

## Tests and deployment

Fast native policy/transaction tests (from the update-daemon checkout):

```sh
cargo test --locked
```

The suite runs during the packaged worker build (`updater-state` in the host).
`vendor-ai-tools` separately checks all seven launchers, argument forwarding and
vendor/legacy/bootstrap precedence. Packaged commands are tested with an empty
environment/missing PATH. Coverage includes failure isolation, unrelated untracked
files, checksum/version rejection, activation, rollback holds, retained roots,
stale checks, no-change builds, process cleanup and loopback TLS boundaries.
Antigravity coverage includes stable-version/checksum/URL/platform/build-ID rejection,
check-only discovery, isolated failed builds, activation, rollback holds and resume.
Host validation still uses `local-build check /etc/nixos`.

Real vendor builds can be tested **without evaluating the host flake or activating
anything** by discovering a manifest into a temporary directory and invoking:

```sh
nix-build nix/vendor-package.nix \
  --argstr nixpkgs /nix/store/EXISTING-PINNED-NIXPKGS-SOURCE \
  --argstr manifestFile /absolute/path/to/release.json \
  --argstr piExtensions /etc/nixos/config/pi \
  --out-link /tmp/vendor-tool-result
```

Do not invent hashes: manifests must come from native vendor discovery. The
production CLI has no `--config` switch. For an isolated end-to-end test, use the
package's **test-only** `testDriver` and `testConfig` passthru:

1. Copy the driver to a private temporary directory as `worker`; create its
   `worker.effect.json` with `{"root":"/absolute/private/directory","role":"worker"}`.
2. Copy the configuration template to `config.json`. Replace every source/state/
   system-profile/deployment-lock path with paths inside that private directory.
   Retain immutable packaging inputs, runtime PATH and CA bundle. Set bootstrap
   paths to isolated, explicitly GC-rooted fallbacks (or an empty map), and username
   to a nonexistent fixture user to prevent desktop notifications.
3. Run `worker ai-tools update TOOL`, then `worker ai-tools status --json`.
   Do not create `metadata.json`: that file selects the offline fixture transport.
4. Inspect receipts and stationary GC roots; exercise `rollback`/`resume` only on
   these temporary profiles. Delete temporary generation/bootstrap roots afterwards.

The driver is not part of the production output or PATH and has no elevated
privileges. Default tests do not use real vendors or build real packages. Opt-in
validation performs real downloads/builds but never touches live tool profiles.

Deploy with `rebuild`. Start a fresh login session for the new launcher PATH; then
`sudo systemctl start nixos-ai-tools-update.service`. Existing sessions continue
using their original executable. Packaging maintenance should preserve the
per-tool failure boundary, not add host flake/worktree checks back into this path.

### Antigravity CLI integration validation

- Native tests and Clippy passed; host flake evaluation and packaged launcher tests passed.
- Official HTTPS discovery and SHA-512-verified Nix build passed for **1.3.5**,
  including sandboxed `--version`/`--help` checks and the self-update opt-out guard.
- Pinned nixpkgs bootstrap **1.1.13** built and passed its version check.
- Isolated activation, no-change update, bootstrap rollback/hold/resume and
  empty-PATH launch passed. No live tool profiles or NixOS generation were changed.
- Provider authentication, first-launch data migration and model requests remain
  user-managed and were not tested.

### Historical Gemini integration validation (replaced by Antigravity CLI)

- Native tests and Clippy passed; host flake evaluation and packaged launcher tests passed.
- Native HTTPS discovery, hash-verified Nix build and sandboxed `--version`/`--help`
  checks passed for Gemini **0.64.0**, including pinned ripgrep and disabled CLI updates.
- Isolated activation, rollback/hold/resume, no-change update and empty-PATH launch passed.
- No production profile was activated. Provider authentication and interactive
  model requests were not tested.

### Original Python implementation validation (2026-09-30)

Historical results below refer to the former host implementation. Native migration
results and limitations are recorded in [HOST-HELPERS.md](../HOST-HELPERS.md).

- Offline regression suite and packaged empty-PATH runtime check passed.
- `local-build check /etc/nixos` passed, including host configuration evaluation.
  A final rerun was subsequently blocked by newly untracked
  `acceptance/profile.py` and `acceptance/resource-budgets.json` in the unrelated
  `ts-react-quality-lens` worktree. Those files were left untouched; the final
  isolated updater tests/builds still passed with that worktree present.
- Real vendor discovery, Nix packaging and sandboxed smoke checks passed for
  Claude **2.1.285**, Codex **0.159.2**, Pi **0.99.1** and T3 **0.0.44**.
- Pi **0.99.1** passed the deployed extension typecheck and retention tests.
- Real isolated activation, bootstrap rollback/hold/resume, per-tool launches,
  registered GC roots and no-change checks passed using temporary state paths.
- Packaged release discovery also passed with an empty environment/missing PATH.

No production profile or NixOS generation was activated during these tests.
Provider-authenticated requests and a full interactive T3 desktop session were
not exercised; smoke tests are intentionally not an end-to-end product guarantee.
