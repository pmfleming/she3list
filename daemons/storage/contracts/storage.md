# Storage ownership and API

`storage-daemon` is the user-owned Rust inventory and cleanup service. QML owns
presentation and drafts. Cargo uses the current sibling daemon-framework; Nix
validation uses its `tools/local-build` snapshot graph.

The session bus is `org.laufan.StorageDaemon`, path `/org/laufan/StorageDaemon`,
interface `org.laufan.StorageDaemon1`. `Call(method, paramsJson)` returns the shared
`storage-api` v1 envelope. The framework JSONL bridge is `storage-daemon client`.
There are no event streams. The open panel polls cached state; polling never scans
or deletes. Bus admission limits requests to 1 MiB, replies/state to 16 MiB and
concurrent callers to 16. Methods reject unknown parameters.

| Method | Parameters | Effect |
| --- | --- | --- |
| storage.getState | `{}` | Cached inventory, policy, history, busy/error, shutdown preview, live free space, advisories, capabilities |
| storage.scan | `{}` | Accept a bounded background inventory |
| storage.clean | `{revision, owners?}` | Clean the matching preview, or only the named owners' part of it; revalidate every candidate |
| storage.cancel | `{}` | Cooperative stop, retaining partial results |
| storage.setPolicy | Complete policy | Persist changed policy and replan the measured inventory with a new preview revision |

`storage.clean` parameters:

| Parameter | Type | Meaning |
| --- | --- | --- |
| `revision` | string, required | The reviewed preview's `snapshot.revision` |
| `owners` | array of absolute paths, optional | Candidate `project` values. Only these owners' selected candidates, and their agent sessions (see below), are removed and only their interrupted removals are finished; every other owner's interrupted marker is kept exactly as it was. Absent (or null) means every owner except agent sessions |

The request is checked before it is accepted, under the operation lock and
against the persisted preview and policy, not the view the panel last polled
(an external inventory can replace the preview between polls). Refusals:
"Preview changed; scan and review again" (the revision is not the persisted
one), "No owners named" (an empty list), "Too many owners" (more than 8,192),
"Unknown owner <path>" (no candidate in that preview has this `project`),
"Storage operation is running" / "Another storage inventory or cleanup is
running", and unknown parameters.

One operation runs at a time. The daemon, scheduled inventory, `tend` and the
shutdown worker share a nonblocking filesystem lock. Closing the panel does not abandon accepted
work. Cancellation is an explicit same-user operation; it is not rollback.
Interrupted cleanup is recovered into bounded history with a lower-bound warning.
The session daemon starts while an external operation holds the lock, reports
external work as busy and defers checkpoint recovery until that lock is free.
`busy` is empty when idle, `scan` or `cleanup` for the daemon's own operation,
and for another process holding the lock `external inventory` (the scheduled
inventory, `storage-daemon scan`, or `tend` measuring) or `external cleanup`
(shutdown, or `tend` removing). The holder says which in `activity.json` in
the state directory, written after it takes the lock, rewritten when `tend`
moves between measuring and removing, and removed before the lock is
released; the daemon reads it only while the lock is held elsewhere, never
waits for it and never sets it aside. When it is missing (the moment after
the lock is taken, a full disk, an older holder) or unreadable, `busy` is
`external inventory or cleanup`.

`capabilities` is an array of short names for what this daemon supports, so a
client never infers a feature from an unrelated key; names are only added,
and a daemon older than the key has none. `owners`: `storage.clean` takes
`owners`. `agent-scratch`: agent sessions are candidates. `auto`: the policy
has `auto_enabled`, `min_free_gib` and `target_free_gib`, and `live` is
reported. `units`: the policy has `units_enabled` and `unit_retention_days`,
and Cargo profiles have bands. `advisories`: `advisories` is reported.
`observed`: usage rows have `measured_at` and `remainder`, and the snapshot
has `observed` and `filesystem_used`.
Scheduled inventory yields successfully to existing work. Manual cleanup holds
one lock through deletion and its refresh scan. Unchanged policy saves are no-ops;
changed policies retain measurement identities for shutdown and reject old manual
preview revisions. Temporary scan-time activity is rechecked by unattended cleanup;
structural/source protection remains final until a fresh scan.
State, the operation lock included, lives in `<home>/.local/state/storage-daemon`,
the only directory the units may write, unless the configuration names an
absolute `state_directory` (no `..`): an inventory of the real roots can then
run beside the installed daemon without touching its state.

Every cleanup has one trigger, recorded as its history row's `trigger`: `manual`,
`shutdown`, `pressure` or `housekeeping`. Manual cleanup removes only what is
still selected in the reviewed preview, plus the agent sessions it names. The
unattended triggers never touch an agent session. The unattended triggers plan from the
measured candidates themselves, never from a manual selection, and recheck locks
and tools at removal instead of honoring scan-time activity. Shutdown needs
`shutdown_enabled`; pressure and housekeeping need `auto_enabled`. Removal time
limits: manual 300 s, shutdown 45 s, pressure and housekeeping 600 s.

Plans take the live available bytes of the filesystem holding home (a scan's own
reading for its preview, a fresh one for a policy change or a cleanup), never a
snapshot's. Under pressure (every pressure run, and the manual preview while live
available space is below `min_free_gib`) further cold candidates are selected
after age and budgets, oldest last use first, until available plus selected
bytes reaches `target_free_gib`, with the reason "Disk space low". Warm, pinned,
protected and in-use candidates and log batches are never selected by space; such
a selection is refused at removal only when it is warm again. A pressure run
rechecks actual available space before each candidate, stops once it reaches the
target and goes on past candidates it skips. The projection credits a
candidate's bytes before removal rechecks it, so once the selection is done a
pressure run still short of the target goes on down every other candidate free
space may select by the same rules, oldest last use first, until actual
available space reaches the target or the candidates or its time run out (a
profile whose band is selected is left to the band). Unknown free space is never
pressure: nothing is selected by space and a pressure run stops. Shutdown and
housekeeping never select by space.

`live` is `{total, used, available}` in bytes for the filesystem holding home, read
at every `storage.getState` (null when it cannot be read). `used` is `blocks −
bfree`, reserved blocks included; `available` is what the user can still write.
It sits beside `snapshot`, not in it: the panel caches the snapshot by revision,
and the snapshot's `filesystem_*` fields are from its scan.

`advisories` is read-only advice about storage this daemon measures but never
deletes, as the cached snapshot's scan found it (every scan computes it and
saves it with the snapshot; `storage.getState` only shows it, beside
`snapshot` rather than in it, and is an empty array before the first scan or
when nothing could be read, never an error). Each advisory is one row with one
figure: `{kind, subject, count, bytes, details, partial}`, where `kind` says
what it is about, `subject` which part of it (machine-readable), `count` how
many, `bytes` how large or null when not measured, `details` at most 8
`{subject, count, bytes}` parts, most first (ties by subject), and `partial`
that not everything was read. Later advisories keep this shape.

Kind `nix-gc-roots`: the symlinks in `/nix/var/nix/gcroots/auto`, each naming
a root's location (a `result` link, an `--out-link`). Only those links and an
`lstat` of each location are read; never the store or a closure, so `bytes`
is null. At most 100,000 links are read, the rest are left out and every
advisory of the kind is `partial`; anything but a symlink is not a root and is
not counted. One advisory per group that has roots, in this order, `subject`:
- `workspace`: under a configured workspace root (the innermost one); details
  by the project directory directly beneath that root;
- `tmp`: under `/tmp`; details by the directory directly beneath it;
- `home`: elsewhere in home; details by the directory directly beneath home;
- `elsewhere`: anywhere else; details by the top-level directory;
- `dangling`: the location no longer exists (or lies below a file); Nix
  drops such a root at its next collection; details by where it was, as above;
- `unreadable`: the link or its location could not be read (`EACCES`);
  details as above, or the auto directory itself.

`shutdown_preview` is `{bytes, candidates}` for what the armed shutdown cleanup
would select now from the measured candidates, or null when shutdown cleanup is
off or nothing is measured. It can exceed the manual preview: ages are current
and scan-time activity does not hold a candidate back. History runs carry
`timed_out` (the time limit expired, as opposed to a cancellation) and `error` (an
unattended attempt that could not run; nothing was deleted). A run's `details`
are at most 64 notes, the first ones; when it noted more, the last line is
"N more notes not shown" in place of the N it left out, so no skip goes
unmentioned. A shutdown attempt
is recorded when the state directory is reachable and no other operation holds
the lock, a `tend` attempt when it holds the lock and was not stopped; a
configuration that cannot be loaded leaves no record. Unattended runs that found
nothing to do (an idle pressure run notes only "Nothing left to clean") keep one
history row per trigger among the newest idle rows, with the latest time.

Inventory counts allocated blocks of files and directories and counts every inode
once across roots: a tree reached again from another root (an observation root
over a workspace or a shared cache) is skipped by its root identity, and only
files with other hard links are remembered by device/inode. Candidates are
measured by a streaming walk that keeps nothing per entry and shares its sorted
traversal and fingerprint encoder with the walk cleanup revalidates against.
Limits: 4,096 candidates, 2,000,000 entries per candidate, 5,000,000 discovery
entries and 300 seconds per inventory before observation roots (below). A
directory is listed only as far as the remaining entry budget can visit, so one
huge directory cannot exhaust memory. Usage can be partial (permissions,
mounts, time or entry limits). Cleanup
recognizes Cargo profiles by their lock and artifact layout, including custom
target directories and profile names. A profile is either the legacy shape
(`.cargo-lock` beside `deps/` or `.fingerprint/`) or Cargo 1.100's combined
shape: `.cargo-lock` and `.cargo-build-lock` as owned regular non-symlink files,
plus an `incremental/` directory or a unit `build/<pkg>/<16 hex>/fingerprint/`
found by a bounded probe. A directory with only `.cargo-build-lock` (a split
`build.build-dir`) is measured, never a candidate. Candidate trees reject special/foreign
files, mount crossings and nested repositories. Cargo output trees also reject
source manifests; downloaded dependency caches can contain manifests. Git tracked files are
protected; an empty `.git` is not a repository. Cleanup takes a nonblocking
exclusive lock on every present `.cargo-build-lock`, `.cargo-lock` and
`.cargo-artifact-lock`, in Cargo's order (`.cargo-lock` is required), holds them
for the whole removal, and refuses if any locked inode is no longer the one at its
path after the tree is measured. A shared holder (Cargo's `.cargo-lock`) blocks
cleanup like an exclusive one.
Ecosystem caches are allowlisted and active tool processes block cleanup.
Observation-only roots are measured inside the same deduplicated walk, after
everything else, with limits of their own. The scheduled inventory
(`storage-daemon inventory`) measures them thoroughly: 20,000,000 entries per
root and 30 minutes for all of them, each root after the first keeping one
minute back for every root after it. Every other inventory (`storage.scan`,
the scan after a manual cleanup, `tend`'s pressure and housekeeping scans and
`storage-daemon scan`) is quick: when the saved snapshot's observation was
thorough, is of the same roots and was measured under 24 hours before (and
not after) this inventory's time, its observation rows are reused unchanged,
with their own `measured_at`, `partial` and `unreadable`; otherwise each root
is walked with 100,000 entries/five seconds, thirty seconds in total.
`snapshot.observed` is `{measured_at, thorough, roots}` for the observation
the rows come from (reusing carries it forward unchanged; null in snapshots of
older versions), and every usage row has `measured_at`, the time its bytes
were measured (0 in older snapshots). A reused row was deduplicated against
the candidates of the inventory that measured it, which every inventory
measures again first; what changed under a reused root since then shows only
in "not measured" until the next thorough inventory. In an observation walk a
directory named `.links` directly inside the root (the Nix store's
auto-optimise directory) is counted by its own blocks and never listed: every
file in it is a hard link reached through its store path and counted there
once; a file linked from nowhere else is left to "not measured". Their
expected permission exclusions and truncated coverage appear on usage rows
(`partial`, `unreadable`), separately from cleanup inventory errors; a root
that does not fit its budget stays `partial`. An
observation root inside a root walked before it (a workspace root, the rqlens
helpers, the agent scratch root or an earlier observation root) is not walked
again; an observation note says where it is measured.

What no inventory measured. `snapshot.filesystem_used` is the used bytes
(`blocks − bfree`, reserved blocks included) of the filesystem holding home,
read when the scan started (0 in snapshots of older versions). `usage` holds
exactly one row with `remainder: true`, category `not measured`, whose `path`
is that filesystem's mount point (home's highest ancestor on its device) and
whose `bytes` are `filesystem_used` less every byte the scan counted on that
device, never below 0; every other row has `remainder: false`. A byte counts
once whichever row holds it: hard-linked files by device/inode, trees reached
again by their root, a band's bytes only in its profile's row, agent sessions
in the `agent scratch` row. Rows measured on other devices (a candidate root
on another filesystem) are shown but subtract nothing. So the remainder is
everything no root covers (system and other users' directories, anything
outside the configured roots), the shortfall of every `partial` row (a lower
bound), deleted files still held open and filesystem metadata counted as used.
Writes while the scan runs move `used` without the walk seeing them, so it is
approximate to that degree. The panel shows it as what is left, not as a tree.
Files are revalidated and removed relative to open, non-symlink directory handles;
new or changed files remain. Directory and lock inodes survive when required:
Cargo build outputs keep only the lock files at their root (Cargo's three, or
rustdoc's `.lock` at a doc root) and lock manifests such as `Cargo.lock`; rustc's
`incremental/*/s-*.lock` session locks are removed with their sessions. Other
caches, Cargo registry data included, keep every `*.lock` (held during removal)
and Gradle's `gc.properties`.
A cache holding nothing a cleanup would remove (only the lock files, lock
manifests and markers it keeps, and empty directories: a cache already cleaned)
is no candidate and takes no candidate's place: an inventory measures its bytes
into its usage row as before and offers it again once anything else is written
to it. An agent session's own directory goes with it, so an empty session stays
a candidate.
In a Cargo profile every file under a fingerprint directory (legacy
`.fingerprint/`, or a unit's `build/<pkg>/<16 hex>/fingerprint/`) is unlinked
before anything else. Cargo rebuilds a unit whose fingerprint is gone but trusts
a fingerprint whose build-script `out/` is gone, and then fails (verified with
Cargo 1.100), so a removal stopped at any file leaves a profile Cargo can rebuild.
Cargo outputs reject symlinks. Dependency/browser caches may unlink measured
symlink inodes but never traverse their targets. Only node_modules beside a
package manifest and package-manager lock qualifies. Cargo doc/criterion outputs
require a recognized target root and a sibling Cargo lock set; cleanup holds the
lock set of every sibling with a `.cargo-lock`, including profiles cleanup has
already emptied, and rustdoc's `doc/.lock`. A removal that stopped mid-tree is
finished at the next cleanup when the root is the same directory and the Cargo
lock set alone remains recognizable, even after `build/`, `deps/` or
`incremental/` is gone; a lock set alone is never a fresh candidate. Cargo registry
archives/extracted crates require both package-cache locks, which guard every
crate alike: an inventory probes them once for all its crates, and a cleanup
takes them once for all the crates it removes (together, where the first comes
in its order) and holds them from the first to the last. When Cargo holds them,
every crate is skipped with one note, "Cargo registry: N crates skipped, its
locks are taken: <why>". An interrupted crate finished on its own takes them
itself; registry indexes,
Git checkouts and .global-cache remain owned by Cargo. Playwright keeps .links
and only versioned browser/runtime download directories qualify.
Hard links may reduce actual reclaimed bytes or cause a later candidate to be
preserved after another link changes; another scan reflects that change.
Fingerprints use fixed FNV-1a/64 over sorted traversal entries: raw path bytes
prefixed with a little-endian u64 length, a directory byte, then device, inode,
length, mtime seconds/nanoseconds and ctime seconds/nanoseconds as little-endian
u64 values. They detect changes and are not authenticity proofs. Changing from
the original Rust DefaultHasher requires one fresh inventory; future compiler
upgrades do not change this encoding.

Default policy: shutdown cleanup (`shutdown_enabled`), automatic cleanup while
running (`auto_enabled`) and removing cold units inside Cargo profiles
(`units_enabled`) are separate opt-ins, all off until the owner enables
them in the saved `policy.json`. A missing, unreadable or invalid `policy.json`
means all off, whatever the configuration file says; the configured policy
supplies limits only. Units are cold after `unit_retention_days` [7], from 2
to 365. A `policy.json` written before a field existed reads that
field as its default, so an opt-in added later is off. Free-space floor/target
(`min_free_gib`/`target_free_gib`) 100/150 GiB, target at least the floor;
project/shared budgets 64/8 GiB; warm artifacts 24 hours; inactive artifacts
14 days, measured from the newest of mtime, ctime and atime; explicitly completed
log batches 30 days.
Reads move only atime, which stays outside the fingerprint, so every cleanup
measures last use again before removing a candidate and refuses with "Used since
scan" when it is inside the warm window, or inside retention when retention was
the reason for selecting it, judged at the cleanup's own time. Finishing an
interrupted removal is exempt: its own unlinks moved ctime.
Unknown fields in a persisted `policy.json` are ignored; `storage.setPolicy`
still rejects them.
Budgets are soft and apply across the candidates this daemon may manage. A
pinned candidate is the owner's to keep and a protected one cannot be removed
until a fresh scan, so neither counts towards a budget nor pushes another
candidate over it. A candidate in use at the scan still counts: it is managed
and only held back for now (unattended triggers recheck it at removal), so what
a budget selects does not depend on what happened to be building.
Completed log batches count against neither budget; only their own retention
selects them.
Pinned paths are never selected. Nix store/GC, system temporary files (agent
sessions aside, below), journals, browser profiles, SDKs and updater rollback
generations keep their existing owners.

Cold units inside Cargo profiles. One build makes a whole profile new, while
units no build reads any more pile up inside it, so every recognized profile
(kinds `cargo` and `cargo-shared`) gets at most two aggregate candidates, its
bands, measured by the profile's own inventory walk:
- `cargo-units` at `<profile>/build`, Cargo 1.100's layout only: each
  `build/<pkg>/<16 hex>/` directory is a unit, never one holding `run/` (a
  build-script run, whose output Cargo does not rebuild once removed while its
  fingerprint remains); anything else in `build/` is no unit;
- `cargo-incremental` at `<profile>/incremental`, either layout: each
  `incremental/<name>/` directory is a unit.
A unit is cold when its last use (as for any candidate) is at least
`unit_retention_days`, and never less than `warm_hours`, before the scan. A band
exists only with cold units. Its `project` is the profile's owner, `units` the
number of cold units (absent on every other candidate), `newest` the newest last
use among them, and `bytes` what removing them frees: directories and files
without other hard links (a final artifact hard-linked at the profile root keeps
its blocks). Band bytes are part of their profile's bytes and add to no usage
row. No band is measured on a filesystem mounted `noatime` (an observation note
says so), since reads are never recorded there; `relatime` records a read about
once a day. Bands have their own limit of 4,096, apart from the 4,096 other
candidates, and all bands together list at most 100,000 units, the coldest
first (beyond that the inventory is incomplete). `snapshot.unit_scan` is
`{revision, unit_retention_days, warm_hours}`: what the bands were measured
against, and the scan whose membership they use. Which units a band holds
(each unit's place in the band, fingerprint and bytes) is saved privately in
`units.json` in the state directory before the snapshot it belongs to, keyed by
that scan, and is never returned by `storage.getState`; a scan without bands
removes it.

Bands are planned before every other candidate, on every trigger (the manual
preview, per-owner cleanup, shutdown, pressure, housekeeping), and never
`protected` or `activity_blocked` themselves. A band is `eligible` with the
reason "Units unused past unit retention" only when `units_enabled` is on, the
policy still has the `unit_retention_days` and `warm_hours` of `unit_scan`,
and its profile is neither pinned, protected nor in use; otherwise its `reason`
is, first that applies: "Profile not measured", "Unit pruning is off", "Unit
retention changed; scan again" (after `storage.setPolicy` changed either value,
until the next scan), "Pinned project", "Profile held back: <the profile's
reason>" (protected or in use; unattended triggers recheck the locks at removal
instead), "Units used recently" (a clock behind the scan). A profile inside its
warm window does not hold its bands back: a profile built every day is where
unused units accumulate, and each unit is judged by its own last use.
Bands count against no budget and are never selected by free space. The bytes
a selected band frees no longer count as its profile's, for budgets and the
pressure projection alike. A profile selected whole (by retention, budget or
free space) wins: its bands are not selected, with the reason "Whole profile
selected", so no byte counts twice.

Removing a band holds the profile's whole Cargo lock set (as for the profile,
with the same inode recheck before each unit), and refuses the whole band when
the membership of its snapshot's scan is missing, unreadable (set aside) or
another scan's ("Unit membership unavailable; scan again"; an inventory a
cleanup has just measured carries its own in memory, saved or not), when the cleanup's
clock is earlier than that scan ("Clock is behind the scan"), when the profile
is no longer a recognized, unpinned profile in its place (`build/` only in
Cargo 1.100's layout), its tools are active, it contains tracked source, or a
lock is taken. Then each listed unit is measured again and removed only if its
fingerprint is the scanned one, its fresh last use is still at least the
unit bound old at the cleanup's time and it holds no `run/`: files under its
`fingerprint/` first, then the rest (per-file identity, no-follow directory
handles), its empty directories, the unit directory itself, and a package
directory its last unit left empty. A unit that fails a check is skipped and the
band goes on; a band with skipped units counts once in `skipped`, with one note
"<band>: removed X of Y units, skipped Z; first: <unit>: <why>". Between units
the band stops for the time limit, cancellation and, on a pressure run, actual
free space at the target. It holds the profile's locks at most 2 seconds in one
go, so thousands of units never keep a build out for minutes: then it lets go
of every lock for 100 ms, which wakes a Cargo waiting on one, and takes them
again, every unit check unchanged. When they cannot be taken again the band
stops there, counts once in `skipped` and notes "<band>: removed X of Y units;
then yielded the profile to a build: <why>"; the rest wait for the next
cleanup. The profile
root, `build/`, `incremental/` and every lock inode stay. A band is never an
interrupted removal: one stopped by the time limit simply has fewer units at
the next scan, and a band inside a profile being finished is left alone.
Reclaimed bytes count files whose last link went, as for any candidate.

Agent sessions' temporary files are shown and deleted only by hand. Under the
built-in root `/tmp/claude-<uid>` (the daemon's own uid; the configuration's
`agent_scratch` can only turn it off with null or name another `claude-<uid>`
directory, for tests), each `<root>/<project slug>/<session id>` directory is
one candidate of kind `agent-scratch`, at most 4,096 of them, apart from the
4,096 other candidates. The root, slug and session must be this user's
directories, never symlinks, and the session id a lowercase canonical UUID;
everything else under the root (other names, other depths, files, symlinks)
is only measured, in one usage row for the root with category
`agent scratch`, where the sessions' bytes count too. A session candidate's
`project` is its own `path`, so a request can name exactly one session, or
every session not in use in one call. `bytes` and `newest` (last use) are
measured as for any candidate. It is never `eligible`: no trigger, budget,
age or free space selects it, it counts against no budget and towards no
pressure projection, and it never adds to the "reclaimable now" figures
computed from `eligible`. Its `reason` is "Removed only on request", or, with
`activity_blocked` true, "In use by an agent session": a process of this user
names the session id on its command line, or has its working directory or an
open file inside the session directory (read from `/proc/<pid>/cmdline`,
`cwd` and `fd/*`; a missing proc directory, or anything else unreadable of
this user's own processes, counts as in use, for every session, with one
exception: a process whose working directory and descriptors the kernel denies
to the daemon, because it holds capabilities the daemon lacks or made itself
non-dumpable (the user manager, sd-pam, a compositor), is checked by its
command line alone, as agent sessions run unprivileged; root-owned processes
are passed over as for tool activity). It is removed only by `storage.clean` naming its
`project` in `owners`, by the session daemon (the units cannot write `/tmp`),
and is refused with "In use by an agent session" if in use at that moment;
there is no native lock, and the warm window does not hold an explicit request
back, while "Artifact changed since scan" still does. Inside a session,
symlinks, sockets, FIFOs, source manifests, lock files and nested Git
repositories are all unlinked, never followed or traversed through a link,
under the usual owned, same-device, no-follow directory-handle and per-file
identity rules; tracked-source protection does not apply (no workspace
encloses it). The session directory itself is removed once empty. An
interrupted session removal is finished only by a request naming it again.

Completed log batches require a producer-owned directory containing only `.log`,
`.jsonl`, `.storage.lock` and `.storage-completed.json`. The producer must hold the
lock while writing and atomically publish `{"schema_version":1,"completed_at":UNIX_SECONDS}`
after completion. Cleanup preserves the marker and lock. Unmarked historical logs,
reports and review checkouts are measured, never inferred to be disposable.
In particular quality-runs is broken out as preserved evidence: historical
summaries, source patches and frozen review reports are not completion markers.
Generated Cargo outputs inside such trees can still qualify independently.

`storage-daemon tend` runs from a system timer (10 minutes after boot, then 5
minutes after each run finishes), unprivileged and write-scoped like the shutdown
unit. Without the lock it reads the policy and live free space and exits unless
`auto_enabled` is on and either available space is below `min_free_gib` while
pressure is not waiting, or housekeeping has not run for 12 hours. Otherwise it yields if the lock is held,
and under the lock decides again. One clock serves the whole run: every
inventory it makes judges last use and is dated (`scanned_at`) by the time the
run started, so its cleanup is never earlier than a scan it has just made and
band pruning never refuses that scan as "Clock is behind the scan".
- pressure (below the floor, and not waiting): clean with trigger `pressure`
  from the saved inventory while it is at most 30 minutes old, else from a
  fresh one. When a reused inventory falls short (time left, free space still
  below the target: candidates changed since it was measured are refused), the
  run measures once more and goes on from the fresh inventory within the same
  600 s and history row. Scanned again afterwards only when something was
  removed since the inventory it last cleaned from, so a run that removed
  nothing never scans twice in a row. A run that removed and skipped nothing
  (nothing selectable, or only emptied caches) notes "Nothing left to clean";
  one that tried and is still below the target notes "Free space still below
  the target". The next pressure run waits an hour after one that found
  nothing or failed, 15 minutes after one that reclaimed under 1 GiB from what
  it tried (candidates skipped for locks or changes, or out of time: long
  enough not to measure the disk at every timer run while a build holds the
  locks), and nothing after one that reclaimed more. An inventory that cannot
  be saved (a full disk) does not stop the run: it cleans from the validated
  inventory in memory, whose band membership it carries, and notes
  "Inventory not saved: <why>; cleaned from the one measured";
- housekeeping (at most every 12 hours): scan, clean what age and budgets select
  with trigger `housekeeping`, and scan again if anything was removed. It is
  recorded as done once it has run, failed or not.
When housekeeping last ran and until when pressure waits persist in `tend.json`
in the state directory; a time further ahead than its interval (the clock went
back) has expired, and an unreadable or unsaved file means the work runs again.
The unit conflicts with `shutdown.target`, has a 25-minute start limit (scan,
600 s of removal, scan) and is stopped before the shutdown unit runs; on SIGTERM
it stops at the next file, keeps what it left half-removed for the next cleanup,
saves no partial inventory and leaves `tend.json` as it was: a stopped run
neither makes pressure wait nor counts as housekeeping.

The system inventory timer measures every 12 hours without deleting, observation
roots thoroughly, with a 40-minute start limit. The shutdown
unit arms at boot and stops after logind/user sessions and inventory, before home
unmounts. It runs unprivileged with a 45-second engine budget/60-second hard limit.
The session, inventory, tend and shutdown units share a 1 GiB memory limit and a
65,536/524,288 open-file limit: cleanup holds every lock file of a cache open
during its removal, and a Gradle cache has thousands.
It re-evaluates age/budgets within the existing measured candidates; it does not
scan the disk at shutdown. Changed artifacts are skipped. NixOS switches do not
restart the armed unit. No inventory means no shutdown deletion until measured.
An inert `build-cache-trim.service` definition retires the previous persistent
oneshot: it has no ExecStop and no target dependencies. The switch does not stop
the old definition before daemon-reload clears its Python cleanup command.
See the systemd [unit lifecycle](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html#StopWhenUnneeded=)
and [service stop-command](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html#ExecStop=) contracts.

Validation: `cargo test` includes isolated temporary filesystem fixtures and a real
private D-Bus session (admission and unsupported-member error codes, and a clean
exit on SIGTERM), `capabilities`, and `busy` for another lock holder that
announces an inventory, a cleanup, or nothing readable (`tend` is shown to
announce its removal). `cargo clippy --all-targets -- -D warnings`. Shelllist's
`tst_storage.qml` drives the panel against a recording transport, never this
daemon: explicit and per-owner cleanup, cancellation, bounded delegates, policy
save/discard/acknowledgement (unit pruning and its age included), pins, agent
session deletion through its confirmation, the free-space header with external
inventory told from external cleanup, bands under their owner counted once,
the Not measured row, reused rows' measurement age, advisories (an unknown kind
included), capability gating, history and an older daemon's fallback. Tests
never clean the user's real artifacts.
Activity fixtures exercise the same proc-directory reader with controlled
command lines, working directories and open files, plus a real same-user
process. Agent session fixtures live under a temporary `claude-<uid>`
directory, never the real one. Full scan/plan/delete cases cover
npm, Gradle, pip, bun, node_modules and Playwright, including a writer appearing
after preview, native lock contention, shutdown after writers exit and symlink
target preservation. Band fixtures judge a profile written just now by a clock
a month ahead and make a unit warm through its atime (ctime cannot be set back);
they cover cold, warm, run and non-unit entries, a hard-linked final artifact,
changed and used units, a backward clock, missing, corrupt and foreign
membership, a shared lock holder, the legacy layout, `noatime`, superseding
profiles, budgets, pressure and policy changes. Accounting fixtures compare
"not measured" with a deduplicated count of the fixture's roots, across a file
hard-linked between roots, a band inside its profile, an agent session inside
an observation root, a nested and a partial root, a store-like `.links` larger
than the budget and reused rows (under, at and past a day, a clock behind,
other roots, a quick observation). GC-root fixtures cover every group,
dangling and unsearchable locations, non-symlinks, the read limit and a
missing or unreadable auto directory; `storage.getState` is shown to return the
saved figures and advice while the disk differs. Cleanup fixtures cover
budgets beside a pinned cache larger than them, a protected one and one in use;
a pressure run going past a skipped selection, waiting after nothing, a
shortfall or running out of time, measuring a reused inventory again, stopped
by SIGTERM, and cleaning from memory on a full disk (bands included); one clock
for a tend run's scan and cleanup; a band yielding its locks to a build waiting
on them and stopping at the target; the registry's locks probed once and held
across its crates; a cleaned cache leaving the candidates until written to; and
the notes limit. Activity, clock, free-space,
mount-flag and GC-root location injection is internal Rust composition; no
CLI, configuration or session API can disable live activity checks or supply a
free-space reading.
