use crate::{
    caches::{self, CARGO_REGISTRY},
    model::{
        AGENT_SCRATCH, Candidate, Config, DISK_SPACE_LOW, GIB, Interrupted, NOTHING_LEFT, Policy,
        Run, SESSION_IN_USE, Snapshot, Trigger, now, now_ns, on_request, replan, revision, spare,
        used_since,
    },
    scan, state, tree,
    units::{self, Membership, Unit},
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, Stat};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File, Metadata},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

// Resolve every directory component with O_NOFOLLOW. Subsequent effects are
// relative to an open directory, never a freshly resolved absolute pathname.
fn directory(path: &Path) -> Result<File> {
    ensure!(path.is_absolute(), "Absolute artifact path required");
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
    let mut fd: File = rustix::fs::open("/", flags, Mode::empty())?.into();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => {
                fd = rustix::fs::openat(&fd, name, flags | OFlags::NOFOLLOW, Mode::empty())?.into()
            }
            _ => anyhow::bail!("Non-normal artifact path"),
        }
    }
    Ok(fd)
}
// tree() groups files by parent. Keep a single validated directory descriptor,
// bounding descriptor use while avoiding an absolute no-follow walk per file.
#[derive(Default)]
struct ParentDirectory<'t> {
    measured: BTreeMap<&'t Path, &'t Metadata>,
    current: Option<(PathBuf, File)>,
    #[cfg(test)]
    opens: usize,
}
impl<'t> ParentDirectory<'t> {
    fn new(dirs: &'t [(PathBuf, Metadata)]) -> Self {
        Self {
            measured: dirs
                .iter()
                .map(|(path, meta)| (path.as_path(), meta))
                .collect(),
            ..Default::default()
        }
    }
    // The measured parent of `path`, opened, and the name within it.
    fn entry<'p>(&mut self, path: &'p Path) -> Result<(&File, &'p OsStr)> {
        let parent = path.parent().context("Artifact parent")?;
        let name = path.file_name().context("Artifact name")?;
        let expected = *self.measured.get(parent).context("Unmeasured parent")?;
        Ok((self.get(parent, expected)?, name))
    }
    fn get(&mut self, path: &Path, expected: &Metadata) -> Result<&File> {
        let current = match self.current.take() {
            Some((current, fd)) if current == path => (current, fd),
            _ => {
                let fd = directory(path)?;
                let actual = fd.metadata()?;
                ensure!(
                    actual.dev() == expected.dev() && actual.ino() == expected.ino(),
                    "Artifact parent replaced"
                );
                #[cfg(test)]
                {
                    self.opens += 1;
                }
                (path.into(), fd)
            }
        };
        Ok(&self.current.insert(current).1)
    }
}
// The entry on disk is the measured one.
fn same(meta: &Metadata, actual: &Stat) -> bool {
    meta.dev() == actual.st_dev
        && meta.ino() == actual.st_ino
        && meta.len() == actual.st_size.cast_unsigned()
        && meta.mtime() == actual.st_mtime
        && meta.mtime_nsec().cast_unsigned() == actual.st_mtime_nsec
        && meta.ctime() == actual.st_ctime
        && meta.ctime_nsec().cast_unsigned() == actual.st_ctime_nsec
}
fn unchanged(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
        && a.st_nlink == b.st_nlink
        && a.st_mode == b.st_mode
}
// Lock files of download caches: every one survives and is held during removal.
fn is_lock(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|s| s.ends_with(".lock") || s == "gc.properties")
}
// Files a removal leaves in place. Cargo build outputs keep only the lock files
// at their root (Cargo's own three, or rustdoc's .lock at a doc root) and lock
// manifests: Cargo's held locks already exclude rustc, so its incremental
// session locks (incremental/*/s-*.lock) go with their sessions instead of
// leaving dead session directories behind. Every other cache, Cargo registry
// data included, keeps all its lock files; log batches keep their marker. An
// agent session keeps nothing: no tool shares it, and it goes as a whole.
pub(crate) fn kept(kind: &str, root: &Path, path: &Path) -> bool {
    if kind == AGENT_SCRATCH {
        return false;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if lock_manifest(path) || name == ".storage-completed.json" {
        return true;
    }
    if matches!(kind, "cargo" | "cargo-shared" | "cargo-aux") {
        path.parent() == Some(root) && (caches::CARGO_LOCKS.contains(&name) || name == ".lock")
    } else {
        is_lock(path)
    }
}
// Cargo treats a unit whose fingerprint is gone as dirty and rebuilds it, but
// trusts a fingerprint whose build-script output is gone and then fails
// (verified with Cargo 1.100). Fingerprints therefore go first, so a removal
// stopped at any file leaves a profile Cargo can rebuild. `first` tells the
// files that go first.
fn removal_order<'t>(
    files: &'t [(PathBuf, Metadata)],
    first: &'t dyn Fn(&Path) -> bool,
) -> impl Iterator<Item = &'t (PathBuf, Metadata)> {
    let early = move |(path, _): &&(PathBuf, Metadata)| first(path);
    let rest = move |entry: &&(PathBuf, Metadata)| !early(entry);
    files.iter().filter(early).chain(files.iter().filter(rest))
}
// A file under a Cargo fingerprint directory: legacy `.fingerprint/**`, or a
// unit's `build/<pkg>/<16 hex>/fingerprint/**`.
fn fingerprint(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    match relative.iter().collect::<Vec<_>>().as_slice() {
        [directory, _, ..] if *directory == ".fingerprint" => true,
        [build, _, unit, directory, _, ..] => {
            *build == "build" && *directory == "fingerprint" && caches::unit_hash(Path::new(unit))
        }
        _ => false,
    }
}
fn lock_manifest(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "Cargo.lock"
                    | "yarn.lock"
                    | "bun.lock"
                    | "poetry.lock"
                    | "uv.lock"
                    | "Pipfile.lock"
                    | "composer.lock"
                    | "Gemfile.lock"
                    | "flake.lock"
            )
        })
}
// An agent session's directory, or a cold unit's, keeps no place for a later
// user: once empty it goes too, if it is still the measured directory.
// Through its parent's no-follow handle; a directory that is not empty stays.
fn remove_empty_root(root: &Path, identity: (u64, u64)) -> bool {
    let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
        return false;
    };
    let Ok(fd) = directory(parent) else {
        return false;
    };
    rustix::fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|actual| (actual.st_dev, actual.st_ino) == identity)
        && rustix::fs::unlinkat(&fd, name, AtFlags::REMOVEDIR).is_ok()
}
// A package directory its last unit left empty goes too, so that the bounded
// probe recognizing a profile keeps finding units among the first entries of
// build/. Removing a directory removes nothing inside it: one that is not
// empty, or not a directory, stays.
fn remove_empty_directory(path: &Path) {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(fd) = directory(parent)
    {
        let _ = rustix::fs::unlinkat(&fd, name, AtFlags::REMOVEDIR);
    }
}
// Take both BSD and POSIX locks on a cache's own lock inode.
fn hold_lock(path: &Path) -> Result<File> {
    let file = File::from(rustix::fs::open(
        path,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
    rustix::fs::fcntl_lock(&file, FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}

// What establishes that the tree on disk is the one cleanup may remove.
#[derive(Clone, Copy)]
enum Expect<'a> {
    // The identity measured by the scan the plan came from.
    Measured(u64),
    // An earlier removal that stopped mid-tree. Its own unlinks changed the
    // fingerprint, so instead: the same root directory, and nothing in the
    // remaining tree written after that removal's last unlink. Every other
    // guard (recognition, containment, locks, tools, tracked source,
    // per-file identity) is unchanged.
    Resume(&'a Interrupted),
}
// A candidate revalidated for removal, with every lock that must stay held.
struct Verified {
    tree: tree::Tree,
    root: (u64, u64),
    _locks: Vec<caches::NativeLock>,
    _held: Vec<File>,
}
struct Removal {
    // Every measured file was visited and the empty directories pruned.
    complete: bool,
    // Something was unlinked, so the tree is no longer what it was.
    changed: bool,
    root: (u64, u64),
}
// What became of a band's listed units.
#[derive(Default)]
struct Pruned {
    listed: usize,
    removed: usize,
    skipped: usize,
    // Why the first skipped unit was skipped.
    first: Option<String>,
    // Why the profile's locks could not be taken again after a slice.
    yielded: Option<String>,
}
impl Pruned {
    // One unit's outcome. False when the cleanup stopped inside it.
    fn count(&mut self, unit: &Unit, outcome: Result<bool>) -> bool {
        match outcome {
            Ok(true) => self.removed += 1,
            Ok(false) => return false,
            Err(error) => {
                self.skipped += 1;
                let first = format!("{}: {error}", unit.path.display());
                self.first.get_or_insert(first);
            }
        }
        true
    }
}
impl Expect<'_> {
    // An interrupted removal is finished only in the directory it began in.
    fn root(self, identity: (u64, u64)) -> Result<()> {
        if let Expect::Resume(marker) = self
            && identity != (marker.dev, marker.ino)
        {
            return Err(Stale("Cache directory replaced since the interruption").into());
        }
        Ok(())
    }
}
// Measuring took time: each held lock must still be the inode at its path, or
// a tool could have locked a replacement and started.
fn still_in_place<'l>(locks: impl IntoIterator<Item = &'l caches::NativeLock>) -> Result<()> {
    if let Some(lock) = locks.into_iter().find(|lock| !lock.in_place()) {
        anyhow::bail!("Lock file replaced: {}", lock.path().display());
    }
    Ok(())
}
// Download caches use both POSIX and BSD locks where present. Preserve every
// lock inode, including those not currently locked, for later users. Cargo's
// synchronization inodes are its profile locks (held by the caller); build
// outputs can contain read-only Cargo.lock data files: preserve them without
// opening writable. Agent scratch has no native lock: a session's processes,
// checked last, are its only guard.
fn hold_locks(kind: &str, tree: &tree::Tree) -> Result<Vec<File>> {
    if kind.starts_with("cargo") || kind == AGENT_SCRATCH {
        return Ok(vec![]);
    }
    let files = tree.files.iter().map(|(file, _)| file.as_path());
    let locks = files.filter(|file| is_lock(file) && !lock_manifest(file));
    locks.map(hold_lock).collect()
}
// How long a band holds its profile's locks in one go, and how long it lets
// go of them between slices: Cargo waits on a lock it finds taken, and a
// waiting build is woken when it is released.
const SLICE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(100);
// The tree is not the one interrupted: forget the resumption, delete nothing.
#[derive(Debug)]
struct Stale(&'static str);
impl std::fmt::Display for Stale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Stale {}

// The shutdown worker. Uses the last measured plan: revalidation is mandatory;
// shutdown never walks the whole disk, waits on a scan, or widens the measured
// candidates. An attempt that cannot run is recorded so the panel can show it.
// `at` is the time ages and last use are judged against: now, except in tests.
pub fn shutdown(config: &Config, seconds: u64, at: u64) -> Result<Option<Run>> {
    let attempt = || -> Result<Option<Run>> {
        // Off (including an unreadable policy): nothing to do, nothing locked.
        if !Trigger::Shutdown.permitted(&state::policy(config, state::Access::Shared)) {
            return Ok(None);
        }
        let _exclusive = state::lock(config)?;
        let _announced = state::announce(config, state::Activity::Cleanup);
        let policy = state::policy(config, state::Access::Locked);
        if !Trigger::Shutdown.permitted(&policy) {
            return Ok(None);
        }
        // An unreadable inventory is set aside and means no inventory: this
        // attempt deletes nothing and is recorded as one that could not run.
        let Some(snapshot) =
            state::read::<Snapshot>(&state::file(config, state::SNAPSHOT), state::Access::Locked)?
        else {
            return Ok(None);
        };
        let cancel = AtomicBool::new(false);
        clean_locked(
            config,
            &policy,
            &snapshot,
            Trigger::Shutdown,
            &cancel,
            seconds,
            at,
        )
        .map(Some)
    };
    let result = attempt();
    // Best effort, and only while no other operation owns the history.
    if let Err(error) = &result
        && let Ok(Some(_exclusive)) = state::try_lock(config)
    {
        let at = now();
        let _ = state::record(
            config,
            &Run {
                started_at: at,
                finished_at: at,
                trigger: Trigger::Shutdown.name().into(),
                error: format!("{error:#}"),
                ..Default::default()
            },
        );
    }
    result
}

pub fn clean(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: Trigger,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    let _exclusive = state::lock(config)?;
    let _announced = state::announce(config, state::Activity::Cleanup);
    clean_locked(config, policy, snapshot, trigger, cancel, seconds, at)
}

// The caller owns the operation lock through cleanup and its follow-up scan.
// `seconds` is capped by the trigger's own limit.
pub(crate) fn clean_locked(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: Trigger,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    Cleanup::live(config).run(policy, snapshot, trigger, cancel, seconds, at)
}

// Whose candidates a cleanup may touch: everyone's, or only the owners a
// manual request names (candidate `project` paths).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owners<'a> {
    All,
    Only(&'a [PathBuf]),
}
impl Owners<'_> {
    // Whether a candidate or interrupted marker is within this cleanup's
    // reach. Kinds removed only on request are reached only by naming them.
    fn include(self, kind: &str, project: &Path) -> bool {
        match self {
            Self::All => !on_request(kind),
            Self::Only(owners) => owners.iter().any(|owner| owner == project),
        }
    }
}

// What a cleanup is given besides its plan: how long it may take (capped by
// its trigger's limit), notes from before it started, and, for a pressure run
// cleaning from a reused inventory, a fresh one to try once more from when it
// falls short. The fresh inventory notes its own failures on the run.
pub(crate) type Rescan<'a> = &'a dyn Fn(&mut Run) -> Option<Snapshot>;
#[derive(Default)]
pub(crate) struct Terms<'a> {
    pub(crate) seconds: u64,
    pub(crate) notes: Vec<String>,
    pub(crate) rescan: Option<Rescan<'a>>,
}
// A finished cleanup, and what tend decides the next pressure run by.
pub(crate) struct Outcome {
    pub(crate) run: Run,
    // A pressure run found nothing it could select ("Nothing left to clean").
    pub(crate) nothing: bool,
    // Something was removed after the inventory it last cleaned from.
    pub(crate) changed: bool,
}
impl Outcome {
    fn idle(run: Run) -> Self {
        Self {
            run,
            nothing: false,
            changed: false,
        }
    }
}
// Below its target after trying what it could: the next run tries again.
pub const SHORT: &str = "Free space still below the target";

// What a cleanup consults besides the files themselves, and whose candidates
// it may touch. Tests stand in for each; nothing outside this crate can.
#[derive(Clone, Copy)]
pub(crate) struct Cleanup<'a> {
    pub(crate) config: &'a Config,
    pub(crate) owners: Owners<'a>,
    pub(crate) activity: &'a dyn Fn(&str) -> bool,
    // Whether the time budget is spent; tests stop a removal mid-tree.
    pub(crate) expired: &'a dyn Fn(Instant) -> bool,
    // Available bytes on the filesystem holding home.
    pub(crate) available: &'a dyn Fn(&Path) -> Result<u64>,
    // Where this user's processes are listed; an agent session one of them
    // uses is refused.
    pub(crate) proc: &'a Path,
    // How long a band holds its profile's locks in one go.
    pub(crate) slice: Duration,
}
fn past(deadline: Instant) -> bool {
    Instant::now() >= deadline
}
fn live_available(home: &Path) -> Result<u64> {
    Ok(scan::space(home)?.available)
}
impl<'a> Cleanup<'a> {
    // The real processes, clock and filesystem.
    pub(crate) fn live(config: &'a Config) -> Self {
        Self {
            config,
            owners: Owners::All,
            activity: &caches::active,
            expired: &past,
            available: &live_available,
            proc: Path::new("/proc"),
            slice: SLICE,
        }
    }
    pub(crate) fn run(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        cancel: &AtomicBool,
        seconds: u64,
        at: u64,
    ) -> Result<Run> {
        let terms = Terms {
            seconds,
            ..Terms::default()
        };
        let outcome = self.attempt(policy, snapshot, trigger, cancel, at, terms);
        outcome.map(|outcome| outcome.run)
    }
    // A cleanup on `terms`, and what tend decides its next pressure run by.
    pub(crate) fn attempt(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        cancel: &AtomicBool,
        at: u64,
        terms: Terms,
    ) -> Result<Outcome> {
        self.config.validate()?;
        policy.validate()?;
        let mut run = Run {
            id: revision(),
            started_at: at,
            trigger: trigger.name().into(),
            ..Default::default()
        };
        for note in terms.notes {
            run.note(note);
        }
        if !trigger.permitted(policy) {
            return Ok(Outcome::idle(run));
        }
        let seconds = terms.seconds.min(trigger.seconds());
        let deadline = Instant::now() + Duration::from_secs(seconds);
        // Pressure stops once space is back at the target, whatever else it
        // selected; a skipped candidate does not stop it.
        let target = trigger == Trigger::Pressure;
        let target = target.then(|| policy.target_free_gib.saturating_mul(GIB));
        let mut pass = Pass::start(self, policy, cancel, deadline, run, target);
        let resuming = pass.resume(self.owners);
        self.sweep(&mut pass, snapshot, trigger, &resuming);
        // A reused inventory may be what fell short: measured again, once.
        if let Some(rescan) = terms.rescan
            && pass.short()
            && let Some(fresh) = rescan(&mut pass.run)
        {
            pass.measured = pass.run.removed;
            self.sweep(&mut pass, &fresh, trigger, &resuming);
        }
        let nothing = pass.target.is_some() && pass.conclude();
        let changed = pass.run.removed > pass.measured;
        let run = pass.finish();
        Ok(Outcome {
            run,
            nothing,
            changed,
        })
    }
    // One plan of `snapshot`, removed in order. The persisted plan is never
    // permission to expand the displayed selection: age and budgets are
    // recomputed against live free space, then a manual cleanup is
    // intersected with the selected eligible paths. Unknown free space is
    // never pressure. A pressure run still short of its target then goes on
    // to what free space may select beyond the plan.
    fn sweep(&self, pass: &mut Pass, snapshot: &Snapshot, trigger: Trigger, resuming: &[PathBuf]) {
        let available = pass.free().unwrap_or(u64::MAX);
        let checked = replan(snapshot, pass.policy, pass.at, trigger, available);
        pass.membership = self.membership(snapshot, &checked);
        let reach = |c: &&Candidate| {
            !resuming.iter().any(|path| c.path.starts_with(path))
                && self.owners.include(&c.kind, &c.project)
        };
        let chosen: Vec<_> = (checked.candidates.iter())
            .filter(|c| self.chosen(c, snapshot, trigger))
            .filter(reach)
            .collect();
        let fallback = fallback(&checked, pass, trigger);
        let fallback: Vec<_> = fallback.iter().filter(reach).collect();
        for phase in [chosen, fallback] {
            pass.remove_all(&phase);
            if pass.run.cancelled || pass.met {
                break;
            }
        }
    }
    // Whether the replanned candidate is to be removed. A manual cleanup
    // removes only what is still selected in the reviewed preview, an
    // unattended one what it selected itself. No plan selects a kind removed
    // only on request: naming its owner in a manual request is the selection.
    fn chosen(&self, candidate: &Candidate, reviewed: &Snapshot, trigger: Trigger) -> bool {
        if on_request(&candidate.kind) {
            return !trigger.unattended() && !candidate.protected;
        }
        let selected = |c: &Candidate| c.path == candidate.path && c.eligible;
        candidate.eligible && (trigger.unattended() || reviewed.candidates.iter().any(selected))
    }
    // The unit membership of the scan the snapshot's bands come from, only
    // when a band is selected: carried by an inventory just measured, saved
    // or not (a full disk), else the saved one.
    fn membership(&self, snapshot: &Snapshot, checked: &Snapshot) -> Option<Membership> {
        let selected = |c: &Candidate| units::band(&c.kind) && c.eligible;
        let scan = snapshot.unit_scan.as_ref()?;
        if !checked.candidates.iter().any(selected) {
            return None;
        }
        let carried = snapshot.membership.as_ref();
        match carried.filter(|membership| membership.revision == scan.revision) {
            Some(membership) => Some(membership.clone()),
            None => state::membership(self.config, &scan.revision),
        }
    }
}
// What a pressure run goes on to once its plan is done: the candidates free
// space may select that the plan left, oldest last use first, as selected for
// space. A profile whose band is selected is left to its band, which changes
// it. Other triggers never select by space.
fn fallback(checked: &Snapshot, pass: &Pass, trigger: Trigger) -> Vec<Candidate> {
    if trigger != Trigger::Pressure {
        return vec![];
    }
    let pruned: HashSet<&Path> = (checked.candidates.iter())
        .filter(|c| c.eligible && units::band(&c.kind))
        .filter_map(|c| units::profile_of(&c.path, &c.kind))
        .collect();
    let left = |c: &&Candidate| {
        !c.eligible && spare(c, pass.policy, pass.at) && !pruned.contains(c.path.as_path())
    };
    let selected = |c: &Candidate| Candidate {
        eligible: true,
        reason: DISK_SPACE_LOW.into(),
        ..c.clone()
    };
    checked
        .candidates
        .iter()
        .filter(left)
        .map(selected)
        .collect()
}

// Progress and history are reports, never deletion instructions. Failing to
// write them (a full disk is exactly when cleanup matters) must not stop the
// cleanup or turn its result into an error; the returned run says so.
struct Checkpoint {
    path: PathBuf,
    // False when an earlier run's checkpoint could not be recovered: keep it
    // for a later recovery rather than overwrite or delete it.
    owned: bool,
    failed: bool,
}
impl Checkpoint {
    fn save(&mut self, run: &mut Run) {
        if !self.owned {
            return;
        }
        if let Err(error) = state::save(&self.path, run)
            && !std::mem::replace(&mut self.failed, true)
        {
            eprintln!("storage-daemon: cleanup checkpoint not saved: {error:#}");
            run.note(format!("Progress checkpoint not saved: {error:#}"));
        }
    }
    fn finish(self, config: &Config, run: &mut Run) {
        match state::record(config, run) {
            Ok(()) => {
                if self.owned
                    && let Err(error) = state::remove_if_present(&self.path)
                {
                    // Recovery recognizes the recorded id; no duplicate row.
                    eprintln!("storage-daemon: cleanup checkpoint not removed: {error:#}");
                }
            }
            Err(error) => {
                eprintln!("storage-daemon: cleanup history not saved: {error:#}");
                run.note(format!("History not saved: {error:#}"));
                // Leave the final result for recovery. If even that fails,
                // drop the older progress rather than have recovery report
                // this finished run as interrupted with a lower bound.
                if self.owned && state::save(&self.path, run).is_err() {
                    let _ = state::remove_if_present(&self.path);
                }
            }
        }
    }
}

// One cleanup in progress: its limits, its report and the interrupted caches
// it leaves for the next cleanup.
struct Pass<'a> {
    config: &'a Config,
    policy: &'a Policy,
    activity: &'a dyn Fn(&str) -> bool,
    expired: &'a dyn Fn(Instant) -> bool,
    available: &'a dyn Fn(&Path) -> Result<u64>,
    proc: &'a Path,
    slice: Duration,
    cancel: &'a AtomicBool,
    deadline: Instant,
    // The free space a pressure run works towards; None for other triggers.
    target: Option<u64>,
    // Whether it was found reached; unknown free space counts as reached.
    met: bool,
    // `run.removed` when the inventory it cleans from was measured.
    measured: usize,
    // The Cargo registry's locks, while its crates are removed.
    registry: Option<Vec<caches::NativeLock>>,
    // The time the cleanup plans for; ages and last use are judged against it.
    at: u64,
    run: Run,
    checkpoint: Checkpoint,
    pending: Vec<Interrupted>,
    // Which units each band of the cleaned snapshot holds, when saved.
    membership: Option<Membership>,
}
impl<'a> Pass<'a> {
    fn start(
        cleanup: &Cleanup<'a>,
        policy: &'a Policy,
        cancel: &'a AtomicBool,
        deadline: Instant,
        run: Run,
        target: Option<u64>,
    ) -> Self {
        let config = cleanup.config;
        let mut pass = Self {
            config,
            policy,
            activity: cleanup.activity,
            expired: cleanup.expired,
            available: cleanup.available,
            proc: cleanup.proc,
            slice: cleanup.slice,
            cancel,
            deadline,
            target,
            met: false,
            measured: 0,
            registry: None,
            at: run.started_at,
            run,
            checkpoint: Checkpoint {
                path: state::checkpoint(config),
                owned: true,
                failed: false,
            },
            pending: vec![],
            membership: None,
        };
        if let Err(error) = state::recover(config) {
            pass.checkpoint.owned = false;
            pass.run.note(format!(
                "An earlier interrupted cleanup is not yet recorded: {error:#}"
            ));
        }
        pass.save_progress();
        pass.pending = match state::interrupted(config) {
            Ok(pending) => pending,
            Err(error) => {
                pass.run
                    .note(format!("Interrupted cleanups unavailable: {error:#}"));
                vec![]
            }
        };
        pass
    }
    fn stop(&self) -> bool {
        self.cancel.load(Ordering::Relaxed) || (self.expired)(self.deadline)
    }
    // Whether a pressure run's actual free space has reached its target.
    // Unknown counts as reached: without it, pressure has no reason to go on.
    fn reached(&mut self) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        self.met = self.met || self.free().is_none_or(|available| available >= target);
        self.met
    }
    // A pressure run still below its target, with time left.
    fn short(&mut self) -> bool {
        self.target.is_some() && !self.run.cancelled && !self.stop() && !self.reached()
    }
    // How a pressure run ended, noted: with nothing it could remove (it
    // removed and skipped nothing), or still short of the target. Whether it
    // found nothing.
    fn conclude(&mut self) -> bool {
        let (run, met) = (&self.run, self.met);
        let nothing = run.removed == 0 && run.skipped == 0 && !met && !run.cancelled;
        if nothing {
            self.run.note(NOTHING_LEFT.into());
        } else if self.short() {
            self.run.note(SHORT.into());
        }
        nothing
    }
    // Live free space, or None, noted once on the run.
    fn free(&mut self) -> Option<u64> {
        const UNAVAILABLE: &str = "Free space unavailable";
        let read = (self.available)(&self.config.home)
            .map_err(|error| format!("{UNAVAILABLE}: {error:#}"));
        if let Err(message) = &read
            && !self.run.details.iter().any(|d| d.starts_with(UNAVAILABLE))
        {
            self.run.note(message.clone());
        }
        read.ok()
    }
    fn save_progress(&mut self) {
        self.checkpoint.save(&mut self.run);
    }
    fn persist(&mut self) -> bool {
        let result = state::save_interrupted(self.config, &self.pending);
        if let Err(error) = &result {
            self.run
                .note(format!("Interrupted cleanups not saved: {error:#}"));
        }
        result.is_ok()
    }
    fn finish(self) -> Run {
        let Self {
            config,
            cancel,
            mut run,
            checkpoint,
            ..
        } = self;
        run.timed_out = run.cancelled && !cancel.load(Ordering::Relaxed);
        run.finished_at = now();
        checkpoint.finish(config, &mut run);
        run
    }
    // A removal that failed. False when it had already unlinked something.
    fn refused(&mut self, path: &Path, before: usize, error: &anyhow::Error) -> bool {
        self.run.skipped += 1;
        if self.run.removed == before {
            return true;
        }
        // Changed underneath the removal: something is using it. Never
        // resumed; the next scan measures it again.
        self.run.partial.push(path.into());
        self.run.note(format!(
            "{}: partially removed, then {error}",
            path.display()
        ));
        false
    }
    // Finish what an earlier run left half-deleted before anything else: a
    // partial node_modules or Gradle cache is broken, and the unlinks made it
    // look freshly written, so a scan would protect it as warm. Only markers
    // within this cleanup's reach (see Owners) are touched; every other one
    // is kept exactly as it was. Returns every marked path, so that none is
    // cleaned afresh.
    fn resume(&mut self, owners: Owners) -> Vec<PathBuf> {
        let markers = std::mem::take(&mut self.pending);
        let resuming: Vec<PathBuf> = markers.iter().map(|m| m.path.clone()).collect();
        let mut touched = false;
        for marker in markers {
            if !owners.include(&marker.kind, &marker.project) {
                self.pending.push(marker);
                continue;
            }
            touched = true;
            if self.stop() {
                self.run.cancelled = true;
                self.pending.push(marker);
                continue;
            }
            if let Some(kept) = self.finish_interrupted(marker) {
                self.pending.push(kept);
            }
            self.run.cancelled |= self.stop();
        }
        if touched {
            self.persist();
            self.save_progress();
        }
        resuming
    }
    // The marker to keep for a later cleanup, if any.
    fn finish_interrupted(&mut self, marker: Interrupted) -> Option<Interrupted> {
        let candidate = marker.candidate();
        let shown = marker.path.display().to_string();
        if !caches::resumable(self.config, &candidate) || self.policy.pins(&marker.path) {
            self.run.note(format!(
                "{shown}: no longer a recognized, unpinned cache; left as is"
            ));
            return None;
        }
        let before = self.run.removed;
        match self.remove(&candidate, Expect::Resume(&marker)) {
            Ok(removal) if removal.complete => {
                self.run.resumed.push(marker.path);
                None
            }
            Ok(removal) => {
                self.run.partial.push(marker.path.clone());
                self.run.note(format!(
                    "{shown}: still partially removed; continuing at the next cleanup"
                ));
                Some(if removal.changed {
                    Interrupted {
                        at_ns: now_ns(),
                        ..marker
                    }
                } else {
                    marker
                })
            }
            Err(error) if error.is::<Stale>() => {
                self.run.note(format!("{shown}: {error}; left as is"));
                None
            }
            Err(error) => self.refused(&marker.path, before, &error).then(|| {
                self.run
                    .note(format!("{shown}: completion deferred: {error}"));
                marker
            }),
        }
    }
    // Each candidate in order, until stopped or at a pressure run's target.
    // The Cargo registry's crates go together where the first comes, under
    // one taking of its locks.
    fn remove_all(&mut self, candidates: &[&Candidate]) {
        let mut registry = false;
        for candidate in candidates {
            if self.stop() {
                self.run.cancelled = true;
                return;
            }
            if self.reached() {
                return;
            }
            if candidate.kind != CARGO_REGISTRY {
                self.clean(candidate);
            } else if !std::mem::replace(&mut registry, true) {
                let crates = candidates.iter().filter(|c| c.kind == CARGO_REGISTRY);
                self.clean_registry(crates);
            }
        }
    }
    // Crates of the Cargo registry, holding its two package-cache locks for
    // all of them and for no longer. Locks Cargo holds skip every crate,
    // counted in one note rather than one each.
    fn clean_registry<'c>(&mut self, crates: impl Iterator<Item = &'c &'c Candidate>) {
        let home = &self.config.home;
        let locks = match caches::native_locks(CARGO_REGISTRY, home, home) {
            Ok(locks) => locks,
            Err(error) => {
                let count = crates.count();
                self.run.skipped += count;
                self.run.note(format!(
                    "Cargo registry: {count} crates skipped, its locks are taken: {error}"
                ));
                return;
            }
        };
        self.registry = Some(locks);
        for candidate in crates {
            if self.stop() || self.reached() {
                break;
            }
            self.clean(candidate);
        }
        self.registry = None;
    }
    fn clean(&mut self, candidate: &Candidate) {
        let path = &candidate.path;
        if !caches::recognized(self.config, candidate) || self.policy.pins(path) {
            self.run.skipped += 1;
            self.run
                .note(format!("Preserved unrecognized path {}", path.display()));
            return;
        }
        if units::band(&candidate.kind) {
            self.prune(candidate);
        } else {
            self.clean_whole(candidate);
        }
        self.run.cancelled |= self.stop();
        self.save_progress();
    }
    fn clean_whole(&mut self, candidate: &Candidate) {
        let path = &candidate.path;
        let before = self.run.removed;
        match self.remove(candidate, Expect::Measured(candidate.fingerprint)) {
            Ok(removal) if removal.complete || !removal.changed => {}
            Ok(removal) => {
                self.run.partial.push(path.clone());
                let resumable = self.pending.len() < 64 && {
                    self.pending.push(Interrupted::new(candidate, removal.root));
                    self.persist()
                };
                let next = if resumable {
                    "it is finished first at the next cleanup"
                } else {
                    "it waits for a later scan"
                };
                self.run.note(format!(
                    "{}: partially removed when cleanup stopped; {next}",
                    path.display()
                ));
            }
            Err(error) => {
                if self.refused(path, before, &error) {
                    self.run.note(format!("{}: {error}", path.display()));
                }
            }
        }
    }
    // A band: each cold unit its scan listed, removed alone under the
    // profile's locks. A unit that fails a check is skipped and the band goes
    // on. Nothing is ever resumed: the next scan lists what is left.
    fn prune(&mut self, band: &Candidate) {
        let shown = band.path.display().to_string();
        match self.prune_units(band) {
            Ok(pruned) if pruned.skipped > 0 || pruned.yielded.is_some() => {
                self.run.skipped += 1;
                let mut note = format!(
                    "{shown}: removed {} of {} units",
                    pruned.removed, pruned.listed
                );
                if let Some(first) = &pruned.first {
                    note.push_str(&format!(", skipped {}; first: {first}", pruned.skipped));
                }
                if let Some(why) = &pruned.yielded {
                    note.push_str(&format!("; then yielded the profile to a build: {why}"));
                }
                self.run.note(note);
            }
            Ok(_) => {}
            Err(error) => {
                self.run.skipped += 1;
                self.run.note(format!("{shown}: {error}"));
            }
        }
    }
    // The checks the band's profile would pass to be removed whole, then each
    // unit's own. Between units the band stops for time, cancellation and a
    // pressure run's target, and after each slice it lets go of the profile's
    // locks so that a waiting build gets in: if they cannot be taken again,
    // the rest of the band waits for the next cleanup. A lock replaced
    // meanwhile stops the band.
    fn prune_units(&mut self, band: &Candidate) -> Result<Pruned> {
        let profile = units::profile_of(&band.path, &band.kind).context("Not a band")?;
        let listed = self.listed(band)?;
        let mut locks = caches::native_locks("cargo", profile, &self.config.home)?;
        ensure!(!(self.activity)("cargo"), "Active ecosystem tools");
        ensure!(
            !caches::contains_tracked(profile)?,
            "Artifact now contains tracked source"
        );
        let bound = units::bound(self.policy);
        let mut pruned = Pruned {
            listed: listed.len(),
            ..Default::default()
        };
        let mut held = Instant::now();
        for (index, unit) in listed.iter().enumerate() {
            if self.stop() || self.reached() {
                break;
            }
            if index > 0 && held.elapsed() >= self.slice {
                match self.retake(profile, locks) {
                    Ok(taken) => locks = taken,
                    Err(error) => {
                        pruned.yielded = Some(error.to_string());
                        break;
                    }
                }
                held = Instant::now();
            }
            if !pruned.count(unit, self.prune_unit(band, unit, bound, &locks)) {
                break;
            }
            still_in_place(&locks)?;
        }
        Ok(pruned)
    }
    // The units the scan listed in a band. They were judged cold by the
    // scan's clock: a clock behind it could make a unit used since look as
    // old as it was then.
    fn listed(&self, band: &Candidate) -> Result<Vec<Unit>> {
        const UNAVAILABLE: &str = "Unit membership unavailable; scan again";
        let membership = self.membership.as_ref().context(UNAVAILABLE)?;
        let listed = membership.bands.get(&band.path).context(UNAVAILABLE)?;
        ensure!(self.at >= membership.scanned_at, "Clock is behind the scan");
        Ok(listed.clone())
    }
    // Lets go of a profile's locks so that a waiting build gets in, then
    // takes them again.
    fn retake(
        &self,
        profile: &Path,
        locks: Vec<caches::NativeLock>,
    ) -> Result<Vec<caches::NativeLock>> {
        drop(locks);
        std::thread::sleep(PAUSE);
        caches::native_locks("cargo", profile, &self.config.home)
    }
    // One listed unit, if it is still the unit the scan measured and still
    // cold: fingerprint/ first, then the rest, then the unit itself. False when
    // the cleanup stopped inside it.
    fn prune_unit(
        &mut self,
        band: &Candidate,
        unit: &Unit,
        bound: u64,
        locks: &[caches::NativeLock],
    ) -> Result<bool> {
        ensure!(unit.placed(&band.kind), "Not a unit");
        let path = band.path.join(&unit.path);
        let tree = tree::tree(&path, "cargo", self.cancel, self.deadline)?;
        ensure!(
            tree.summary.fingerprint == unit.fingerprint,
            "Unit changed since scan"
        );
        ensure!(
            self.at.saturating_sub(tree.summary.newest) >= bound,
            "Unit used since scan"
        );
        let run = path.join("run");
        ensure!(
            band.kind != units::CARGO_UNITS || !tree.dirs.iter().any(|(dir, _)| *dir == run),
            "Build-script run unit"
        );
        // The band stops once a lock is no longer the one taken.
        still_in_place(locks)?;
        let root = tree.dirs.first().filter(|(dir, _)| *dir == path);
        let (_, root) = root.context("Unit root unmeasured")?;
        let identity = (root.dev(), root.ino());
        let verified = Verified {
            tree,
            root: identity,
            _locks: vec![],
            _held: vec![],
        };
        let fingerprints = path.join("fingerprint");
        let first = |file: &Path| file.starts_with(&fingerprints);
        if !self
            .unlink_tree("cargo", &path, &verified, &first)?
            .complete
        {
            return Ok(false);
        }
        ensure!(remove_empty_root(&path, identity), "Unit not empty");
        if band.kind == units::CARGO_UNITS
            && let Some(package) = path.parent()
        {
            remove_empty_directory(package);
        }
        Ok(true)
    }
    fn remove(&mut self, candidate: &Candidate, expect: Expect) -> Result<Removal> {
        let verified = self.verify(candidate, expect)?;
        self.unlink(candidate, &verified)
    }
    fn verify(&self, candidate: &Candidate, expect: Expect) -> Result<Verified> {
        let (path, kind) = (&candidate.path, candidate.kind.as_str());
        let root = directory(path)?.metadata()?;
        let identity = (root.dev(), root.ino());
        expect.root(identity)?;
        ensure!(
            kind != "logs" || caches::completed_logs(path),
            "Log completion changed"
        );
        // The registry's locks are held for all its crates at once, when they
        // are; an interrupted crate finished on its own takes them itself.
        let batch = self.registry.as_deref().filter(|_| kind == CARGO_REGISTRY);
        let locks = match batch {
            Some(_) => vec![],
            None => caches::native_locks(kind, path, &self.config.home)?,
        };
        ensure!(!(self.activity)(kind), "Active ecosystem tools");
        let tree = tree::tree(path, kind, self.cancel, self.deadline)?;
        self.expected(candidate, expect, &tree)?;
        ensure!(
            root.ino() == fs::metadata(path)?.ino(),
            "Artifact root replaced"
        );
        // Agent scratch is outside every workspace: no checkout owns it.
        ensure!(
            kind == AGENT_SCRATCH || !caches::contains_tracked(path)?,
            "Artifact now contains tracked source"
        );
        still_in_place(locks.iter().chain(batch.unwrap_or_default()))?;
        let held = hold_locks(kind, &tree)?;
        ensure!(!(self.activity)(kind), "Cache became active");
        ensure!(
            kind != AGENT_SCRATCH || !caches::Processes::read(self.proc).using(path),
            SESSION_IN_USE
        );
        Ok(Verified {
            tree,
            root: identity,
            _locks: locks,
            _held: held,
        })
    }
    // The freshly measured tree is the one the plan or the interruption left.
    fn expected(&self, candidate: &Candidate, expect: Expect, tree: &tree::Tree) -> Result<()> {
        match expect {
            Expect::Measured(fingerprint) => {
                ensure!(
                    tree.summary.fingerprint == fingerprint,
                    "Artifact changed since scan"
                );
                // Reads move atime only, outside the fingerprint: only the
                // freshly measured last use shows a cache used since the scan.
                // An explicit request for a kind removed only on request is
                // not held back by the warm window.
                ensure!(
                    on_request(&candidate.kind)
                        || !used_since(candidate, self.policy, self.at, tree.summary.newest),
                    "Used since scan"
                );
            }
            // Its own unlinks moved ctime: never judged by last use.
            Expect::Resume(marker) if tree.summary.written > marker.at_ns => {
                return Err(Stale("Cache written since the interruption").into());
            }
            Expect::Resume(_) => {}
        }
        Ok(())
    }
    fn unlink(&mut self, candidate: &Candidate, verified: &Verified) -> Result<Removal> {
        let (root, kind) = (candidate.path.as_path(), candidate.kind.as_str());
        let cargo = matches!(kind, "cargo" | "cargo-shared");
        let first = |path: &Path| cargo && fingerprint(root, path);
        let mut removal = self.unlink_tree(kind, root, verified, &first)?;
        if kind == AGENT_SCRATCH && removal.complete && remove_empty_root(root, verified.root) {
            removal.changed = true;
        }
        Ok(removal)
    }
    // Every measured file of a verified tree, `first` first, then the empty
    // directories below its root. Kept files, and files that appeared, keep
    // their directories.
    fn unlink_tree(
        &mut self,
        kind: &str,
        root: &Path,
        verified: &Verified,
        first: &dyn Fn(&Path) -> bool,
    ) -> Result<Removal> {
        let tree = &verified.tree;
        let mut parents = ParentDirectory::new(&tree.dirs);
        let mut removal = Removal {
            complete: true,
            changed: false,
            root: verified.root,
        };
        let files = removal_order(&tree.files, first);
        let keep = |path: &Path| kept(kind, root, path);
        self.unlink_files(files, &keep, &mut parents, &mut removal)?;
        if removal.complete {
            self.remove_directories(root, tree, &mut parents, &mut removal)?;
        }
        Ok(removal)
    }
    // Each file in turn that is not kept, until the cleanup has to stop.
    fn unlink_files<'t>(
        &mut self,
        files: impl Iterator<Item = &'t (PathBuf, Metadata)>,
        keep: &dyn Fn(&Path) -> bool,
        parents: &mut ParentDirectory,
        removal: &mut Removal,
    ) -> Result<()> {
        let mut unlinked = HashMap::new();
        for (path, meta) in files {
            if self.stop() {
                removal.complete = false;
                break;
            }
            if keep(path) {
                continue;
            }
            let (fd, name) = parents.entry(path)?;
            self.unlink_file(fd, name, meta, &mut unlinked)?;
            removal.changed = true;
        }
        Ok(())
    }
    // Keep the profile root and all lock-bearing ancestors. Removing empty
    // directories cannot erase newly created files: ENOTEMPTY leaves them intact.
    fn remove_directories(
        &self,
        root: &Path,
        tree: &tree::Tree,
        parents: &mut ParentDirectory,
        removal: &mut Removal,
    ) -> Result<()> {
        for (path, meta) in tree.dirs.iter().rev().filter(|(path, _)| path != root) {
            if self.stop() {
                removal.complete = false;
                break;
            }
            let (fd, name) = parents.entry(path)?;
            let actual = rustix::fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if (meta.dev(), meta.ino()) == (actual.st_dev, actual.st_ino)
                && rustix::fs::unlinkat(fd, name, AtFlags::REMOVEDIR).is_ok()
            {
                removal.changed = true;
            }
        }
        Ok(())
    }
    fn unlink_file(
        &mut self,
        fd: &File,
        name: &OsStr,
        meta: &Metadata,
        unlinked: &mut HashMap<(u64, u64), Stat>,
    ) -> Result<()> {
        let actual = rustix::fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let inode = (actual.st_dev, actual.st_ino);
        ensure!(
            unlinked
                .get(&inode)
                .map_or_else(|| same(meta, &actual), |last| unchanged(last, &actual)),
            "Artifact changed before deletion"
        );
        // Keep an inode handle for internally hard-linked Cargo outputs. Our own
        // unlink changes ctime/link count; record exactly that resulting metadata
        // rather than treating every later link as an external write.
        let handle = rustix::fs::openat(
            fd,
            name,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        ensure!(
            unchanged(&actual, &rustix::fs::fstat(&handle)?),
            "Artifact replaced before deletion"
        );
        rustix::fs::unlinkat(fd, name, AtFlags::empty())?;
        if actual.st_nlink == 1 {
            self.run.reclaimed += actual.st_blocks.cast_unsigned() * 512;
        }
        self.run.removed += 1;
        if actual.st_nlink > 1 {
            unlinked.insert(inode, rustix::fs::fstat(&handle)?);
        } else {
            unlinked.remove(&inode);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AtFlags, Cleanup, File, Owners, ParentDirectory, Path, PathBuf, caches, fs, state,
    };
    use crate::model::{Config, DAY, Policy, Run, Snapshot, Trigger, now, plan};
    use crate::scan;
    use std::{
        cell::Cell,
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    fn config(home: &Path) -> Config {
        Config {
            home: home.into(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            agent_scratch: None,
            state_directory: None,
            // Shutdown cleanup is opt-in; these fixtures exercise it armed.
            policy: Policy {
                shutdown_enabled: true,
                ..Default::default()
            },
        }
    }
    fn idle(_: &str) -> bool {
        false
    }
    // Free space far above any target: never pressure.
    fn plenty(_: &Path) -> anyhow::Result<u64> {
        Ok(u64::MAX)
    }
    fn until_deadline(deadline: Instant) -> bool {
        Instant::now() >= deadline
    }
    fn measured(config: &Config, at: u64, activity: &dyn Fn(&str) -> bool) -> Snapshot {
        let cancel = AtomicBool::new(false);
        let mut snapshot = scan::scan_with_activity(
            config,
            &config.policy,
            &cancel,
            activity,
            Path::new("/proc"),
            (scan::Observation::Quick(None), now()),
        )
        .unwrap();
        plan(&mut snapshot, &config.policy, at, Trigger::Manual, u64::MAX);
        snapshot
    }
    // One cleanup under the operation lock, as clean_locked runs it.
    fn run(
        config: &Config,
        snapshot: &Snapshot,
        trigger: Trigger,
        at: u64,
        activity: &dyn Fn(&str) -> bool,
        expired: &dyn Fn(Instant) -> bool,
    ) -> Run {
        let _operation = state::lock(config).unwrap();
        let cleanup = Cleanup {
            owners: Owners::All,
            config,
            activity,
            expired,
            available: &plenty,
            proc: Path::new("/proc"),
            slice: super::SLICE,
        };
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(&config.policy, snapshot, trigger, &cancel, 30, at);
        run.unwrap()
    }
    fn noted(run: &Run, prefix: &str) -> bool {
        run.details.iter().any(|d| d.contains(prefix))
    }

    #[test]
    fn one_parent_handle_serves_many_files_and_replacements_are_refused() {
        let temporary = tempfile::tempdir().unwrap();
        let parent = temporary.path().canonicalize().unwrap().join("parent");
        fs::create_dir(&parent).unwrap();
        let expected = fs::metadata(&parent).unwrap();
        let mut cache = ParentDirectory::default();
        for i in 0..1000 {
            let name = i.to_string();
            fs::write(parent.join(&name), "artifact").unwrap();
            let fd = cache.get(&parent, &expected).unwrap();
            rustix::fs::unlinkat(fd, name.as_str(), AtFlags::empty()).unwrap();
        }
        assert_eq!(cache.opens, 1);
        // Opening a new parent always checks its measured identity.
        cache.current = None;
        fs::rename(&parent, parent.with_file_name("saved")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(cache.get(&parent, &expected).is_err());
        fs::remove_dir(&parent).unwrap();
        std::os::unix::fs::symlink(parent.with_file_name("saved"), &parent).unwrap();
        assert!(cache.get(&parent, &expected).is_err());
        // Entries of a parent the tree never measured are refused.
        assert!(cache.entry(&parent.join("file")).is_err());
    }

    // A shared cache, or node_modules, with one data file and a fake /proc
    // whose only process can be renamed into a cache writer.
    fn shared_cache(suffix: &str) -> (tempfile::TempDir, Config, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let cache = home.join(suffix);
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("data"), "reproducible data").unwrap();
        let proc = home.join("proc");
        fs::create_dir_all(proc.join("123")).unwrap();
        fs::write(proc.join("123/cmdline"), b"pipewire\0").unwrap();
        (temp, config(&home), cache, proc)
    }
    #[test]
    fn shared_caches_recheck_tools_at_deletion_and_shutdown_after_tools_exit() {
        use std::os::unix::fs::PermissionsExt;
        for (suffix, kind, writer) in [
            (".npm/_cacache/content-v2/sha512/ab", "node", "npm"),
            (".npm/_npx/job", "node", "node"),
            (
                ".gradle/caches/9.0",
                "gradle",
                "java\0org.gradle.launcher.daemon.bootstrap.GradleDaemon",
            ),
            (".cache/pip/http-v2", "python", "python3\0-m\0pip"),
            (".cache/bun/pkg", "node", "bun"),
            (".cache/.bun/install/cache/pkg", "node", "bun"),
            (".cache/ms-playwright/chromium-123", "playwright", "node"),
            ("Projects/web/node_modules", "node-modules", "node"),
        ] {
            let (_temp, config, cache, proc) = shared_cache(suffix);
            if kind == "node-modules" {
                for manifest in ["package.json", "package-lock.json"] {
                    fs::write(cache.parent().unwrap().join(manifest), "{}").unwrap();
                }
            }
            let original = config.home.join("source.js");
            fs::write(&original, "source").unwrap();
            if matches!(kind, "node" | "node-modules" | "playwright") {
                std::os::unix::fs::symlink(&original, cache.join("external-link")).unwrap();
            }
            fs::write(cache.join("cache.lock"), "").unwrap();
            let manifest = cache.join("Cargo.lock");
            fs::write(&manifest, "immutable dependency manifest").unwrap();
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o444)).unwrap();
            let activity = |kind: &str| caches::active_in(kind, &proc);
            let at = now() + 31 * DAY;
            let preview = measured(&config, at, &activity);
            assert_eq!(preview.candidates.len(), 1, "{suffix}");
            assert!(preview.candidates[0].eligible, "{suffix}: {preview:?}");
            fs::write(proc.join("123/cmdline"), writer).unwrap();
            let blocked = run(
                &config,
                &preview,
                Trigger::Manual,
                at,
                &activity,
                &until_deadline,
            );
            assert_eq!((blocked.removed, blocked.skipped), (0, 1), "{suffix}");
            let active_preview = measured(&config, at, &activity);
            assert!(active_preview.candidates[0].activity_blocked);
            assert!(!active_preview.candidates[0].eligible);
            fs::write(proc.join("123/cmdline"), "pipewire-pulse").unwrap();
            let run = run(
                &config,
                &active_preview,
                Trigger::Shutdown,
                at,
                &activity,
                &until_deadline,
            );
            assert!(run.removed >= 1, "{suffix}: {:?}", run.details);
            assert_eq!(run.skipped, 0, "{suffix}: {:?}", run.details);
            assert!(!cache.join("data").exists());
            assert!(cache.join("cache.lock").exists());
            assert_eq!(
                fs::read_to_string(manifest).unwrap(),
                "immutable dependency manifest"
            );
            assert_eq!(fs::read_to_string(original).unwrap(), "source");
        }
    }
    #[test]
    fn native_shared_cache_locks_block_deletion_even_without_a_named_tool() {
        let (_temp, config, cache, proc) = shared_cache(".gradle/caches/9.0");
        let lock_path = cache.join("fileHashes.lock");
        fs::write(&lock_path, "").unwrap();
        let lock = File::open(&lock_path).unwrap();
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
        let activity = |kind: &str| caches::active_in(kind, &proc);
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &activity);
        let blocked = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &activity,
            &until_deadline,
        );
        assert_eq!(blocked.skipped, 1);
        assert!(cache.join("data").exists());
        drop(lock);
        let run = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &activity,
            &until_deadline,
        );
        assert_eq!(run.removed, 1);
        assert!(lock_path.exists());
    }

    #[test]
    fn a_cache_with_thousands_of_lock_files_is_cleaned_within_the_units_descriptor_limit() {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        // Cleanup holds every lock file open while removing. The units allow
        // 65,536 descriptors (nix/module.nix); a soft limit of 1,024 failed
        // every Gradle cleanup with EMFILE.
        let limit = getrlimit(Resource::Nofile);
        let units = Rlimit {
            current: Some(65_536.min(limit.maximum.unwrap_or(u64::MAX))),
            maximum: limit.maximum,
        };
        setrlimit(Resource::Nofile, units).unwrap();
        let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
        for i in 0..3700 {
            let directory = cache.join((i % 37).to_string());
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(format!("{i}.lock")), "").unwrap();
        }
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &idle);
        let run = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &idle,
            &until_deadline,
        );
        assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
        assert!(!cache.join("data").exists());
        assert_eq!(files(&cache), 3700);
    }
    #[test]
    fn cargo_registry_locks_are_probed_once_and_held_across_its_crates() {
        use rustix::fs::{FlockOperation, flock};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let config = config(&home);
        let cargo = home.join(".cargo");
        let sources = cargo.join("registry/src/index.crates.io-0");
        let crates = ["a-1.0.0", "b-2.0.0", "c-0.1.0"].map(|name| sources.join(name));
        for krate in &crates {
            fs::create_dir_all(krate.join("src")).unwrap();
            fs::write(krate.join("Cargo.toml"), "[package]").unwrap();
            fs::write(krate.join("src/lib.rs"), "pub fn f() {}").unwrap();
        }
        for lock in [".package-cache", ".package-cache-mutate"] {
            fs::write(cargo.join(lock), "").unwrap();
        }
        // A Cargo holds the package cache through the inventory and the first
        // cleanup: every crate is held back alike, and skipped in one note.
        let cache = File::open(cargo.join(".package-cache")).unwrap();
        flock(&cache, FlockOperation::NonBlockingLockExclusive).unwrap();
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &idle);
        assert_eq!(preview.candidates.len(), 3);
        assert!(preview.candidates.iter().all(|c| c.activity_blocked));
        let skipped = run(
            &config,
            &preview,
            Trigger::Shutdown,
            at,
            &idle,
            &until_deadline,
        );
        assert_eq!(
            (skipped.removed, skipped.skipped),
            (0, 3),
            "{:?}",
            skipped.details
        );
        assert_eq!(skipped.details.len(), 1, "{:?}", skipped.details);
        assert!(skipped.details[0].starts_with("Cargo registry: 3 crates skipped"));
        // Free: taken once and held from the first crate to the last.
        drop(cache);
        let gone = || crates.iter().filter(|c| !c.join("src").exists()).count();
        let held = Cell::new(true);
        let expired = |_| {
            if (1..3).contains(&gone()) {
                let cache = File::open(cargo.join(".package-cache")).unwrap();
                let free = flock(&cache, FlockOperation::NonBlockingLockExclusive).is_ok();
                held.set(held.get() && !free);
            }
            false
        };
        let run = run(&config, &preview, Trigger::Shutdown, at, &idle, &expired);
        assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
        assert_eq!(gone(), 3);
        assert!(held.get());
        for lock in [".package-cache", ".package-cache-mutate"] {
            assert!(cargo.join(lock).is_file());
        }
    }

    #[test]
    fn a_cleaned_cache_is_no_candidate_until_written_to_again() {
        use std::os::unix::fs::MetadataExt;
        // A Gradle cache keeps its lock files and gc.properties, and its
        // directories while they hold them.
        let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
        fs::create_dir_all(cache.join("hashes/empty")).unwrap();
        fs::write(cache.join("hashes/fileHashes.lock"), "").unwrap();
        fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
        fs::write(cache.join("gc.properties"), "").unwrap();
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &idle);
        assert_eq!(preview.candidates.len(), 1);
        let cleaned = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &idle,
            &until_deadline,
        );
        assert_eq!(cleaned.removed, 2, "{:?}", cleaned.details);
        fs::create_dir_all(cache.join("hashes/empty")).unwrap();
        // Only kept files and an empty directory: measured, never offered.
        let emptied = measured(&config, at, &idle);
        assert!(emptied.candidates.is_empty(), "{:?}", emptied.candidates);
        let root = config.home.join(".gradle/caches");
        let row = emptied.usage.iter().find(|u| u.path == root).unwrap();
        let own = fs::metadata(&cache).unwrap().blocks() * 512;
        assert!(row.bytes >= own && own > 0, "{row:?}");
        // Written to again, it is a candidate again.
        fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
        let again = measured(&config, at, &idle);
        assert_eq!(again.candidates.len(), 1);
        assert_eq!(again.candidates[0].path, cache);
        assert!(again.candidates[0].eligible);
    }

    // A node_modules with several files under one package directory.
    fn node_modules() -> (tempfile::TempDir, Config, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let project = home.join("Projects/web");
        let modules = project.join("node_modules");
        fs::create_dir_all(modules.join("pkg/lib")).unwrap();
        fs::write(project.join("package.json"), "{}").unwrap();
        fs::write(project.join("package-lock.json"), "{}").unwrap();
        for name in ["a.js", "b.js", "c.js", "lib/d.js"] {
            fs::write(modules.join("pkg").join(name), name).unwrap();
        }
        (temp, config(&home), modules)
    }
    fn files(path: &Path) -> usize {
        fs::read_dir(path)
            .unwrap()
            .flatten()
            .map(|entry| match entry.file_type().unwrap().is_dir() {
                true => files(&entry.path()),
                false => 1,
            })
            .sum()
    }
    fn history(config: &Config) -> Vec<Run> {
        state::load(&state::directory(config).join("history.json"))
            .unwrap()
            .unwrap_or_default()
    }
    struct Full;
    impl Full {
        fn on(names: &[&'static str]) -> Self {
            state::FULL.with_borrow_mut(|full| *full = names.to_vec());
            Self
        }
    }
    impl Drop for Full {
        fn drop(&mut self) {
            state::FULL.with_borrow_mut(Vec::clear);
        }
    }
    // A shutdown whose budget runs out after one unlink: the loop check, one
    // file, then the budget is spent. It resumes a pending marker first.
    fn interrupt(config: &Config) -> Run {
        let calls = Cell::new(0);
        let expired = |_| {
            calls.set(calls.get() + 1);
            calls.get() > 2
        };
        let at = now() + 31 * DAY;
        let snapshot = measured(config, at, &idle);
        run(config, &snapshot, Trigger::Shutdown, at, &idle, &expired)
    }
    fn manual(config: &Config, activity: &dyn Fn(&str) -> bool) -> Run {
        let snapshot = measured(config, now(), &idle);
        run(
            config,
            &snapshot,
            Trigger::Manual,
            now(),
            activity,
            &until_deadline,
        )
    }

    #[test]
    fn a_full_disk_does_not_stop_deletion_or_turn_it_into_a_failure() {
        let (_temp, config, modules) = node_modules();
        let checkpoint = state::checkpoint(&config);
        {
            let _full = Full::on(&["running.json", "history.json"]);
            let at = now() + 31 * DAY;
            let snapshot = measured(&config, at, &idle);
            let run = run(
                &config,
                &snapshot,
                Trigger::Shutdown,
                at,
                &idle,
                &until_deadline,
            );
            assert_eq!(run.removed, 4, "{:?}", run.details);
            assert_eq!(files(&modules), 0);
            assert!(run.error.is_empty() && !run.cancelled);
            assert!(noted(&run, "Progress checkpoint not saved"));
            assert!(noted(&run, "History not saved"));
            assert!(!checkpoint.exists() && history(&config).is_empty());
        }
        // Only history full: the finished result waits in the checkpoint and is
        // recovered once, as finished rather than interrupted.
        let (_temp, config, _) = node_modules();
        let checkpoint = state::checkpoint(&config);
        let run = {
            let _full = Full::on(&["history.json"]);
            interrupt(&config)
        };
        assert!(noted(&run, "History not saved"));
        let saved: Run = state::load(&checkpoint).unwrap().unwrap();
        assert_eq!(
            (saved.id.as_str(), saved.finished_at),
            (run.id.as_str(), run.finished_at)
        );
        state::recover(&config).unwrap();
        state::recover(&config).unwrap();
        let recorded = history(&config);
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            (recorded[0].id.as_str(), recorded[0].removed),
            (run.id.as_str(), 1)
        );
        assert!(!noted(&recorded[0], "Previous cleanup interrupted"));
        // A checkpoint whose run already reached history is not recorded twice.
        state::save(&checkpoint, &recorded[0]).unwrap();
        state::recover(&config).unwrap();
        assert_eq!(history(&config).len(), 1);
        assert!(!checkpoint.exists());
        // A dead run's checkpoint that cannot be recorded yet survives the next
        // cleanup unchanged, and is recorded once space returns.
        let dead = Run {
            id: "dead".into(),
            removed: 7,
            ..Default::default()
        };
        state::save(&checkpoint, &dead).unwrap();
        {
            let _full = Full::on(&["history.json"]);
            assert!(noted(&manual(&config, &idle), "An earlier interrupted"));
        }
        let kept: Run = state::load(&checkpoint).unwrap().unwrap();
        assert_eq!((kept.id.as_str(), kept.removed), ("dead", 7));
        state::recover(&config).unwrap();
        let recorded = history(&config);
        assert_eq!(recorded[0].id, "dead");
        assert!(recorded[0].cancelled);
        assert_eq!(recorded.iter().filter(|r| r.id == "dead").count(), 1);
    }

    #[test]
    fn an_interrupted_removal_is_finished_first_despite_looking_freshly_written() {
        let (_temp, config, modules) = node_modules();
        let run = interrupt(&config);
        assert!(run.timed_out && run.cancelled);
        assert_eq!(run.removed, 1);
        assert_eq!(run.partial, vec![modules.clone()]);
        assert_eq!(files(&modules), 3);
        let pending = state::interrupted(&config).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, "node-modules");
        // Stopped again while finishing it: still pending, from its last unlink.
        let run = interrupt(&config);
        assert_eq!((run.removed, files(&modules)), (1, 2));
        assert_eq!(run.partial, vec![modules.clone()]);
        assert!(run.resumed.is_empty() && noted(&run, "still partially removed"));
        let again = state::interrupted(&config).unwrap();
        assert_eq!(again.len(), 1);
        assert!(again[0].at_ns > pending[0].at_ns);
        // The bug: the unlinks made the broken cache look warm.
        let fresh = measured(&config, now(), &idle);
        assert!(!fresh.candidates[0].eligible);
        // A manual cleanup with nothing selected still finishes it first.
        let run = manual(&config, &idle);
        assert_eq!(run.resumed, vec![modules.clone()], "{:?}", run.details);
        assert_eq!(run.removed, 2);
        assert_eq!(files(&modules), 0);
        assert!(modules.is_dir(), "the cache root itself is kept");
        assert!(modules.parent().unwrap().join("package.json").exists());
        assert!(state::interrupted(&config).unwrap().is_empty());
        let recorded = history(&config);
        assert_eq!(recorded[0].resumed, vec![modules.clone()]);
        assert_eq!(recorded[2].partial, vec![modules]);
    }

    #[test]
    fn resumption_keeps_every_other_guard_and_forgets_changed_caches() {
        // A tool in use defers it; the marker stays and nothing is deleted.
        let (_temp, config, modules) = node_modules();
        interrupt(&config);
        let run = manual(&config, &|_| true);
        assert_eq!((run.skipped, files(&modules)), (1, 3));
        assert_eq!(state::interrupted(&config).unwrap().len(), 1);
        // Written after the interruption: no longer ours to finish.
        std::thread::sleep(Duration::from_millis(50));
        fs::write(modules.join("pkg/new.js"), "installed again").unwrap();
        let run = manual(&config, &idle);
        assert_eq!(run.removed, 0, "{:?}", run.details);
        assert_eq!(files(&modules), 4);
        assert!(state::interrupted(&config).unwrap().is_empty());

        // Forgotten and left untouched once it no longer qualifies.
        type Change = fn(&mut Config, &Path);
        let changes: [(&str, Change, usize); 3] = [
            (
                "no longer recognizable as node_modules",
                |_, modules| fs::remove_file(modules.with_file_name("package-lock.json")).unwrap(),
                3,
            ),
            (
                "pinned since",
                |config, modules| {
                    config.policy.excluded_projects = vec![modules.parent().unwrap().into()];
                },
                3,
            ),
            (
                "replaced by a new directory at the same path",
                |_, modules| {
                    fs::rename(modules, modules.with_file_name("old")).unwrap();
                    fs::create_dir_all(modules.join("pkg")).unwrap();
                    fs::write(modules.join("pkg/a.js"), "fresh").unwrap();
                },
                1,
            ),
        ];
        for (case, change, left) in changes {
            let (_temp, mut config, modules) = node_modules();
            interrupt(&config);
            change(&mut config, &modules);
            let run = manual(&config, &idle);
            assert_eq!((run.removed, files(&modules)), (0, left), "{case}");
            assert!(state::interrupted(&config).unwrap().is_empty(), "{case}");
        }

        // An unrecordable or unreadable marker leaves today's behavior:
        // nothing resumes.
        let (_temp, config, modules) = node_modules();
        let run = {
            let _full = Full::on(&["resume.json"]);
            interrupt(&config)
        };
        assert!(noted(&run, "waits for a later scan"));
        assert!(state::interrupted(&config).unwrap().is_empty());
        manual(&config, &idle);
        assert_eq!(files(&modules), 3);
        let (_temp, config, modules) = node_modules();
        interrupt(&config);
        fs::write(state::directory(&config).join("resume.json"), "{").unwrap();
        assert!(noted(
            &manual(&config, &idle),
            "Interrupted cleanups unavailable"
        ));
        assert_eq!(files(&modules), 3);
    }

    #[test]
    fn an_owner_scoped_cleanup_touches_only_the_named_owners_caches_and_markers() {
        // Two owners (workspace roots), each with a node_modules of four files.
        let (_temp, mut config, projects) = node_modules();
        let work = config.home.join("Work/web/node_modules");
        fs::create_dir_all(work.join("pkg")).unwrap();
        for manifest in ["package.json", "package-lock.json"] {
            fs::write(work.with_file_name(manifest), "{}").unwrap();
        }
        for name in ["a.js", "b.js", "c.js", "d.js"] {
            fs::write(work.join("pkg").join(name), name).unwrap();
        }
        config.workspace_roots.push(config.home.join("Work"));
        let owner = |root: &str| vec![config.home.join(root)];
        // The first in plan order, Projects', is left half-removed.
        interrupt(&config);
        let marked = state::interrupted(&config).unwrap();
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].project, owner("Projects")[0]);
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        assert!(snapshot.candidates.iter().all(|c| c.eligible));
        let only = |owners: &[PathBuf]| {
            let _operation = state::lock(&config).unwrap();
            let cleanup = Cleanup {
                owners: Owners::Only(owners),
                activity: &idle,
                available: &plenty,
                ..Cleanup::live(&config)
            };
            let cancel = AtomicBool::new(false);
            let run = cleanup.run(&config.policy, &snapshot, Trigger::Manual, &cancel, 30, at);
            run.unwrap()
        };
        // Work alone: Projects' selected cache and its marker stay as they were.
        let run = only(&owner("Work"));
        assert_eq!((run.removed, run.skipped), (4, 0), "{:?}", run.details);
        assert!(run.resumed.is_empty());
        assert_eq!((files(&work), files(&projects)), (0, 3));
        assert_eq!(state::interrupted(&config).unwrap(), marked);
        // Projects: its marker is finished, and nothing else is left.
        let run = only(&owner("Projects"));
        assert_eq!(run.resumed, vec![projects.clone()], "{:?}", run.details);
        assert_eq!(files(&projects), 0);
        assert!(state::interrupted(&config).unwrap().is_empty());
    }

    // Cargo 1.100's check-only profile: both locks and one unit, no
    // incremental/. Without build/ it is no longer recognizable as a profile.
    fn checked_profile() -> (tempfile::TempDir, Config, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let profile = home.join("Projects/p/target/debug");
        let unit = profile.join("build/pkg/0123456789abcdef");
        fs::create_dir_all(unit.join("fingerprint")).unwrap();
        fs::create_dir(profile.join("examples")).unwrap();
        for name in [".cargo-build-lock", ".cargo-lock"] {
            fs::write(profile.join(name), "").unwrap();
        }
        fs::write(unit.join("fingerprint/lib-pkg"), "fingerprint").unwrap();
        (temp, config(&home), profile)
    }
    #[test]
    fn an_interrupted_cargo_profile_is_finished_after_its_units_are_gone() {
        let (_temp, config, profile) = checked_profile();
        // Stopped while pruning directories: build/ is gone, examples/ is not.
        let expired = |_| !profile.join("build").exists();
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        let stopped = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
        assert_eq!(stopped.partial, vec![profile.clone()], "{stopped:?}");
        assert!(profile.join("examples").is_dir());
        assert!(measured(&config, at, &idle).candidates.is_empty());
        // Its lock set and the marker's root identity are enough to finish it.
        let finished = manual(&config, &idle);
        assert_eq!(finished.resumed, vec![profile.clone()], "{finished:?}");
        assert!(!profile.join("examples").exists());
        for name in [".cargo-build-lock", ".cargo-lock"] {
            assert!(profile.join(name).is_file(), "{name}");
        }
        assert!(state::interrupted(&config).unwrap().is_empty());
        // A lock set alone is never a fresh candidate.
        let candidate = crate::model::Candidate {
            path: profile.clone(),
            kind: "cargo".into(),
            ..Default::default()
        };
        assert!(!caches::recognized(&config, &candidate));
        assert!(caches::resumable(&config, &candidate));
    }

    #[test]
    fn a_selection_that_is_no_longer_recognized_is_preserved() {
        let (_temp, config, modules) = node_modules();
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        fs::remove_file(modules.with_file_name("package-lock.json")).unwrap();
        let run = run(
            &config,
            &snapshot,
            Trigger::Manual,
            at,
            &idle,
            &until_deadline,
        );
        assert_eq!((run.removed, run.skipped), (0, 1));
        assert!(noted(&run, "Preserved unrecognized path"));
        assert_eq!(files(&modules), 4);
    }

    #[test]
    fn each_trigger_has_its_own_time_cap_and_opt_in() {
        let (_temp, config, modules) = node_modules();
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        // Unattended runs while the machine is up need their own opt-in.
        let (off, on) = (config.policy.attended_only(), config.policy.clone());
        let on = Policy {
            auto_enabled: true,
            shutdown_enabled: true,
            ..on
        };
        for (trigger, seconds) in [
            (Trigger::Manual, 300),
            (Trigger::Shutdown, 45),
            (Trigger::Pressure, 600),
            (Trigger::Housekeeping, 600),
        ] {
            let deadline = Cell::new(None);
            let expired = |limit: Instant| {
                deadline.set(Some(limit));
                true
            };
            let cleanup = Cleanup {
                config: &config,
                owners: Owners::All,
                activity: &idle,
                expired: &expired,
                available: &plenty,
                proc: Path::new("/proc"),
                slice: super::SLICE,
            };
            let cancel = AtomicBool::new(false);
            let _operation = state::lock(&config).unwrap();
            let started = Instant::now();
            let run = cleanup.run(&off, &snapshot, trigger, &cancel, u64::MAX, at);
            let run = run.unwrap();
            assert_eq!(run.trigger, trigger.name());
            assert_eq!(
                deadline.get().is_none(),
                trigger.unattended(),
                "{trigger:?}"
            );
            let run = cleanup.run(&on, &snapshot, trigger, &cancel, u64::MAX, at);
            assert!(run.unwrap().timed_out, "{trigger:?}");
            let limit = deadline.get().unwrap() - started;
            let cap = Duration::from_secs(seconds);
            assert!(
                limit >= cap && limit < cap + Duration::from_secs(5),
                "{trigger:?}"
            );
            assert_eq!(files(&modules), 4);
        }
    }

    // Cold node_modules in several projects, past the warm window but inside
    // retention at `at`: only free space selects them.
    fn cold_projects(count: usize) -> (tempfile::TempDir, Config, Vec<PathBuf>, u64) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let mut config = config(&home);
        config.policy.auto_enabled = true;
        let modules = (0..count)
            .map(|i| {
                let project = home.join(format!("Projects/web{i}"));
                fs::create_dir_all(project.join("node_modules/pkg")).unwrap();
                for manifest in ["package.json", "package-lock.json"] {
                    fs::write(project.join(manifest), "{}").unwrap();
                }
                fs::write(project.join("node_modules/pkg/index.js"), "module").unwrap();
                project.join("node_modules")
            })
            .collect();
        (temp, config, modules, now() + 3 * DAY)
    }
    #[test]
    fn pressure_rechecks_free_space_between_caches_and_stops_at_the_target() {
        use crate::model::GIB;
        let (_temp, config, _, at) = cold_projects(3);
        let snapshot = measured(&config, at, &idle);
        let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
        // The first changed after the scan: refused, and pressure goes on.
        fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
        // Low when planned and before each of the first two; the target is
        // reached before the third.
        let reads = Cell::new(0);
        let available = |_: &Path| {
            reads.set(reads.get() + 1);
            Ok(if reads.get() <= 3 {
                10 * GIB
            } else {
                200 * GIB
            })
        };
        let cleanup = Cleanup {
            config: &config,
            owners: Owners::All,
            activity: &idle,
            expired: &until_deadline,
            available: &available,
            proc: Path::new("/proc"),
            slice: super::SLICE,
        };
        let cancel = AtomicBool::new(false);
        let pressure = |trigger| {
            let _operation = state::lock(&config).unwrap();
            let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 600, at);
            run.unwrap()
        };
        // Housekeeping finds nothing old enough.
        assert_eq!(pressure(Trigger::Housekeeping).removed, 0);
        reads.set(0);
        let run = pressure(Trigger::Pressure);
        assert_eq!((run.removed, run.skipped), (1, 1), "{:?}", run.details);
        assert!(noted(&run, "Artifact changed since scan"));
        assert_eq!(reads.get(), 4);
        assert_eq!(files(&order[0]), 2);
        assert_eq!(files(&order[1]), 0);
        assert_eq!(files(&order[2]), 1);
        // Unknown free space stops pressure before it removes anything.
        let unknown = |_: &Path| anyhow::bail!("statvfs failed");
        let cleanup = Cleanup {
            available: &unknown,
            ..cleanup
        };
        let _operation = state::lock(&config).unwrap();
        let run = cleanup.run(
            &config.policy,
            &snapshot,
            Trigger::Pressure,
            &cancel,
            600,
            at,
        );
        let run = run.unwrap();
        assert_eq!(run.removed, 0);
        assert!(noted(&run, "Free space unavailable"));
        assert_eq!(files(&order[2]), 1);
    }

    #[test]
    fn a_pressure_run_goes_on_past_a_skipped_selection_to_other_cold_caches() {
        use crate::model::{GIB, replan};
        let (_temp, config, _, at) = cold_projects(3);
        let mut snapshot = measured(&config, at, &idle);
        let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
        // The oldest looks large enough to reach the target alone, so the
        // plan selects only it, and it changed after the scan.
        snapshot.candidates[0].bytes = 200 * GIB;
        let planned = replan(&snapshot, &config.policy, at, Trigger::Pressure, 10 * GIB);
        let selected: Vec<_> = planned.candidates.iter().filter(|c| c.eligible).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].path, order[0]);
        fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
        // Each cache removed stands in for 70 GiB: the target of 150 GiB is
        // reached once the other two are gone.
        let gone = || order.iter().filter(|m| files(m) == 0).count() as u64;
        let available = |_: &Path| Ok(10 * GIB + 70 * GIB * gone());
        let cleanup = Cleanup {
            available: &available,
            activity: &idle,
            ..Cleanup::live(&config)
        };
        let _operation = state::lock(&config).unwrap();
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(
            &config.policy,
            &snapshot,
            Trigger::Pressure,
            &cancel,
            600,
            at,
        );
        let run = run.unwrap();
        assert_eq!((run.removed, run.skipped), (2, 1), "{:?}", run.details);
        assert!(noted(&run, "Artifact changed since scan"));
        assert_eq!(files(&order[0]), 2);
        assert_eq!(gone(), 2);
    }

    // Both Cargo layouts with a build-script run unit (run output and out/),
    // the compile units around it and a binary hard-linked at the root.
    fn build_script_profile(legacy: bool) -> (tempfile::TempDir, Config, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let profile = home.join("Projects/p/target/debug");
        let (locks, entries): (&[&str], &[&str]) = if legacy {
            (
                &[".cargo-lock"],
                &[
                    ".fingerprint/pkg-0a/run-build-script-build-script-build",
                    ".fingerprint/pkg-0a/run-build-script-build-script-build.json",
                    ".fingerprint/app-0b/bin-app",
                    "build/pkg-0a/out/gen.rs",
                    "build/pkg-0a/output",
                    "build/pkg-0a/root-output",
                    "deps/libpkg-0a.rlib",
                    "deps/app-0b",
                ],
            )
        } else {
            (
                &[".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"],
                &[
                    "build/pkg/0123456789abcdef/fingerprint/run-build-script-build-script-build",
                    "build/pkg/0123456789abcdef/out/gen.rs",
                    "build/pkg/0123456789abcdef/run/output",
                    "build/pkg/0123456789abcdef/run/root-output",
                    "build/pkg/fedcba9876543210/fingerprint/lib-pkg",
                    "build/pkg/fedcba9876543210/out/libpkg.rlib",
                    "build/app/00112233445566aa/fingerprint/bin-app",
                    "build/app/00112233445566aa/out/app-0b",
                    "incremental/app-1abc/s-h0-x1/query-cache.bin",
                ],
            )
        };
        for name in locks {
            fs::create_dir_all(&profile).unwrap();
            fs::write(profile.join(name), "").unwrap();
        }
        for entry in entries {
            let path = profile.join(entry);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, entry).unwrap();
        }
        let binary = entries.iter().find(|e| e.ends_with("app-0b")).unwrap();
        fs::hard_link(profile.join(binary), profile.join("app")).unwrap();
        (temp, config(&home), profile)
    }
    fn tree_files(path: &Path) -> std::collections::BTreeSet<PathBuf> {
        let mut found = std::collections::BTreeSet::new();
        for entry in fs::read_dir(path).unwrap().flatten() {
            match entry.file_type().unwrap().is_dir() {
                true => found.extend(tree_files(&entry.path())),
                false => _ = found.insert(entry.path()),
            }
        }
        found
    }
    #[test]
    fn a_removal_stopped_at_any_file_leaves_no_fingerprint_without_its_output() {
        for legacy in [true, false] {
            let (_temp, _, profile) = build_script_profile(legacy);
            let files = tree_files(&profile).len();
            let mut stopped_at = std::collections::BTreeSet::new();
            // The candidate loop checks once, then once per file, kept or not.
            for checks in 2..=files {
                let (_temp, config, profile) = build_script_profile(legacy);
                let before = tree_files(&profile);
                let calls = Cell::new(0);
                let expired = |_| {
                    calls.set(calls.get() + 1);
                    calls.get() > checks
                };
                let at = now() + 31 * DAY;
                let snapshot = measured(&config, at, &idle);
                let run = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
                stopped_at.insert(run.removed);
                let after = tree_files(&profile);
                let fingerprint = |path: &&PathBuf| super::fingerprint(&profile, path);
                let left = after.iter().filter(fingerprint).count();
                let gone: Vec<_> = before.difference(&after).collect();
                let outputs_gone = gone.iter().filter(|p| !fingerprint(p)).count();
                assert!(
                    left == 0 || outputs_gone == 0,
                    "legacy {legacy}: {left} fingerprints left, {gone:?} gone"
                );
            }
            // Every point between the first and the last unlink was tried.
            let locks = if legacy { 1 } else { 3 };
            assert!(
                stopped_at.is_superset(&(1..files - locks).collect()),
                "{stopped_at:?}"
            );
        }
    }

    // An agent scratch root beside a cold node_modules, and a fake /proc
    // whose only process uses nothing.
    const SESSION: &str = "0b5e7c1a-1111-4222-8333-944455556666";
    const OTHER: &str = "7d731a9d-dcc5-48cd-81ed-2f12bf9c30c3";
    struct Scratch {
        _temp: tempfile::TempDir,
        config: Config,
        root: PathBuf,
        proc: PathBuf,
    }
    impl Scratch {
        fn new() -> Self {
            let (temp, mut config, _) = node_modules();
            config.policy.auto_enabled = true;
            let root = config.home.join(format!("t/claude-{}", caches::uid()));
            config.agent_scratch = Some(root.clone());
            let proc = config.home.join("proc");
            fs::create_dir_all(proc.join("123")).unwrap();
            fs::write(proc.join("123/cmdline"), b"pipewire\0").unwrap();
            let scratch = Self {
                _temp: temp,
                config,
                root,
                proc,
            };
            for id in [SESSION, OTHER] {
                let session = scratch.session(id);
                for directory in ["scratchpad", "tasks", "started"] {
                    fs::create_dir_all(session.join(directory)).unwrap();
                }
                fs::write(session.join("scratchpad/notes.md"), vec![b'n'; 9000]).unwrap();
            }
            scratch
        }
        fn session(&self, id: &str) -> PathBuf {
            self.root.join("-p").join(id)
        }
        fn measured(&self, at: u64) -> Snapshot {
            let cancel = AtomicBool::new(false);
            let (config, proc) = (&self.config, &self.proc);
            let quick = (scan::Observation::Quick(None), now());
            let mut snapshot =
                scan::scan_with_activity(config, &config.policy, &cancel, &idle, proc, quick)
                    .unwrap();
            plan(&mut snapshot, &config.policy, at, Trigger::Manual, u64::MAX);
            snapshot
        }
        // A cleanup as the service or tend runs it, here with little space.
        fn run(&self, snapshot: &Snapshot, trigger: Trigger, owners: &[&str]) -> Run {
            let owners: Vec<_> = owners.iter().map(|id| self.session(id)).collect();
            let low = |_: &Path| Ok(crate::model::GIB);
            let cleanup = Cleanup {
                owners: match owners.as_slice() {
                    [] => Owners::All,
                    named => Owners::Only(named),
                },
                activity: &idle,
                available: &low,
                proc: &self.proc,
                ..Cleanup::live(&self.config)
            };
            let _operation = state::lock(&self.config).unwrap();
            let cancel = AtomicBool::new(false);
            let policy = &self.config.policy;
            let run = cleanup.run(policy, snapshot, trigger, &cancel, 60, now());
            run.unwrap()
        }
        fn sessions(snapshot: &Snapshot) -> Vec<&crate::model::Candidate> {
            let kind = |c: &&crate::model::Candidate| c.kind == crate::model::AGENT_SCRATCH;
            snapshot.candidates.iter().filter(kind).collect()
        }
    }

    #[test]
    fn agent_sessions_are_listed_and_removed_only_when_a_request_names_one() {
        use crate::model::{AGENT_SCRATCH, ON_REQUEST};
        let scratch = Scratch::new();
        let (root, slug) = (&scratch.root, scratch.root.join("-p"));
        // Measured as usage only: other layouts, other names, symlinks.
        fs::create_dir_all(root.join("bundled-skills/2.1.331")).unwrap();
        fs::write(
            root.join("bundled-skills/2.1.331/SKILL.md"),
            vec![b's'; 9000],
        )
        .unwrap();
        fs::write(root.join(format!("cache-break-state-{SESSION}.json")), "{}").unwrap();
        let upper = SESSION.to_uppercase();
        for name in ["not-a-session", upper.as_str(), &SESSION[..35]] {
            fs::create_dir_all(slug.join(name)).unwrap();
            fs::write(slug.join(name).join("file"), "kept").unwrap();
        }
        let nested = scratch.session(SESSION).join("scratchpad").join(OTHER);
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(root.join(OTHER)).unwrap();
        let elsewhere = scratch.config.home.join("elsewhere");
        fs::create_dir_all(elsewhere.join(OTHER)).unwrap();
        let linked = "11111111-2222-4333-8444-555555555555";
        std::os::unix::fs::symlink(elsewhere.join(OTHER), slug.join(linked)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("-linked")).unwrap();
        let at = now() + 31 * DAY;
        let snapshot = scratch.measured(at);
        let sessions = Scratch::sessions(&snapshot);
        let paths: Vec<_> = sessions.iter().map(|c| c.path.clone()).collect();
        assert_eq!(paths, [scratch.session(SESSION), scratch.session(OTHER)]);
        for session in &sessions {
            // Its own owner, with size and last use, never reclaimable now.
            assert_eq!(session.project, session.path);
            assert!(session.bytes >= 9000 && session.newest > 0, "{session:?}");
            assert!(!session.eligible && !session.protected && !session.activity_blocked);
            assert_eq!(session.reason, ON_REQUEST);
        }
        let usage = snapshot.usage.iter().find(|u| &u.path == root).unwrap();
        assert_eq!(usage.category, "agent scratch");
        let listed: u64 = sessions.iter().map(|c| c.bytes).sum();
        assert!(usage.bytes >= listed + 9000, "{usage:?}");
        assert!(snapshot.candidates.iter().any(|c| c.eligible));
        // No unattended trigger, and no manual cleanup that names no owner,
        // touches a session, under pressure or not.
        for trigger in [
            Trigger::Shutdown,
            Trigger::Housekeeping,
            Trigger::Pressure,
            Trigger::Manual,
        ] {
            scratch.run(&snapshot, trigger, &[]);
            for id in [SESSION, OTHER] {
                assert!(scratch.session(id).join("scratchpad/notes.md").exists());
            }
        }
        // Named, it goes, written just now or not; the other stays.
        let snapshot = scratch.measured(now());
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
        assert!(!scratch.session(SESSION).exists());
        assert!(scratch.session(OTHER).join("scratchpad/notes.md").exists());
        assert!(slug.join("not-a-session/file").exists());
        assert!(caches::recognized(
            &scratch.config,
            &crate::model::Candidate {
                path: scratch.session(OTHER),
                kind: AGENT_SCRATCH.into(),
                ..Default::default()
            }
        ));
        // Changed since the scan: refused like any other candidate.
        fs::write(scratch.session(OTHER).join("tasks/new"), "new").unwrap();
        let run = scratch.run(&snapshot, Trigger::Manual, &[OTHER]);
        assert_eq!((run.removed, run.skipped), (0, 1));
        assert!(noted(&run, "Artifact changed since scan"));
    }

    #[test]
    fn an_agent_session_in_use_is_marked_and_refused() {
        use crate::model::SESSION_IN_USE;
        type Uses = fn(&Path, &Path);
        let uses: [(&str, Uses); 5] = [
            ("its id on a command line", |process, _| {
                let command = format!("claude\0--session-id={SESSION}\0");
                fs::write(process.join("cmdline"), command).unwrap();
            }),
            ("its working directory", |process, session| {
                fs::write(process.join("cmdline"), "bash\0").unwrap();
                let cwd = session.join("scratchpad");
                std::os::unix::fs::symlink(cwd, process.join("cwd")).unwrap();
            }),
            ("an open file", |process, session| {
                fs::write(process.join("cmdline"), "bash\0").unwrap();
                fs::create_dir(process.join("fd")).unwrap();
                let file = session.join("scratchpad/notes.md");
                std::os::unix::fs::symlink(file, process.join("fd/3")).unwrap();
            }),
            ("a process that cannot be read", |process, _| {
                fs::create_dir_all(process.join("cmdline")).unwrap();
            }),
            (
                "its id on a privileged process's command line",
                |process, _| {
                    let command = format!("resume\0{SESSION}\0");
                    fs::write(process.join("cmdline"), command).unwrap();
                    deny_descriptors(process);
                },
            ),
        ];
        // What the kernel does for a process holding privileges the reader
        // lacks: its descriptors are refused.
        fn deny_descriptors(process: &Path) {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir(process.join("fd")).unwrap();
            fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o000)).unwrap();
        }
        fn allow_descriptors(process: &Path) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o700));
        }
        // Such a process that does not name a session uses none.
        let scratch = Scratch::new();
        let privileged = scratch.proc.join("789");
        fs::create_dir(&privileged).unwrap();
        fs::write(privileged.join("cmdline"), "Hyprland\0").unwrap();
        deny_descriptors(&privileged);
        let snapshot = scratch.measured(now());
        assert!(
            Scratch::sessions(&snapshot)
                .iter()
                .all(|c| !c.activity_blocked)
        );
        allow_descriptors(&privileged);
        for (case, uses) in uses {
            let scratch = Scratch::new();
            let process = scratch.proc.join("456");
            fs::create_dir(&process).unwrap();
            uses(&process, &scratch.session(SESSION));
            let snapshot = scratch.measured(now());
            let sessions = Scratch::sessions(&snapshot);
            let in_use = |id: &str| {
                let session = sessions.iter().find(|c| c.path == scratch.session(id));
                let session = session.unwrap();
                assert!(!session.eligible, "{case}");
                (session.activity_blocked, session.reason == SESSION_IN_USE)
            };
            assert_eq!(in_use(SESSION), (true, true), "{case}");
            let everything = case.contains("cannot be read");
            assert_eq!(in_use(OTHER), (everything, everything), "{case}");
            let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
            assert_eq!((run.removed, run.skipped), (0, 1), "{case}");
            assert!(noted(&run, SESSION_IN_USE), "{case}: {:?}", run.details);
            assert!(
                scratch
                    .session(SESSION)
                    .join("scratchpad/notes.md")
                    .exists()
            );
            // Once that process is gone the same request removes it.
            allow_descriptors(&process);
            fs::remove_dir_all(&process).unwrap();
            let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
            assert_eq!(
                (run.removed, run.skipped),
                (1, 0),
                "{case}: {:?}",
                run.details
            );
            assert!(!scratch.session(SESSION).exists(), "{case}");
        }
    }

    #[test]
    fn a_named_session_is_unlinked_without_following_anything_out_of_it() {
        use std::os::unix::fs::symlink;
        let scratch = Scratch::new();
        let session = scratch.session(SESSION);
        let outside = scratch.config.home.join("outside");
        fs::create_dir_all(outside.join("dir")).unwrap();
        fs::create_dir_all(outside.join("repo.git/objects")).unwrap();
        for (name, contents) in [
            ("keep.txt", "kept"),
            ("dir/inner.txt", "inner"),
            ("hard.txt", "linked"),
            ("repo.git/HEAD", "ref: refs/heads/main"),
            ("repo.git/objects/blob", "object"),
        ] {
            fs::write(outside.join(name), contents).unwrap();
        }
        symlink(outside.join("keep.txt"), session.join("tasks/a.output")).unwrap();
        symlink(outside.join("dir"), session.join("dir-link")).unwrap();
        fs::hard_link(outside.join("hard.txt"), session.join("hard")).unwrap();
        // A nested repository, a worktree and a link pointing at a repository
        // outside, and source manifests and lock files beside them.
        let repo = session.join("scratchpad/repo");
        fs::create_dir_all(repo.join(".git/objects/ab")).unwrap();
        for name in [
            ".git/HEAD",
            ".git/objects/ab/cd",
            "Cargo.toml",
            "package.json",
        ] {
            fs::write(repo.join(name), name).unwrap();
        }
        for name in ["Cargo.lock", "index.lock"] {
            fs::write(repo.join(name), name).unwrap();
        }
        fs::create_dir_all(session.join("scratchpad/worktree")).unwrap();
        let gitdir = format!("gitdir: {}", outside.join("repo.git").display());
        fs::write(session.join("scratchpad/worktree/.git"), gitdir).unwrap();
        fs::create_dir_all(session.join("scratchpad/linked")).unwrap();
        symlink(
            outside.join("repo.git"),
            session.join("scratchpad/linked/.git"),
        )
        .unwrap();
        // A socket and a FIFO a session left behind.
        let socket = std::os::unix::net::UnixListener::bind(session.join("s")).unwrap();
        drop(socket);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            session.join("fifo"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let snapshot = scratch.measured(now());
        let listed = Scratch::sessions(&snapshot);
        let candidate = listed.iter().find(|c| c.path == session).unwrap();
        assert!(!candidate.protected, "{candidate:?}");
        // Stopped after one unlink: kept for a request that names it again.
        let before = files(&session);
        let expired = |_| files(&session) < before;
        let named = [session.clone()];
        let stopped = {
            let _operation = state::lock(&scratch.config).unwrap();
            let cleanup = Cleanup {
                owners: Owners::Only(&named),
                activity: &idle,
                expired: &expired,
                available: &plenty,
                proc: &scratch.proc,
                ..Cleanup::live(&scratch.config)
            };
            let cancel = AtomicBool::new(false);
            let policy = &scratch.config.policy;
            let run = cleanup.run(policy, &snapshot, Trigger::Manual, &cancel, 60, now());
            run.unwrap()
        };
        assert_eq!(stopped.partial, vec![session.clone()], "{stopped:?}");
        let marked = state::interrupted(&scratch.config).unwrap();
        assert_eq!(marked[0].kind, crate::model::AGENT_SCRATCH);
        assert!(caches::resumable(&scratch.config, &marked[0].candidate()));
        // Neither an unattended run nor a request for everything finishes it.
        for trigger in [Trigger::Shutdown, Trigger::Pressure, Trigger::Manual] {
            let run = scratch.run(&snapshot, trigger, &[]);
            assert!(run.resumed.is_empty(), "{trigger:?}");
            assert_eq!(state::interrupted(&scratch.config).unwrap(), marked);
        }
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!(run.resumed, vec![session.clone()], "{:?}", run.details);
        assert!(!session.exists());
        assert!(state::interrupted(&scratch.config).unwrap().is_empty());
        assert!(scratch.session(OTHER).exists());
        for (name, contents) in [
            ("keep.txt", "kept"),
            ("dir/inner.txt", "inner"),
            ("hard.txt", "linked"),
            ("repo.git/HEAD", "ref: refs/heads/main"),
            ("repo.git/objects/blob", "object"),
        ] {
            assert_eq!(fs::read_to_string(outside.join(name)).unwrap(), contents);
        }
    }
}
