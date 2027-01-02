// Removing one cache: the checks that the tree on disk is the one planned, and what of
// it goes, in which order. How it goes is in `vault`.
use super::{
    Pass,
    vault::{Measured, Record, Removing, Seen, Vault, Went, directory, switched_on},
};
use crate::{
    caches,
    model::{Candidate, Kind, Pins, Run, on_request, used_since},
    tree,
    units::{self, Unit},
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashSet,
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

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
pub(crate) fn kept(kind: Kind, root: &Path, path: &Path) -> bool {
    if kind == Kind::AgentScratch {
        return false;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if lock_manifest(path) || name == caches::COMPLETED {
        return true;
    }
    if matches!(kind, Kind::Cargo | Kind::CargoShared | Kind::CargoAux) {
        path.parent() == Some(root) && (caches::CARGO_LOCKS.contains(&name) || name == ".lock")
    } else {
        is_lock(path)
    }
}
// What of a tree goes in one move each: everything, or else every entry of a directory
// that stays because a file in it is kept.
//
// Cargo treats a unit whose fingerprint is gone as dirty and rebuilds it, but
// trusts a fingerprint whose build-script output is gone and then fails
// (verified with Cargo 1.100). What has fingerprints in it therefore goes first, so a
// removal stopped between two moves leaves a profile Cargo can rebuild.
fn parcels<'t>(
    tree: &'t tree::Tree,
    root: &'t Path,
    whole: bool,
    keep: &dyn Fn(&Path) -> bool,
    first: &dyn Fn(&Path) -> bool,
) -> Vec<&'t Path> {
    if whole {
        return vec![root];
    }
    let within = |path: &'t Path| path.ancestors().take_while(move |it| it.starts_with(root));
    let files = || tree.files.iter().map(|(path, _)| path.as_path());
    let mut staying: HashSet<&Path> = [root].into();
    for path in files().filter(|path| keep(path)) {
        staying.extend(within(path));
    }
    let dirs = tree.dirs.iter().map(|(path, _)| path.as_path());
    let goes = |path: &&Path| {
        !staying.contains(path) && path.parent().is_some_and(|it| staying.contains(it))
    };
    let parcels: Vec<_> = dirs.chain(files()).filter(goes).collect();
    let known: HashSet<&Path> = parcels.iter().copied().collect();
    let early: HashSet<&Path> = files()
        .filter(|path| first(path))
        .filter_map(|path| within(path).find(|it| known.contains(it)))
        .collect();
    let (mut parcels, rest): (Vec<_>, Vec<_>) =
        parcels.into_iter().partition(|path| early.contains(path));
    parcels.extend(rest);
    parcels
}
// A file under a Cargo fingerprint directory: legacy `.fingerprint/**`, or a
// unit's `build/<pkg>/<16 hex>/fingerprint/**`.
pub(super) fn fingerprint(root: &Path, path: &Path) -> bool {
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

// A candidate revalidated for removal, with every lock that must stay held.
struct Verified {
    tree: tree::Tree,
    // The directory that it is in.
    above: (PathBuf, (u64, u64)),
    locks: Vec<caches::NativeLock>,
    _held: Vec<File>,
}
pub(super) struct Removal {
    // Everything that was to go has gone.
    pub(super) complete: bool,
    // Something was taken out, so the tree is no longer what it was.
    pub(super) changed: bool,
}
// Counts for the run what goes.
struct Count<'c> {
    run: &'c mut Run,
    stop: &'c dyn Fn() -> bool,
}
impl Removing for Count<'_> {
    fn stop(&mut self) -> bool {
        (self.stop)()
    }
    fn removed(&mut self, bytes: u64) {
        self.run.reclaimed += bytes;
        self.run.removed += 1;
    }
}
fn above(path: &Path) -> Result<(PathBuf, (u64, u64))> {
    let parent = path.parent().context("Artifact parent")?;
    Ok((parent.into(), Seen::of(&directory(parent)?)?.inode))
}
// What became of a band's listed units.
#[derive(Default)]
pub(super) struct Pruned {
    pub(super) listed: usize,
    pub(super) removed: usize,
    pub(super) skipped: usize,
    // Why the first skipped unit was skipped.
    pub(super) first: Option<String>,
    // Why the profile's locks could not be taken again after a slice.
    pub(super) yielded: Option<String>,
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
fn hold_locks(kind: Kind, tree: &tree::Tree) -> Result<Vec<File>> {
    let locked_by_cargo = matches!(
        kind,
        Kind::Cargo
            | Kind::CargoShared
            | Kind::CargoAux
            | Kind::CargoRegistry
            | Kind::CargoUnits
            | Kind::CargoIncremental
    );
    if locked_by_cargo || kind == Kind::AgentScratch {
        return Ok(vec![]);
    }
    let files = tree.files.iter().map(|(file, _)| file.as_path());
    let locks = files.filter(|file| is_lock(file) && !lock_manifest(file));
    locks.map(hold_lock).collect()
}
// How long a band holds its profile's locks in one go, and how long it lets
// go of them between slices: Cargo waits on a lock it finds taken, and a
// waiting build is woken when it is released.
pub(super) const SLICE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(100);
pub(super) fn pause() {
    std::thread::sleep(PAUSE);
}

// This user's processes, as they were when this cleanup last looked at all of them. That takes
// about a second where there are many, so one look serves as many sessions as come to it soon
// enough.
pub(super) struct Looks<'a> {
    proc: &'a Path,
    last: RefCell<Option<(Instant, Rc<caches::Processes>)>>,
}
// For how long it still says who uses a session. Somebody who begins to use it after that finds
// it moved away for a moment, and then back: what decides is the look after the move.
const LOOK_HOLDS: Duration = Duration::from_secs(1);
impl<'a> Looks<'a> {
    pub(super) fn at(proc: &'a Path) -> Self {
        Self {
            proc,
            last: RefCell::new(None),
        }
    }
    fn now(&self) -> Rc<caches::Processes> {
        let processes = Rc::new(caches::Processes::read(self.proc));
        *self.last.borrow_mut() = Some((Instant::now(), Rc::clone(&processes)));
        processes
    }
    fn within(&self, age: Duration) -> Rc<caches::Processes> {
        let last = self.last.borrow().clone();
        let last = last.filter(|(at, _)| at.elapsed() <= age);
        last.map_or_else(|| self.now(), |(_, processes)| processes)
    }
}

impl Pass<'_> {
    // The checks the band's profile would pass to be removed whole, then each
    // unit's own. Between units the band stops for time, cancellation and a
    // pressure run's target, and after each slice it lets go of the profile's
    // locks so that a waiting build gets in: if they cannot be taken again,
    // the rest of the band waits for the next cleanup. A lock replaced
    // meanwhile stops the band.
    pub(super) fn prune_units(&mut self, band: &Candidate) -> Result<Pruned> {
        let profile = units::profile_of(&band.path, band.kind).context("Not a band")?;
        let listed = self.listed(band)?;
        let mut locks = caches::native_locks(Kind::Cargo, profile, &self.config.home)?;
        ensure!(!(self.activity)(Kind::Cargo), "Active ecosystem tools");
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
            if index > 0 && !self.yielded(profile, &mut locks, &mut held, &mut pruned) {
                break;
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
    // Once a slice has passed, lets go of a profile's locks so that a
    // waiting build gets in, then takes them again. False, with the reason
    // noted, when they cannot be taken: the rest of the band waits.
    fn yielded(
        &self,
        profile: &Path,
        locks: &mut Vec<caches::NativeLock>,
        held: &mut Instant,
        pruned: &mut Pruned,
    ) -> bool {
        if held.elapsed() < self.slice {
            return true;
        }
        locks.clear();
        (self.pause)();
        match caches::native_locks(Kind::Cargo, profile, &self.config.home) {
            Ok(taken) => {
                *locks = taken;
                *held = Instant::now();
                true
            }
            Err(error) => {
                pruned.yielded = Some(error.to_string());
                false
            }
        }
    }
    // One listed unit, if it is still the unit the scan measured and still
    // cold. False when the cleanup stopped inside it.
    fn prune_unit(
        &mut self,
        band: &Candidate,
        unit: &Unit,
        bound: u64,
        locks: &[caches::NativeLock],
    ) -> Result<bool> {
        ensure!(unit.placed(band.kind), "Not a unit");
        let path = band.path.join(&unit.path);
        let above = above(&path)?;
        let tree = tree::tree(&path, Kind::Cargo, self.cancel, self.deadline)?;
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
            band.kind != Kind::CargoUnits || !tree.dirs.iter().any(|(dir, _)| *dir == run),
            "Build-script run unit"
        );
        // The band stops once a lock is no longer the one taken.
        still_in_place(locks)?;
        // A lock file that a build script has written stays, and the unit with it.
        let whole = !tree
            .files
            .iter()
            .any(|(file, _)| kept(Kind::Cargo, &path, file));
        let verified = Verified {
            tree,
            above,
            locks: vec![],
            _held: vec![],
        };
        let fingerprints = path.join("fingerprint");
        let order = Order {
            of: band,
            whole,
            keep: &|file| kept(Kind::Cargo, &path, file),
            first: &|file| file.starts_with(&fingerprints),
        };
        let profile = units::profile_of(&band.path, band.kind).context("Not a band")?;
        let near = profile.parent().context("Artifact parent")?;
        let still = |_: &Path| still_in_place(locks);
        if !self
            .take_out(&path, near, &verified, &order, &still)?
            .complete
        {
            return Ok(false);
        }
        ensure!(whole, "Unit not empty");
        if band.kind == Kind::CargoUnits
            && let Some(package) = path.parent()
        {
            remove_empty_directory(package);
        }
        Ok(true)
    }
    pub(super) fn remove(&mut self, candidate: &Candidate) -> Result<Removal> {
        let verified = self.verify(candidate)?;
        let (root, kind) = (candidate.path.as_path(), candidate.kind);
        let cargo = matches!(kind, Kind::Cargo | Kind::CargoShared);
        let (session, looks) = (kind == Kind::AgentScratch, Rc::clone(&self.looks));
        let order = Order {
            of: candidate,
            // No tool comes back to a session for a lock or for its directory.
            whole: session,
            keep: &|path| kept(kind, root, path),
            first: &|path| cargo && fingerprint(root, path),
        };
        let still = |now: &Path| {
            still_in_place(&verified.locks)?;
            ensure!(
                !session || {
                    let processes = looks.now();
                    !processes.using(root) && !processes.inside(now)
                },
                "In use by an agent session"
            );
            Ok(())
        };
        let near = root.parent().context("Artifact parent")?;
        self.take_out(root, near, &verified, &order, &still)
    }
    fn verify(&self, candidate: &Candidate) -> Result<Verified> {
        let (path, kind) = (&candidate.path, candidate.kind);
        let above = above(path)?;
        let root = directory(path)?.metadata()?;
        ensure!(
            kind != Kind::Logs || caches::completed_logs(path),
            "Log completion changed"
        );
        // The registry's locks are held for all its crates at once, when they
        // are.
        let batch = self
            .registry
            .as_deref()
            .filter(|_| kind == Kind::CargoRegistry);
        let locks = match batch {
            Some(_) => vec![],
            None => caches::native_locks(kind, path, &self.config.home)?,
        };
        ensure!(!(self.activity)(kind), "Active ecosystem tools");
        let tree = tree::tree(path, kind, self.cancel, self.deadline)?;
        self.expected(candidate, &tree)?;
        ensure!(
            root.ino() == fs::metadata(path)?.ino(),
            "Artifact root replaced"
        );
        // Agent scratch is outside every workspace: no checkout owns it.
        ensure!(
            kind == Kind::AgentScratch || !caches::contains_tracked(path)?,
            "Artifact now contains tracked source"
        );
        still_in_place(locks.iter().chain(batch.unwrap_or_default()))?;
        let held = hold_locks(kind, &tree)?;
        ensure!(!(self.activity)(kind), "Cache became active");
        // This is before anything is moved, and the look that decides is after that.
        ensure!(
            kind != Kind::AgentScratch || !self.looks.within(LOOK_HOLDS).using(path),
            "In use by an agent session"
        );
        Ok(Verified {
            tree,
            above,
            locks,
            _held: held,
        })
    }

    // The freshly measured tree is the one the plan was made from.
    fn expected(&self, candidate: &Candidate, tree: &tree::Tree) -> Result<()> {
        ensure!(
            tree.summary.fingerprint == candidate.fingerprint,
            "Artifact changed since scan"
        );
        // Reads move atime only, outside the fingerprint: only the
        // freshly measured last use shows a cache used since the scan.
        // An explicit request for a kind removed only on request is
        // not held back by the warm window.
        ensure!(
            on_request(candidate.kind)
                || !used_since(candidate, self.policy, self.at, tree.summary.newest),
            "Used since scan"
        );
        Ok(())
    }
    // Every part of a verified tree that goes, one after the other: moved to where nobody
    // else can reach it, compared there with what was measured, and deleted.
    fn take_out(
        &mut self,
        root: &Path,
        near: &Path,
        verified: &Verified,
        order: &Order,
        still: &dyn Fn(&Path) -> Result<()>,
    ) -> Result<Removal> {
        let tree = &verified.tree;
        let mut measured = Measured::new(tree, verified.above.clone());
        let mut removal = Removal {
            complete: false,
            changed: false,
        };
        for path in parcels(tree, root, order.whole, order.keep, order.first) {
            if self.stop() {
                return Ok(removal);
            }
            let record = Record {
                path: path.into(),
                cache: order.of.path.clone(),
                kind: order.of.kind,
                owner: order.of.project.clone(),
            };
            let taken = self.vault.take(&record, near, &mut measured, still)?;
            let (vault, run, stop) = self.removing();
            let mut count = Count { run, stop: &stop };
            let went = vault.destroy(&taken, path, &mut measured, &mut count)?;
            removal.changed |= went != Went::Back;
            if went != Went::Whole {
                return Ok(removal);
            }
        }
        removal.complete = true;
        Ok(removal)
    }
    // Finishes what an earlier cleanup has taken out, as far as the person wants it: of these
    // owners, nothing that is pinned or whose switch is off, and of an agent session only what
    // is named and no process uses. It was judged by its age and size then, and is of no use to
    // anybody since.
    pub(super) fn finish_leftovers(&mut self) -> Result<bool> {
        let (policy, owners, looks) = (self.policy, self.owners, Rc::clone(&self.looks));
        let (pins, unattended) = (Pins::of(policy), self.run.trigger.unattended());
        // Nobody who is not in it by now can still get at it.
        let look = OnceCell::new();
        let may = |record: &Record, at: &Path| {
            let asked = on_request(record.kind);
            let in_use = || {
                let processes = look.get_or_init(|| looks.now());
                processes.using(&record.path) || processes.inside(at)
            };
            owners.include(record.kind, &record.owner)
                && !pins.hold(&record.cache)
                && switched_on(record.kind, policy)
                && !(asked && (unattended || in_use()))
        };
        let (vault, run, stop) = self.removing();
        vault.finish(&may, &mut Count { run, stop: &stop })
    }
    fn removing(&mut self) -> (&Vault, &mut Run, impl Fn() -> bool + use<'_>) {
        let (cancel, expired, deadline) = (self.cancel, self.expired, self.deadline);
        let stop = move || super::stopped(cancel, expired, deadline);
        (&self.vault, &mut self.run, stop)
    }
}
// What of a tree goes, and in which order.
struct Order<'o> {
    // What it is, and whose.
    of: &'o Candidate,
    // All of it, with its own directory.
    whole: bool,
    keep: &'o dyn Fn(&Path) -> bool,
    first: &'o dyn Fn(&Path) -> bool,
}
