# Storage ownership and API

`storage-daemon` is the user-owned Rust inventory and cleanup service. The shell owns
presentation and drafts.

It serves the socket `$XDG_RUNTIME_DIR/storage-daemon.sock` for the whole session, and
that is its only door. The messages are the types of the crate `storage-api`
(`api/storage`); its table `storage_api::storage` names every method with what it takes,
answers and refuses. There are no event streams. The open panel asks `storage.state` again
and again; that never scans or deletes. A call is at most 1 MiB and an answer at most
16 MiB. An inventory that would be larger than that is not kept: the scan ends with an error
and the last one stays. A message that cannot be read as its type is refused, and so is a
parameter that breaks a rule, with the name of the field. At most 16 callers are connected at
once and 64 calls are under way; one caller more is turned away, and one call more is told
that the daemon is busy.

| Method | Takes | Effect |
| --- | --- | --- |
| storage.state | nothing | What goes on, the last error, policy, live free space, which inventory and history there are, what the end of the session would take, whether the daemon has switched unattended cleanup off and why, why nothing can be removed here if that is so, what cleanups have taken out and not deleted to the end, why no room is kept for cleaning a full disk if that is so, advisories |
| storage.inventory | nothing | The inventory measured last, or none |
| storage.history | nothing | The last 50 cleanups, the newest first |
| storage.scan | nothing | Accept a bounded background inventory |
| storage.clean | `revision`, `owners` | Clean the matching preview, or only the named owners' part of it; revalidate every candidate |
| storage.cancel | nothing | Cooperative stop, retaining partial results; says whether there was anything that could still be stopped |
| storage.setPolicy | Complete policy | Persist changed policy and replan the measured inventory with a new preview revision; answers with the policy as it is kept |

The state no longer lists `capabilities`, the names by which a client of older versions learnt
what the daemon supports. Both ends are the same build. A caller of another build is turned away
when it connects and told why, and never meets a daemon that lacks something.

The inventory and the history can be large, so `storage.state` has only the `revision` of
the one and the `id` of the newest entry of the other. Another one means: ask again.

`storage.clean` takes:

| Parameter | Meaning |
| --- | --- |
| `revision` | The `revision` of the inventory that was reviewed |
| `owners` | Candidate `project` values. Only these owners' selected candidates, and their agent sessions (see below), are removed, and only what earlier cleanups have left of theirs is finished; what is left of every other owner's is kept exactly as it was. An owner of whom only such a leftover is there can be named too. `None` means every owner except agent sessions |

The request is checked before it is accepted, against the saved preview and policy and not
against what the panel or the daemon has last seen of them. A preview is saved with the whole
policy it was planned under and with that policy's number, which grows with every change. It
holds for that number and for no other one: not even for the same policy after there was
another one in between. Refusals: `PreviewChanged` (the
revision is not that of the saved inventory, there is none any more, or it was planned under
another policy; the state then names the one that there is), `owners` breaks the rule `Empty` (an empty list)
or `Length` (more than 8,192), `UnknownOwner` with its path (no candidate in that
inventory has this `project`, and no leftover has this `owner`), `CannotClean` (see below) and
`Running`.

One operation runs at a time. `storage.scan`, `storage.clean` and `storage.setPolicy` are
refused with `Running` while one does, whoever began it. Closing the panel does not abandon
accepted work. Cancellation is an explicit same-user operation; it is not rollback. It is
possible until the inventory that the work ends with is being saved. From then on
`storage.cancel` answers `false`, and what was measured stands; after `true` that inventory is
never `complete`.
An inventory that a person asked for and that is stopped is kept and is never `complete`,
also when only observation roots were left.
Interrupted cleanup is recovered into bounded history with a lower-bound warning.
`work` in the state is `None` when idle. Otherwise it says what is done now, `Inventory` or
`Cleanup` (a cleanup that the daemon began by itself moves between the two), and whether a
`Person` or the `Schedule` began it. When a person cancels what the schedule began, the
schedule begins nothing for an hour, also in a session that begins meanwhile.

Work has a hard limit beside the limits that it keeps by itself: 40 minutes for the thorough
inventory, 25 minutes for anything else. Then it is stopped as if it were cancelled, `error`
says so, and the schedule begins nothing for an hour. If it has not ended 30 seconds later,
because a step hangs on a disk that does not answer, the daemon ends with an error and its
unit starts it again. That last limit waits for nothing: no disk, no file and no lock.

Only the daemon of the session measures and cleans, and it alone opens the state: a lock on
the state directory itself, not on a file in it, is held for its whole life, and a second
daemon ends before it has touched anything. Nothing in the daemon can remove without that lock in hand, and nothing
that removes can be called from outside it. Nothing measures or cleans when nobody is logged
in.
Manual cleanup is one operation through deletion and its refresh scan. Unchanged policy
saves are no-ops; changed policies retain measurement identities for shutdown and reject old
manual preview revisions, also when there was no room to save the new plan and after a
restart. Temporary scan-time activity is rechecked by unattended cleanup;
structural/source protection remains final until a fresh scan.
State lives in `<home>/.local/state/she3list-storage`,
unless the configuration names an absolute `state_directory` (no `..`): an inventory of the
real roots can then run beside the installed daemon without touching its state. What an
older daemon has left in `storage-daemon` beside it is neither read nor touched: this one
begins without that policy, inventory and history. Its own folder has the file
`she3list-storage-format`, which says in which format everything there is. A
`state_directory` that holds anything and has not that file, or has the format of another
version, is refused whatever it is called, and left as it is: the daemon does not start, and
no switch that was turned on for an older daemon can arm this one. So is a configuration in
which the state or the agent scratch root lies in a workspace root, in a shared cache, in
`.cargo` or in the rqlens helpers, or one of these in them, also by way of a symlink: what only
a person may remove is in no place where the daemon removes by itself.

Nothing is removed unattended unless everything that permits it is certain. A change of the
policy counts once it is on the disk, confirmed, and was read back the same. If any step of
that fails, or the saved policy cannot be read or is not exactly what this daemon writes, or
the file with the format is empty, garbled or contradicted by another one, then all three
switches are off, at once and for every later daemon, and `switched_off` of the state says why.
They stay off until a person saves a policy with `storage.setPolicy`, the same one or another
one. A policy that was not confirmed is answered with an error, and neither it nor the one
before it arms anything.
The hour without work of the schedule is as careful: before the daemon begins anything by
itself it writes down that it does, and begins nothing when it cannot. A daemon that finds that
at its start, or cannot read since when it was to be quiet, waits an hour.

A removal needs `openat2`, the mount id of `statx`, symlinks, and a `renameat2` that replaces
nothing. There is no other way that would keep it beneath its folder, so the daemon does all
four at its start, with a file and a link of its own in the folder where a removal happens.
When one of them fails, nothing is removed by any trigger: the journal says so once,
`cannot_clean` of the state says which one, `storage.clean` is refused with `CannotClean`, and
measuring goes on as ever. What earlier cleanups have left is still in `leftovers` then, and
is neither deleted nor put back. On a full disk the daemon gives up the room that it keeps, to
try them. When there is still no room then, it cannot try what is left of them, and starts as
if that worked. The removal makes the same calls, and takes nothing when one of them is
refused. Only a `renameat2` that replaces something although it was told not to goes unnoticed
then: the start finds that out, and a removal does not.

Every cleanup has one trigger, recorded as its history row's `trigger`: `Manual`,
`Shutdown`, `Pressure` or `Housekeeping`. Manual cleanup removes only what is
still selected in the reviewed preview, plus the agent sessions it names. That promise is
about `Manual` alone: no preview is shown or checked for the unattended triggers. They plan by
themselves, from the measured candidates and the saved policy, and can remove what no person
has selected or seen. They never touch an agent session, and recheck locks
and tools at removal instead of honoring scan-time activity. Shutdown needs
`shutdown_enabled`; pressure and housekeeping need `auto_enabled`. Removal time
limits: manual 300 s, shutdown 45 s, pressure and housekeeping 600 s.

Plans take the live available bytes of the filesystem holding home (a scan's own
reading for its preview, a fresh one for a policy change or a cleanup), never that of
an older inventory. Under pressure (every pressure run, and the manual preview while live
available space is below `min_free_gib`) further cold candidates are selected
after age and budgets, oldest last use first, until available plus selected
bytes reaches `target_free_gib`, with the reason `DiskSpaceLow`. Warm, pinned,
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

`live` is the total, used and available bytes of the filesystem holding home, read
at every `storage.state` (`None` when it cannot be read). `used` is `blocks −
bfree`, reserved blocks included; `available` is what the user can still write.
The `filesystem` of an inventory has the same figures from when its scan began.

`advisories` is read-only advice about storage this daemon measures but never
deletes, as the last inventory found it (every scan computes it and
saves it; `storage.state` only shows it, and has none before the first scan or
when nothing could be read, never an error). Each advisory is one row with one
figure: `about` says what it is about and which part of it, `count` how
many, `bytes` how large or `None` when not measured, `details` at most 8
parts with a path, a count and bytes, most first (ties by path), and `partial`
that not everything was read. Later advisories keep this shape.

About `NixGcRoots`: the symlinks in `/nix/var/nix/gcroots/auto`, each naming
a root's location (a `result` link, an `--out-link`). Only those links and an
`lstat` of each location are read; never the store or a closure, so `bytes`
is `None`. At most 100,000 links are read, the rest are left out and every
advisory of the kind is `partial`; anything but a symlink is not a root and is
not counted. One advisory per group that has roots, in this order:
- `Workspace`: under a configured workspace root (the innermost one); details
  by the project directory directly beneath that root;
- `Tmp`: under `/tmp`; details by the directory directly beneath it;
- `Home`: elsewhere in home; details by the directory directly beneath home;
- `Elsewhere`: anywhere else; details by the top-level directory;
- `Dangling`: the location no longer exists (or lies below a file); Nix
  drops such a root at its next collection; details by where it was, as above;
- `Unreadable`: the link or its location could not be read (`EACCES`);
  details as above, or the auto directory itself.

`at_shutdown` is the bytes and the number of candidates that the armed shutdown cleanup
would select now from the measured candidates, or `None` when shutdown cleanup is
off or nothing is measured. It can exceed the manual preview: ages are current
and scan-time activity does not hold a candidate back. History runs carry
`timed_out` (the time limit expired, as opposed to a cancellation) and `error` (an
unattended attempt that could not run; nothing was deleted). A run's `details`
are at most 64 notes, the first ones; `details_left_out` counts the others, so no
skip goes unmentioned. A shutdown attempt
is recorded when the state directory is reachable, an attempt of the schedule when it
was not stopped; a configuration that cannot be loaded leaves no record. Unattended runs that found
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
everything else, with limits of their own. The inventory that the daemon makes by
itself measures them thoroughly: 20,000,000 entries per
root and 30 minutes for all of them, each root after the first keeping one
minute back for every root after it. Every other inventory (`storage.scan`,
the scan after a manual cleanup, and those of pressure and housekeeping)
is quick: when the saved inventory's observation was
thorough, is of the same roots and was measured under 24 hours before (and
not after) this inventory's time, its observation rows are reused unchanged,
with their own `measured_at`, `partial` and `unreadable`; otherwise each root
is walked with 100,000 entries/five seconds, thirty seconds in total.
`observed` of an inventory has `measured_at`, `thorough` and `roots` of the observation
the rows come from (reusing carries it forward unchanged), and every usage row has
`measured_at`, the time its bytes were measured. A reused row was deduplicated against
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

What no inventory measured. `filesystem.used` of an inventory is the used bytes
(`blocks − bfree`, reserved blocks included) of the filesystem holding home,
read when the scan started. `usage` holds
exactly one row with the category `NotMeasured`, whose `path`
is that filesystem's mount point (home's highest ancestor on its device) and
whose `bytes` are `filesystem.used` less every byte the scan counted on that
device, never below 0. A byte counts
once whichever row holds it: hard-linked files by device/inode, trees reached
again by their root, a band's bytes only in its profile's row, agent sessions
in the `AgentScratch` row. Rows measured on other devices (a candidate root
on another filesystem) are shown but subtract nothing. So the remainder is
everything no root covers (system and other users' directories, anything
outside the configured roots), the shortfall of every `partial` row (a lower
bound), deleted files still held open and filesystem metadata counted as used.
Writes while the scan runs move `used` without the walk seeing them, so it is
approximate to that degree. The panel shows it as what is left, not as a tree.
Nothing is removed in the place where it was measured. What goes is first moved, in one
rename, into a folder that belongs to the daemon alone: a whole directory where nothing in it
has to stay, or else each entry of a directory that stays. That folder is
`removals` in the state directory (mode 0700), or, for a cache on another mount, a folder
`.she3list-storage-removals-<run>` beside that cache, which the state knows and which goes as
soon as it is empty. Only there, where nobody reaches it by the path they know, is it compared
with what was measured: every entry with its identity, length and times, nothing besides them,
all on one mount, and the folder it came from still the measured one in its measured place. If
anything differs, all of it goes back to where it was and the candidate is skipped. Only what
is the same is deleted, entry by entry, each looked at once more, directories too, relative to
open directory handles, with no symlink followed and no mount crossed; an entry that somebody
still changes there, or puts there, through a file or folder that they had open, stays, and
what is left goes back, also when the cleanup is stopped in that moment. When something else is
in the old place by then, both stay: `leftovers` of the state names it, waiting for its
`Place`, and where it is. So new or changed files remain, what is moved out of a cache while it
is being removed stays, wherever it is then, and so does what is put in its place. What is
mounted inside a cache, a folder or a single file, also from the same file system, is never
part of it: nothing of such a cache is taken. Before anything is moved, what it is, whose, and
where it was is written down beside it; what cannot be written down is not moved. A full disk
is when a person asks for a cleanup, so the daemon keeps room for that in the state directory:
`reserve`, 8 files of 8 KiB, made at its start. When there is no block or no file left, it
gives them up, goes on, and makes them again as soon as the cleanup has made room. So a full
disk is cleaned when a person asks and when the session ends, by the last inventory: a new one
finds no room. Under pressure it is cleaned too, by an inventory that is not saved, as long as
a file can still be made there: on a disk without a free inode the daemon begins nothing by
itself, since it cannot write down that it does. The history can lose a cleanup of a full disk
with the next piece of work or a restart; `error` of the state says after such a cleanup what
could not be saved, its record or the inventory after it, and whether the cleanup itself went
through or was ended before; where a person has stopped it, it says nothing of the inventory.
In three cases a cache stays on a full disk, and the run says of it only that there was no
space: when that room was never there, because the disk was full already when the daemon
started, or is used up and nothing was freed; when something that is not the daemon's is in its
place; and when a cache is on another disk than the state, and that disk is so full that the
folder beside the cache, with what is written down in it, finds no room. All three go on as
soon as somebody frees a little there. The daemon takes `reserve` for its own only when it is a
folder of this user that nobody else may enter (0700) and no symlink, with nothing in it but
plain files without a second name, that are called, as large and filled as the daemon makes
them; only the one that it had not finished may be shorter. Otherwise it changes and deletes
nothing in there, and keeps no room. `no_reserve` of the state says why not all of that room is
kept, if that is so, and it alone names what is in the way. It is looked at again whenever
somebody asks for the state while no work goes on.
Directory and lock inodes survive when required:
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
In a Cargo profile what holds a fingerprint directory (legacy
`.fingerprint/`, or a unit's `build/<pkg>/<16 hex>/fingerprint/`) is moved out
before anything else, and a unit in one move. Cargo rebuilds a unit whose fingerprint is gone
but trusts a fingerprint whose build-script `out/` is gone, and then fails (verified with
Cargo 1.100), so a removal stopped at any step leaves a profile Cargo can rebuild.
Cargo outputs reject symlinks. Dependency/browser caches may unlink measured
symlink inodes but never traverse their targets. Only node_modules beside a
package manifest and package-manager lock qualifies. Cargo doc/criterion outputs
require a recognized target root and a sibling Cargo lock set; cleanup holds the
lock set of every sibling with a `.cargo-lock`, including profiles cleanup has
already emptied, and rustdoc's `doc/.lock`. A lock set alone is never a candidate.
No removal is resumed. What a stopped one has left in its place is an ordinary folder, which
the next inventory measures afresh and the policy judges afresh, by its own last use. What it
had already taken out and compared is in no cache any more. It is deleted, before anything
else, by a cleanup that is permitted (`shutdown_enabled` for the one at the end of the session,
`auto_enabled` for the other unattended ones; a person who asks needs no switch), that is of
everybody or of its owner, while no pin is on it, of an agent session only when that is named,
and of a unit inside a Cargo profile only while `units_enabled` is on, also when a person asks.
Its age, the budget and the free space were asked before it was taken out and are not asked
again. Until then it is in `leftovers` of the state, with its kind, its owner, where it was,
and what it waits for. That list has at most 64, those first that wait for more than a cleanup,
and `leftovers_left_out` says how many more there are; a cleanup takes the owner of each:

- `Cleanup`: the next cleanup of everybody or of this owner, which a person asks for or, when
  it begins by itself, its switch permits;
- `UnitsEnabled`: it is of a unit inside a Cargo profile, and waits for `units_enabled` to be on;
- `Request`: it is of an agent session, and waits for a person who names its `owner`;
- `Unpinning`: the place where it was is pinned, or something in it or around it is, and no
  cleanup touches it until the pin is gone;
- `Place`: it is not what was measured, nobody had compared it yet, or it was compared and was
  not to go after all (an agent session that was in use when it was looked at after the move, a
  cache whose lock was replaced, a single file when the cleanup stopped); and its old place is
  taken or not known. The daemon never deletes it. It goes back when it can, which is tried at
  every start and after every piece of work; a person can move or delete it where it is. The
  journal says it once for as long as the daemon runs;
- `Disk`: a folder of the daemon's own beside a cache on another mount, whose disk is not there
  now. It is known again when the disk is mounted where it was.

What somebody has changed, made or moved in there since it was taken out, through a file or
folder that they had open, goes back instead, however old its times are: what was compared has
not changed since before it was taken out, and anything with a later ctime is taken for
somebody's. That holds also for what is left of a file with several names, one of which an
earlier cleanup had deleted. Such a file keeps its other names too when a write in the moment
after this cleanup has deleted one changes its size or its time (mtime). A write that leaves
both as they were is not noticed, and the other names go. The time when it was taken out is
written in the record of it, with the time since the machine was started. When the record
itself was touched since (a `chown` or a copy of the whole folder), when that time is still to
come, or when the clock was set by more than 2 seconds since and the machine is still the same
start, nobody can say what was changed later, and all of it goes back. What was moved and not
yet compared when the daemon or the machine died is not deleted: it goes back to where it was
at the next start, or waits for its `Place`. So does what nobody can say any more what it was.
A file that was moved by itself is never left for a later cleanup: it goes back at once when
the removal is stopped before it is deleted, and at the next start when the daemon died in
between. A pressure run that has reached its target finishes nothing. Cargo registry
archives/extracted crates require both package-cache locks, which guard every crate alike: an
inventory probes them once for all its crates, and a cleanup takes them once for all the crates
it removes (together, where the first comes in its order) and holds them from the first to the
last. When Cargo holds them,
every crate is skipped with
one note, "Cargo registry: N crates skipped, its
locks are taken: <why>". Registry indexes,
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
them through `storage.setPolicy`. A missing, unreadable, invalid or unconfirmed saved policy
means all off, whatever the configuration file says; the configured policy
supplies limits only. Units are cold after `unit_retention_days` [7], from 2
to 365. Free-space floor/target
(`min_free_gib`/`target_free_gib`) 100/150 GiB, target at least the floor;
project/shared budgets 64/8 GiB; warm artifacts 24 hours; inactive artifacts
14 days, measured from the newest of mtime, ctime and atime; explicitly completed
log batches 30 days.
Reads move only atime, which stays outside the fingerprint, so every cleanup
measures last use again before removing a candidate and refuses with "Used since
scan" when it is inside the warm window, or inside retention when retention was
the reason for selecting it, judged at the cleanup's own time.
A saved policy with a field too few or too many is not what this daemon wrote, and counts as
unreadable; `storage.setPolicy` takes the whole
policy, and refuses one that breaks a limit with the name of the field.
Budgets are soft and apply across the candidates this daemon may manage. A
pinned candidate is the owner's to keep and a protected one cannot be removed
until a fresh scan, so neither counts towards a budget nor pushes another
candidate over it. A candidate in use at the scan still counts: it is managed
and only held back for now (unattended triggers recheck it at removal), so what
a budget selects does not depend on what happened to be building.
Completed log batches count against neither budget; only their own retention
selects them.
Pinned paths are never selected, and neither is what holds one: a candidate, a band or an
interrupted removal with something pinned in it is left out whole. A pin means the place, not
the words: when it is accepted, symlinks in it are followed and what they lead to is what is
kept and answered. One that leads nowhere, or cannot be followed, is refused
(`excluded_projects` breaks the rule `Form`). A part that does not exist yet is kept as it is
written. What a pin leads to is looked at again for every plan, its budgets included, and at
every removal. Nix store/GC, system temporary files (agent sessions aside, below), journals,
browser profiles, SDKs and updater rollback generations keep their existing owners.

Cold units inside Cargo profiles. One build makes a whole profile new, while
units no build reads any more pile up inside it, so every recognized profile
(kinds `Cargo` and `CargoShared`) gets at most two aggregate candidates, its
bands, measured by the profile's own inventory walk:
- `CargoUnits` at `<profile>/build`, Cargo 1.100's layout only: each
  `build/<pkg>/<16 hex>/` directory is a unit, never one holding `run/` (a
  build-script run, whose output Cargo does not rebuild once removed while its
  fingerprint remains); anything else in `build/` is no unit;
- `CargoIncremental` at `<profile>/incremental`, either layout: each
  `incremental/<name>/` directory is a unit.
A unit is cold when its last use (as for any candidate) is at least
`unit_retention_days`, and never less than `warm_hours`, before the scan. A band
exists only with cold units. Its `project` is the profile's owner, `units` the
number of cold units (`None` on every other candidate), `newest` the newest last
use among them, and `bytes` what removing them frees: directories and files
without other hard links (a final artifact hard-linked at the profile root keeps
its blocks). Band bytes are part of their profile's bytes and add to no usage
row. No band is measured on a filesystem mounted `noatime` (an observation note
says so), since reads are never recorded there; `relatime` records a read about
once a day. Bands have their own limit of 4,096, apart from the 4,096 other
candidates, and all bands together list at most 100,000 units, the coldest
first (beyond that the inventory is incomplete). Saved with the inventory,
and told to nobody, is what the bands were measured against (`unit_retention_days` and
`warm_hours`) and the scan whose membership they use. Which units a band holds
(each unit's place in the band, fingerprint and bytes) is saved privately
before the inventory it belongs to, keyed by that scan, and no method answers with
it; a scan without bands removes it.

Bands are planned before every other candidate, on every trigger (the manual
preview, per-owner cleanup, shutdown, pressure, housekeeping), and never
`protected` or `activity_blocked` themselves. A band is `eligible` with the
reason `UnitsCold` only when `units_enabled` is on, the
policy still has the `unit_retention_days` and `warm_hours` of that scan,
and its profile is neither pinned, protected nor in use; otherwise its `reason`
is, first that applies: `ProfileNotMeasured`, `UnitsOff`, `UnitsStale` (after `storage.setPolicy` changed either value,
until the next scan), `Pinned`, `ProfileHeld` with what holds the profile
(protected or in use; unattended triggers recheck the locks at removal
instead), `UnitsRecent` (a clock behind the scan). A profile inside its
warm window does not hold its bands back: a profile built every day is where
unused units accumulate, and each unit is judged by its own last use.
Bands count against no budget and are never selected by free space. The bytes
a selected band frees no longer count as its profile's, for budgets and the
pressure projection alike. A profile selected whole (by retention, budget or
free space) wins: its bands are not selected, with the reason `WholeProfile`,
so no byte counts twice.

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
unit bound old at the cleanup's time and it holds no `run/`: the whole unit in one move, as
above, and then a package directory its last unit left empty. A unit that fails a check is skipped and the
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
root, `build/`, `incremental/` and every lock inode stay. A band stopped by the time limit
simply has fewer units at the next scan.
Reclaimed bytes count files whose last link went, as for any candidate.

Agent sessions' temporary files are shown and deleted only by hand. Under the
built-in root `/tmp/claude-<uid>` (the daemon's own uid; the configuration's
`agent_scratch` can only turn it off with null or name another `claude-<uid>`
directory, for tests), each `<root>/<project slug>/<session id>` directory is
one candidate of kind `AgentScratch`, at most 4,096 of them, apart from the
4,096 other candidates. The root, slug and session must be this user's
directories, never symlinks, and the session id a lowercase canonical UUID;
everything else under the root (other names, other depths, files, symlinks)
is only measured, in one usage row for the root with category
`AgentScratch`, where the sessions' bytes count too. A session candidate's
`project` is its own `path`, so a request can name exactly one session, or
every session not in use in one call. `bytes` and `newest` (last use) are
measured as for any candidate. It is never `eligible`: no trigger, budget,
age or free space selects it, it counts against no budget and towards no
pressure projection, and it never adds to the "reclaimable now" figures
computed from `eligible`. Its `reason` is `OnRequest`, or, with
`activity_blocked` true, `Held(SessionInUse)`: a process of this user
names the session id on its command line, or has its working directory, an
open file or a file in its memory inside the session directory (read from `/proc/<pid>/cmdline`,
`cwd`, `fd/*` and `maps`; a missing proc directory, or anything else unreadable of
this user's own processes, counts as in use, for every session, with one
exception: a process whose working directory, descriptors and memory the kernel denies
to the daemon, because it holds capabilities the daemon lacks or made itself
non-dumpable (the user manager, sd-pam, a compositor), is checked by its
command line alone, as agent sessions run unprivileged; root-owned processes
are passed over as for tool activity). It is removed only by `storage.clean` naming its
`project` in `owners`,
and is skipped with the note "In use by an agent session" if in use at that moment;
there is no native lock, and the warm window does not hold an explicit request
back, while "Artifact changed since scan" still does. Inside a session,
symlinks, sockets, FIFOs, source manifests, lock files and nested Git
repositories are all unlinked, never followed or traversed through a link,
under the usual owned, same-mount, no-follow directory-handle and per-file
identity rules; tracked-source protection does not apply (no workspace
encloses it). The session directory goes in one move with everything in it, when a last look
finds no process that uses it where it was or where it is now. Before the move there is a look
too, and what was in use when that look was made is not moved at all. The last look for one
session serves the next, for a second after it was finished; what it says of a process is as
old as that and the time that the look itself took, which is another second or two where there
are many processes. A session that somebody has begun to use since is moved away for as long as
it takes to compare it and to look again, and then back. If its program makes the folder anew
meanwhile, both stay, and the old one waits for its `Place`. An interrupted session removal is
finished only by a request naming it again, and then only when no process uses it; one look
serves all that is left, since nobody new gets in there.

Completed log batches require a producer-owned directory containing only `.log`,
`.jsonl`, `.storage.lock` and `.storage-completed`. The producer must hold the
lock while writing and atomically publish that last file after completion: two lines,
`1` for this form and the time in seconds since 1970. Cleanup preserves the marker
and lock. The marker of older versions, `.storage-completed.json`, completes nothing any more,
and a folder that has it is not cleaned, also when the new one is beside it. A note of the
inventory names in one line the folders where nothing else is in the way: inside a workspace, not
the workspace itself, with the lock and at least one log, and with nothing besides but the two
markers. A new marker that is there has to be a good one, so that it is enough to take the old one
away. Where there is none, the old one has to be a good one,
`{"schema_version":1,"completed_at":UNIX_SECONDS}`, and the new one is to take its place. The time
in a good one is neither 0 nor still to come. Of every other folder that has the old marker the
note says nothing. It names the first 8 and says how many more there are; `storage-daemon scan`
prints it.
Unmarked historical logs, reports and review checkouts are measured, never inferred to be disposable.
In particular quality-runs is broken out as preserved evidence: historical
summaries, source patches and frozen review reports are not completion markers.
Generated Cargo outputs inside such trees can still qualify independently.

The daemon looks for something to do by itself 5 minutes after it has started and then 5
minutes after each time that it was idle again. It begins the thorough inventory when the last
one, whichever session it was made in, is 12 hours old, and one that came to nothing is tried
again after 12 hours or in the next session. A cleanup it begins at the second look at the
earliest, and only when `auto_enabled` is on and either available space is below `min_free_gib` while
pressure is not waiting, or housekeeping has not run for 12 hours. A look that finds
nothing due reads the policy and live free space, and that is all. While somebody's work
goes on it begins nothing. One clock serves the whole run: every
inventory it makes judges last use and is dated (`scanned_at`) by the time the
run started, so its cleanup is never earlier than a scan it has just made and
band pruning never refuses that scan as "Clock is behind the scan".
- pressure (below the floor, and not waiting): clean with trigger `Pressure`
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
  enough not to measure the disk at every look while a build holds the
  locks), and nothing after one that reclaimed more. An inventory that cannot
  be saved (a full disk) does not stop the run: it cleans from the validated
  inventory in memory, whose band membership it carries, and notes
  "Inventory not saved: <why>; cleaned from the one measured";
- housekeeping (at most every 12 hours): scan, clean what age and budgets select
  with trigger `Housekeeping`, and scan again if anything was removed. It is
  recorded as done once it has run, failed or not.
When housekeeping last ran and until when pressure waits is kept in the state
directory, also for the next session; a time further ahead than its interval (the clock went
back) has expired, and an unreadable or unsaved file means the work runs again.
When the run is cancelled or the daemon ends (SIGTERM),
it stops at the next file, leaves what it has taken out for the next cleanup that may have it,
saves no partial inventory and leaves those times as they were: a stopped run
neither makes pressure wait nor counts as housekeeping.

The shutdown cleanup runs only when the session really ends, by logging out or turning the
machine off, and not when the unit is stopped or restarted by hand. It is the last thing the
daemon does then, if `shutdown_enabled` is on: it stops the work under way, answers what it was
asked, and cleans. The daemon learns it from the user's own systemd, which it only asks:
`graphical-session.target` has a job of the type `stop`. Any other answer, and none within 3
seconds, means no cleanup. There is no order any more between it and the other programs of the
session: the system unit of older versions cleaned after the user's sessions had stopped, and
this one cleans while they stop. What still runs then holds its locks and is skipped. It runs unprivileged with a 45-second engine budget, inside the 60 seconds that
its unit gives it to stop. When the stop has ended a cleanup, whoever began that, no other one
follows. A daemon that ends with an error does not clean. NixOS switches
do not restart the unit, which may be in the middle of a cleanup. So a new version begins with
the next session.
It re-evaluates age/budgets within the existing measured candidates; it does not
scan the disk at shutdown. Changed artifacts are skipped. No inventory means no shutdown
deletion until measured.
The timer units of older versions could write only to the workspace roots, the shared caches
and their state; the system and `/tmp` were read-only to them. That limit is gone. The daemon
of the session, which also cleans by itself when that is switched on, can write wherever its
user can. In its place stand only its own rules, which are the same for every trigger: what it
removes lies strictly inside a configured workspace root, in an allowlisted shared cache
or in the agent scratch root, is recognized for what it is, is not reached through a symlink
and is the measured file at its measured place; and no unattended trigger reaches an agent
session.

The unit has `NoNewPrivileges` and not `RestrictSUIDSGID`: that filter takes `openat2` away.
The daemon has a 1 GiB memory limit and a
65,536/524,288 open-file limit: cleanup holds every lock file of a cache open
during its removal, and a Gradle cache has thousands.
Inert definitions of `build-cache-trim.service` and `storage-shutdown.service` retire two
persistent oneshots of older versions: they have no ExecStop and no target dependencies. The
switch does not stop the old definitions before daemon-reload clears their cleanup commands.
See the systemd [unit lifecycle](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html#StopWhenUnneeded=)
and [service stop-command](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html#ExecStop=) contracts.

Validation: `cargo test` includes isolated temporary filesystem fixtures, and the real
daemon over its socket with a made-up home folder and a made-up systemd on a bus of its own:
every method with its types, every
refusal, work that goes on without its caller, the largest answers, a reader that hangs, a
second daemon, a signal during the start, and a clean exit on SIGTERM with the cleanup at
the end switched on and off, when the session ends, when it does not and when nobody says; a cancellation and an armed stop in the middle of a removal; a
policy or a new plan that there is no room to save, and the daemon after that; and an
inventory with the most candidates, rows and notes that a scan lists, and one that is too
large. Fixtures move, replace, add and write files at every step of a removal, and mount folders
of the same and of another file system in a mount namespace of the test's own (skipped with a
reason where that is not allowed, as in the sandbox of Nix). Every state file is made
unwritable, unconfirmed, empty and garbled in turn. The
schedule is tested with a clock and a pace of the tests.
`cargo clippy --all-targets -- -D warnings`. The Nix check `storage-module` holds the unit
to what is said above, and `storage-sessionEnd` shows with the real unit and the real systemd of
a virtual machine that a person's cleanup removes a cold cache whole and without an error, when
the cleanup at the end does the same, and when it does not run. Tests never clean the user's
real artifacts.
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
missing or unreadable auto directory; the daemon is shown to return the
saved figures and advice while the disk differs. Cleanup fixtures cover
budgets beside a pinned cache larger than them, a protected one and one in use;
a pressure run going past a skipped selection, waiting after nothing, a
shortfall or running out of time, measuring a reused inventory again, stopped
by a cancellation, and cleaning from memory on a full disk (bands included); one clock
for a run's scan and cleanup; a band yielding its locks to a build waiting
on them and stopping at the target; the registry's locks probed once and held
across its crates; a cleaned cache leaving the candidates until written to; and
the notes limit. Activity, clock, free-space,
mount-flag and GC-root location injection is internal Rust composition; no
CLI, configuration or session API can disable live activity checks or supply a
free-space reading.
