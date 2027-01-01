// Removing one cache: the checks that the tree on disk is the one planned,
// and the unlinking of what was measured, relative to open directories.
use super::Pass;
use crate::{
    caches,
    model::{Candidate, Interrupted, Kind, on_request, used_since},
    tree,
    units::{self, Unit},
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, CWD, FlockOperation, Mode, OFlags, ResolveFlags, Stat};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File, Metadata},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

// A directory by its absolute path, no component of which may be a symlink.
// Subsequent effects are relative to it, never to a freshly resolved pathname.
fn directory(path: &Path) -> Result<File> {
    let normal = |it| matches!(it, Component::RootDir | Component::Normal(_));
    ensure!(
        path.is_absolute() && path.components().all(normal),
        "Non-normal artifact path"
    );
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
    let resolve = ResolveFlags::NO_SYMLINKS;
    Ok(rustix::fs::openat2(CWD, path, flags, Mode::empty(), resolve)?.into())
}
// The measured directories of a tree. One is opened anew for every entry that is
// removed from it: a descriptor that is kept goes wherever its directory is moved,
// and what was moved out of a cache is no longer the cache's to lose.
pub(super) struct Parents<'t>(BTreeMap<&'t Path, &'t Metadata>);
impl<'t> Parents<'t> {
    pub(super) fn new(dirs: &'t [(PathBuf, Metadata)]) -> Self {
        let measured = dirs.iter().map(|(path, meta)| (path.as_path(), meta));
        Self(measured.collect())
    }
    // The parent of `path`, found at its place now and still the measured one, and
    // the name within it. For one removal, and right before it.
    pub(super) fn entry<'p>(&self, path: &'p Path) -> Result<(File, &'p OsStr)> {
        let parent = path.parent().context("Artifact parent")?;
        let name = path.file_name().context("Artifact name")?;
        let expected = self.0.get(parent).context("Unmeasured parent")?;
        let fd = directory(parent).context("Artifact parent moved")?;
        let actual = fd.metadata()?;
        ensure!(
            actual.dev() == expected.dev() && actual.ino() == expected.ino(),
            "Artifact parent replaced"
        );
        Ok((fd, name))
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
pub(super) enum Expect<'a> {
    // The identity measured by the scan the plan came from.
    Measured(u64),
    // An earlier removal that stopped mid-tree. Its own unlinks changed the
    // fingerprint, so instead: the same root directory, and in it exactly what
    // that removal had measured and not yet removed. Every other guard
    // (recognition, containment, locks, tools, tracked source, per-file
    // identity) is unchanged.
    Resume(&'a Interrupted),
}
// A candidate revalidated for removal, with every lock that must stay held.
struct Verified {
    tree: tree::Tree,
    root: (u64, u64),
    _locks: Vec<caches::NativeLock>,
    _held: Vec<File>,
}
pub(super) struct Removal {
    // Every measured file was visited and the empty directories pruned.
    pub(super) complete: bool,
    // Something was unlinked, so the tree is no longer what it was.
    pub(super) changed: bool,
    pub(super) root: (u64, u64),
    // When it is not complete: what was measured and is still to go.
    pub(super) left: u64,
}
// What a removal has done to a measured tree.
#[derive(Default)]
struct Gone<'t> {
    entries: HashSet<&'t Path>,
    // Files that had other names when one of theirs went, as that left them.
    relinked: HashMap<(u64, u64), Stat>,
}
impl Gone<'_> {
    fn left(&self, tree: &tree::Tree) -> u64 {
        let ctime = |meta: &Metadata| {
            let last = self.relinked.get(&(meta.dev(), meta.ino()));
            last.map_or((meta.ctime(), meta.ctime_nsec()), |last| {
                (last.st_ctime, last.st_ctime_nsec.cast_signed())
            })
        };
        tree.left(&|path| self.entries.contains(path), &ctime)
    }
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
// The tree is not the one interrupted: forget the resumption, delete nothing.
#[derive(Debug)]
pub(super) struct Stale(&'static str);
impl std::fmt::Display for Stale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Stale {}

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
        std::thread::sleep(PAUSE);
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
    // cold: fingerprint/ first, then the rest, then the unit itself. False when
    // the cleanup stopped inside it.
    fn prune_unit(
        &mut self,
        band: &Candidate,
        unit: &Unit,
        bound: u64,
        locks: &[caches::NativeLock],
    ) -> Result<bool> {
        ensure!(unit.placed(band.kind), "Not a unit");
        let path = band.path.join(&unit.path);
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
            .unlink_tree(Kind::Cargo, &path, &verified, &first)?
            .complete
        {
            return Ok(false);
        }
        ensure!(remove_empty_root(&path, identity), "Unit not empty");
        if band.kind == Kind::CargoUnits
            && let Some(package) = path.parent()
        {
            remove_empty_directory(package);
        }
        Ok(true)
    }
    pub(super) fn remove(&mut self, candidate: &Candidate, expect: Expect) -> Result<Removal> {
        let verified = self.verify(candidate, expect)?;
        self.unlink(candidate, &verified)
    }
    fn verify(&self, candidate: &Candidate, expect: Expect) -> Result<Verified> {
        let (path, kind) = (&candidate.path, candidate.kind);
        let root = directory(path)?.metadata()?;
        let identity = (root.dev(), root.ino());
        expect.root(identity)?;
        ensure!(
            kind != Kind::Logs || caches::completed_logs(path),
            "Log completion changed"
        );
        // The registry's locks are held for all its crates at once, when they
        // are; an interrupted crate finished on its own takes them itself.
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
        self.expected(candidate, expect, &tree)?;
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
        ensure!(
            kind != Kind::AgentScratch || !caches::Processes::read(self.proc).using(path),
            "In use by an agent session"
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
                    on_request(candidate.kind)
                        || !used_since(candidate, self.policy, self.at, tree.summary.newest),
                    "Used since scan"
                );
            }
            // Its own unlinks moved ctime: never judged by last use. Nor by the time
            // of the interruption, which says nothing about what was written before
            // the removal had seen that it was stopped.
            Expect::Resume(marker) if Gone::default().left(tree) != marker.left => {
                return Err(Stale("Cache changed since the interruption").into());
            }
            Expect::Resume(_) => {}
        }
        Ok(())
    }
    fn unlink(&mut self, candidate: &Candidate, verified: &Verified) -> Result<Removal> {
        let (root, kind) = (candidate.path.as_path(), candidate.kind);
        let cargo = matches!(kind, Kind::Cargo | Kind::CargoShared);
        let first = |path: &Path| cargo && fingerprint(root, path);
        let mut removal = self.unlink_tree(kind, root, verified, &first)?;
        if kind == Kind::AgentScratch && removal.complete && remove_empty_root(root, verified.root)
        {
            removal.changed = true;
        }
        Ok(removal)
    }
    // Every measured file of a verified tree, `first` first, then the empty
    // directories below its root. Kept files, and files that appeared, keep
    // their directories.
    fn unlink_tree(
        &mut self,
        kind: Kind,
        root: &Path,
        verified: &Verified,
        first: &dyn Fn(&Path) -> bool,
    ) -> Result<Removal> {
        let tree = &verified.tree;
        let parents = Parents::new(&tree.dirs);
        let mut gone = Gone::default();
        let files = removal_order(&tree.files, first);
        let keep = |path: &Path| kept(kind, root, path);
        let complete = self.unlink_files(files, &keep, &parents, &mut gone)?
            && self.remove_directories(root, tree, &parents, &mut gone)?;
        Ok(Removal {
            complete,
            changed: !gone.entries.is_empty(),
            root: verified.root,
            left: if complete { 0 } else { gone.left(tree) },
        })
    }
    // Each file in turn that is not kept. False when the cleanup had to stop.
    fn unlink_files<'t>(
        &mut self,
        files: impl Iterator<Item = &'t (PathBuf, Metadata)>,
        keep: &dyn Fn(&Path) -> bool,
        parents: &Parents,
        gone: &mut Gone<'t>,
    ) -> Result<bool> {
        for (path, meta) in files {
            if self.stop() {
                return Ok(false);
            }
            if keep(path) {
                continue;
            }
            let (fd, name) = parents.entry(path)?;
            self.unlink_file(&fd, name, meta, &mut gone.relinked)?;
            gone.entries.insert(path);
        }
        Ok(true)
    }
    // Keep the profile root and all lock-bearing ancestors. Removing empty
    // directories cannot erase newly created files: ENOTEMPTY leaves them intact.
    // False when the cleanup had to stop.
    fn remove_directories<'t>(
        &self,
        root: &Path,
        tree: &'t tree::Tree,
        parents: &Parents,
        gone: &mut Gone<'t>,
    ) -> Result<bool> {
        for (path, meta) in tree.dirs.iter().rev().filter(|(path, _)| path != root) {
            if self.stop() {
                return Ok(false);
            }
            let (fd, name) = parents.entry(path)?;
            let actual = rustix::fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if (meta.dev(), meta.ino()) == (actual.st_dev, actual.st_ino)
                && rustix::fs::unlinkat(&fd, name, AtFlags::REMOVEDIR).is_ok()
            {
                gone.entries.insert(path);
            }
        }
        Ok(true)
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
