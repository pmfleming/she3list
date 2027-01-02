# update-daemon

Two programs that know about updates, and only one of them may change anything:

- **`update-daemon`** runs for as long as the session and as the person. It reads, tells who
  watches, hands over notifications, and passes on what a person asks of root.
- **`update-worker`** is started by systemd or by that daemon, does one thing and ends. As
  root it checks, builds, installs and puts right; `update-worker read` runs as the person and
  changes nothing.

Nix supplies configuration, paths, packaging inputs and CA trust; no caller can name any.

## The sockets

Nothing that our programs say to each other is JSON. The types are in
[`api/update`](../../api/update/src/lib.rs), a table for each, and
[how both sides behave](../../framework/contracts/socket-connection.md) is with the framework.

| Socket | Who answers | Who may ask | Table |
|---|---|---|---|
| `$XDG_RUNTIME_DIR/update-daemon.sock` | `update-daemon daemon` | the same person | `session` |
| a connection that is handed over at the start | `update-worker read` | whoever started it | `reader` |
| `/run/nixos-update-observations.sock` | `update-observation-reader`, root | everybody on this computer | `observations` |
| `/run/nixos-update-actions.sock` | `update-worker action-service`, root | the person whose system it is, and root | `actions` |
| `/run/nixos-package-policy.sock` | `update-worker policy-service`, root | the person whose system it is, and root | `policy` |

For each connection to one of root's sockets systemd starts a program. Whoever asks there
checks first that root is at the other end, and [`may_ask`](src/connection.rs) decides for all
three who may ask, from the uid that the kernel gives with the connection. Anybody else who
wants to change something hears `NotYours`. Root looks at everything again, whatever the
caller has seen: a plan that is not pending any more is refused with `NotStarted::Changed`.

"Update" and "Reboot" need one confirmation of the person and no password. That one is
between the person and the shell: **root cannot tell a confirmed press from a bare call by any
other program of the same person.** So the confirmation protects against a slip, and not
against a program. And a connection that somebody hands on carries the uid of whoever
opened it, not of who uses it.

All ends are one build. An update itself restarts neither the shell nor a daemon, so **between
an installation that changed the api and the restart** the session is older than root's
programs, and nothing of root can be asked. (After one that did not change it, root answers as
before, and looks at everything before a restart.) Then the state says one thing,
`awaits_restart`: an update was installed, and the rest is known again after the restart. The
overview, the history and a log that is asked for say the same, and no error is shown for it.

"Reboot" works all the same: `update-daemon` asks the session manager of the system, as the
power menu does, and the answer says which of the two did it (`BegunBy`). Before that its own
worker looks at what root would look at (`reader::MayRestart`): while a rebuild or an update
runs, where one was cut short, and where the next start would be of another system, the answer
is no, in the words of root. Where nobody can say it, it is no too. A program that blocks the
restart, or another person who is at the computer, is also a no.

**An installation that was cut short** is not hidden behind the restart: the overview is then
the usual one, with `pending_transaction` and the problems. It cannot be recovered from a
session that is older than root, but from one that was begun after it. Where nobody can read
whether one was cut short, it counts as that, and the errors of the report say why.

`update-daemon.service` belongs to `graphical-session.target`, and nothing else starts it:
there is no name on D-Bus and no tray icon. [What it reads](docs/reading.md) has the limits
and the meaning of a history query. A second daemon ends before it has told anybody anything.

### When something is built

A check runs by itself once a day and builds nothing. Building begins with "Update". Two
settings of the person change that. Both are off until somebody turns them on:

| `BuildSettings` | On |
|---|---|
| `in_background` | What is pending is built after a check, and not installed. It waits for mains power and begins when that comes |
| `on_battery` | Nothing waits for mains power, and "Update" gives no warning |

`session::SetBuilds` changes them, for the person whose system it is. `UpdateState` says what
they are, and so does `reader::Report`. Root keeps them in its ledger, as two words and not as
JSON.

**Who turns `in_background` off while the computer builds by itself is asked first**, because
that stops the build. Root refuses with `NotSaved::BuildRuns` and changes nothing. The panel
then says "This will stop the background build that is running.", with Continue and Cancel. It
is a guard and not a save button: where no such build runs, the setting is off at once.
Continue asks again with `StopWarning::Accepted`: root writes that it is off, tells systemd to
stop the build, and answers with `stops`. Cancel asks nothing. Both are decided under one lock,
which a build takes too before it begins, so none begins in between.

| | |
|---|---|
| The build has ended before Continue | The setting is off, `stops` is false, and the build stays built |
| systemd does not take the stop | `NotSaved::NotStopped`, and the setting stays as it was |
| Root's program is ended between the two, or its time is over, also while it asks systemd | The setting is off, and the answer is that nobody knows (`Unknown::Unconfirmed`), or there is none. Whoever asks again has the build stopped, without another warning |
| A build was killed, or went with the power of the computer | It is no build that runs: who turns it off gets no warning, and `background` says `stopped` from then on |
| An update that a person began | It is no build in the background: nobody is warned of it, and it is not stopped |
| A build that waits for mains power | It has not begun, so there is no warning, and it does not begin |

`StopWarning` and the `PowerWarning` of a press are two types: one is worth nothing for the
other.

**For the panel:** where `builds` says that `in_background` is off and `background` says `begun`,
a stop is still owed, or the build is just ending. Both are in one answer, `UpdateState`, which
`session::Refresh` gives and `session::Changed` tells to who watches. Whoever shows the switch
asks again by itself then, with the `StopWarning::Accepted` that the person has given already:
a switch that is off offers nothing to press. It does no harm where the build ends anyway.

[`may_build`](src/building.rs) is the one place that decides:

| | On mains power | On battery, `on_battery` on | On battery, off | Nobody can say |
|---|---|---|---|---|
| "Update" | begins | begins | `NotStarted::NotOnMains`, unless the press says that the person has seen the warning | as on battery |
| By itself | begins | begins | waits | as on battery |

Root asks for the power itself, when the press arrives: systemd for mains power or battery, and
UPower for whether the battery is low. Mains power counts only where UPower answers too.
**Where nobody can say, that is taken for the battery.** So without UPower:

| | |
|---|---|
| "Update" | warns first, unless `on_battery` is on, and begins after the warning |
| By itself | begins where `on_battery` is on. Else it waits for an answer, for ten minutes, and UPower when it has started, each check and mains power when it comes let it look again |
| A build that runs | goes on, by hand or by itself: only a low battery stops it, and nobody says that it is low. When UPower is back and says so, it is stopped |

The journal says it once when nobody can say, and once when that is over. The report has it as
`Power::Unknown` and `Battery::Unknown`. The module turns UPower on, and a configuration can
turn it off again: then everything above is as without UPower.

**A low battery** stops a build that runs on it, whoever began it and whatever was chosen, and
none begins: a press is refused with `NotStarted::BatteryLow`, also after the warning. Low is
what UPower calls low. The process of the build listens to it ([`battery`](src/battery.rs)).
The build ends as it does when somebody cancels it. It is no failure: it is written down as
`battery-low`, a notification says so, and nothing was installed. What was begun by hand can be
pressed again, and what the computer began by itself begins again with mains power. An
installation is never stopped for this.

`nixos-update-build.service` begins what the computer builds by itself. It is started after
each check, of the timer and by hand, also after one that failed in part: what the check did
find is pending all the same. It is started by udev when mains power comes, by UPower when that
has started, and by root when `in_background` is turned on. An attempt to start UPower that
fails starts nothing. Each time it asks `may_build`.
What became of the last one is in the state of the session (`background`): begun, built, failed
and why, stopped for the battery (`battery-low`), or stopped by the person (`stopped`).

**A plan that failed is not tried again by itself**: the next build by itself is that of another
plan, and "Update" builds this one whenever it is pressed. One that was built is not built again
either. One that the person stopped begins again when `in_background` is turned on again, and
one that was begun and has no end, because the computer went off, begins again by itself.

### The JSON that is left

`clippy.toml` closes all four crates to more of it. Each module that has some says in an
`expect` who dictates it.

| What | Where | Goes with |
|---|---|---|
| `flake.lock`, what `nix` prints, the configuration and the manifests that Nix writes or reads | `cli.rs`, `deployed.rs`, `upstream.rs`, `update.rs`, `availability.rs`, `generations.rs`, `locks.rs`, `package_plan.rs`, `source.rs`, `status/inputs.rs`, `application_releases/inventory.rs`, `vendor/` | stays: Nix has it so |
| What `systemctl` prints | `status.rs` | stays: systemd has it so |
| The release lists of GitHub, GNOME, Google, kernel.org, npm and the vendors | `application_releases/`, `vendor/discovery.rs` | stays: they have it so |
| Root's journals: `transaction.json`, `rollback.json`, `approval.json`, `update/attempt.json`, `hold.json` | `fs.rs` | stays, as decided: read and written through their types only |
| When each version was seen first: `packages/availability.json`, `packages/inputs.json` | `fs.rs` | state into the store. `store.reader(ReadOnly { .. })` answers `OwnedElsewhere` for what another process owns, so the session could not read it there |
| `pending.json`, `check.json`, `packages/policy.json`, the status and the receipts of the AI tools, `transitions.json` | `fs.rs` | state into the store |
| `jobs/<lane>.json`, which only the tests of the rebuild scripts read | `shelllist-update-status` | state into the store |
| The rows of `updates-turso-v1.db` and of `update-session-turso-v1.db` | `shelllist-update-status`, `-store`, `application_releases`, `-session/updates/desktop.rs` | state into the store |
| The source manifest, the plan and the reports of the rebuild scripts | `manifest.rs`, `encoding.rs`, `source.rs`, `tree.rs`, `cli.rs`, `-session/updates/manual.rs` | the scripts become a command |
| A notification on its way to the bar, over D-Bus | `-session/notification.rs` | job 7, when `bar` moves |

What earlier versions left on the disk stays there untouched and nothing reads it:
`history/*.json`, `application-releases.json`, `update-delivery.json`, `delayed/readiness.json`.

## Development storage

Cleanup is owned by the independent Rust storage-daemon. Automatic cleanup is off until it
is switched on there.
See [development storage](../BUILD-CACHE.md). The update worker retains ownership
of vendor installations, generations and rollback roots.

## Commands and privileges

```text
update-worker status                                # what a person reads in a terminal
update-worker read                                  # for update-daemon, over its connection
update-worker source preflight ROOT
update-worker source prepare ROOT DESTINATION MANIFEST
update-worker source verify ROOT MANIFEST
update-worker check-all [daily]
update-worker build-pending                         # builds where that was chosen, installs nothing
update-worker update PLAN
update-worker recover
update-worker approve-current /absolute/successful-rebuild-manifest
update-worker ai-update
update-worker ai-stale
update-worker check-applications
update-worker check-packages
update-worker check-runtime

ai-tools update|check [claude|codex|antigravity|pi|t3|all]
ai-tools rollback TOOL
ai-tools resume TOOL
ai-tools retry TOOL
ai-tools stale
ai-tools status
```

Source operations are **unprivileged** and reject direct root invocation. Status,
help/version and runtime probing are also unprivileged; mutations require root.
`delayed-nixos-update` remains an alias for rebuild compatibility. `ai-update` and
`ai-stale` now invoke the independent vendor engine, not the retired host-flake AI
updater. `ai-tools check` discovers releases without building or activating them.

See [update operations](UPDATE-OPERATIONS.md) for failed-input suppression,
manual retries, baseline diagnostics, status history and incident notifications.
Read-only rebuild telemetry follows the user's `XDG_STATE_HOME`. Manual history
imports accept diagnostic reports up to 512 KiB each (within the 16 MiB ledger
limit), rather than applying the compact public status record's 64 KiB limit.
The database stores only consumed report fields; full build/copy diagnostics
remain unchanged in the private JSONL ledger.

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

The worker's jobs end by themselves and are not started again. The session service
`update-daemon.service` is: after an error it is started again for as long as it takes, with
waits that grow from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).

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

Runs, phases, times and bounded error texts are rows of `updates-turso-v1.db`, with the
identity of boot and process. Detailed per-tool status is available with `ai-tools status`.

The report additionally observes the
configured local Git repository (not a machine-wide inventory). Its 750 ms read
compares cached tracking refs, suppresses lazy fetching/optional index writes,
and fences concurrent changes. Shallow graphs and absent upstreams leave distance
unknown. Local observation time is not a remote-check timestamp; status never
fetches or pulls. AI tool status recomputes installed-versus-latest-known comparison
from the installed receipt, version and packaging fingerprint rather than trusting
a saved comparison field. Current/newer/ahead/rebuild/unknown, stale discovery,
holds and execution phase remain separate. Neither application releases nor
exact system release distance are inferred from successful update jobs.

The `applications` of the report are read from `etc/shelllist/application-inventory.json`
of the resolved active system, not mutable `/etc` or the next-boot profile.
The host generates schema-v1 `{packages: [{scope, name, version}]}` metadata from
NixOS and Home Manager package declarations; unknown versions are `null`. This is
not a live vendor/profile inventory, proof of home activation or an upstream
release check. Reads resolve NixOS etc symlinks, require a regular file, cap input
at 1 MiB/4096 entries and publish at most 512 sorted unique entries plus the total.
Missing, malformed or oversized manifests report unavailable independently of
system/tools/history. No evaluation, build, network or mutation occurs during status.

`reader::Software` has only this inventory and the managed-tool receipts, for the
catalog of app-daemon, which asks update-daemon for it. It performs no system
command, release check or installation. The host inventory additionally supplies
the exact `store_path`, reviewed `desktop_ids`, a package-only `kind`
(`command-line`, `system`, or `local-helper`), and optional `vendor_tool` identity.
The worker validates and preserves these fields. app-daemon owns catalog storage,
desktop identity joins and user category preferences; the worker remains the owner
of update observations and operations. Deploy the inventory, worker, app-daemon
and Shelllist together. Existing release coverage is not expanded by identity
mapping, and unsupported upstream versions remain unknown.

Packages may additionally declare an explicit `release_source`: a
`{"provider":"github","repo":"owner/project","tag_prefix":"v"}` stable-release
identity, `{"provider":"chrome-stable"}` (Linux),
`{"provider":"vscode-stable"}` (Linux x64),
`{"provider":"archive","project":"acl"}`, or
`{"provider":"gnome","project":"adwaita-icon-theme"}`. Names/homepages are never guessed into
sources. Unknown providers/invalid identities reject the manifest. GitHub's
`releases/latest` must report a non-draft, non-prerelease tag with the configured
prefix; no tag sorting or Nix-target substitution is performed. Chrome uses
Chromium Dash's Linux Stable release and VS Code its stable update metadata.

Archive identities are allowlisted in `src/application_releases/catalogue.rs`:
ACL/attr use Savannah, libfido2 uses Yubico's official release archive (its GitHub
repository publishes no release objects), and selected GNU tools use ftp.gnu.org.
Only exact project archive links with numeric release versions participate;
signatures, unrelated projects, paths, lettered prereleases and patches do not.
Versions are ordered by numeric components, not lexically. GNOME's schema-v4
catalogue covers Adwaita icons and GNOME Keyring; candidates require a matching
source archive and exclude legacy odd-minor/.90+ development series as well as
modern alpha/beta/rc releases. Malformed/empty catalogues fail the check and retain
last-known evidence. These providers share all existing transport/cache bounds.
No arbitrary catalogue URLs or runtime-discovered package identities are accepted.
Bash is deliberately unmapped because its base tarball omits later patchlevels.

The separate root-only **`check-applications`** command reads these sources over
bounded HTTPS and caches metadata in the
database of the worker. It never runs a package manager, build, installer,
activation, Git fetch or desktop command. A separate nonblocking lock returns 75
on collision. Up to 32 distinct-source requests run sequentially per invocation,
10 seconds each and five minutes overall; metadata is capped at 2 MB and the
cache at 512 KiB/512 source entries. Fresh successes are reused for six hours;
failures retry after an hour. Oldest/unattempted sources go first to avoid
starvation, with system/home duplicates sharing a request. HTTPS uses the embedded
CA bundle and no proxy or credentials. Existing HTTPS-only redirect bounds apply.

Each package has a `release`, or none, with `version`, authoritative
`source` URL, `checked_at`, `attempted_at`, `stale` and `error`. Missing sources stay
null; configured-but-unchecked versions/timestamps stay null. Failures retain the
last successful version/timestamp with stale/error evidence. Expired or future
check timestamps are stale. Source identity, not package name or generation,
controls reuse: changing a source cannot inherit another project's version.
Malformed/oversized/symlink caches leave local versions readable but release
values unavailable; only a real check may replace the cache. Cancellation retains
completed atomic observations without publishing an interrupted read as success.

The `kernel-stable` provider reads `https://www.kernel.org/releases.json` and
validates `latest_stable.version` against a matching non-EOL stable/final-mainline
entry. RCs and linux-next are excluded. This is the newest upstream stable release,
not necessarily the latest patch for the installed LTS branch or the host's Nix
target. The host inventories its selected kernel as `linux`; installed package
metadata is from the active generation, not evidence of the running kernel.
Shelllist's System tab shows this and Hyprland beside their cached stable releases.

The host's `modules/application-inventory.nix` owns reviewed source mappings and
the `nixos-update-application-releases` service/timer (ten minutes after boot,
then hourly with jitter). The expanded mappings cover common desktop tools and
GNU utilities as well as the original vendor sources. Initial population may span
multiple hourly runs because the 32-request budget is unchanged; unqueried sources
are prioritized over refreshes. Unsupported packages remain unknown; add a reviewed
mapping or `passthru.shelllistReleaseSource`, not a guessed version. The timer
only starts after normal deployment/activation. This job uses its own cache and
systemd journal, not deployment history or approval/readiness state. Deploy the
worker and host inventory together when adding provider types (older workers
reject unknown providers). Native
offline fixtures cover sources, caching, fairness, failures, cancellation and
read-only status. Separate public-response probes verified the current GitHub
(cli/cli), Chrome and VS Code response shapes; these do not establish the
scheduled worker's post-deployment acceptance.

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
measurement record.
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
install, invoke or test it.
