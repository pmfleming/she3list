// Where a removal happens: a folder that belongs to this daemon alone. What goes is
// moved there first, in one step, so that nobody who uses its old place can change it
// any more. There it is compared with what was measured, and only then deleted.
//
// A name in such a folder says how far that has come:
//   <n>.from  a link to where it was
//   <n>.held  moved and not compared yet. It is not deleted: after a crash it goes back
//   <n>.gone  compared. It is deleted, after a crash too
use crate::state::Owner;
use anyhow::{Context, Result, ensure};
use rustix::{
    fs::{
        AtFlags, CWD, Dir, Mode, OFlags, RenameFlags, ResolveFlags, StatxFlags, makedev, mkdirat,
        openat, openat2, readlinkat, renameat_with, statx, symlinkat, unlinkat,
    },
    io::Errno,
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::{File, Metadata},
    os::unix::{ffi::OsStringExt as _, fs::MetadataExt as _},
    path::{Component, Path, PathBuf},
};
use storage_api::model::Leftover;

// The beginning of its name where it cannot be in the state folder, because the cache is
// on another mount.
const ELSEWHERE: &str = ".she3list-storage-removals-";
const FROM: &str = "from";
const HELD: &str = "held";
const GONE: &str = "gone";
const MOUNTED: &str = "Something is mounted in the artifact";
const CHANGED: &str = "Artifact changed before deletion";

pub(crate) fn elsewhere(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with(ELSEWHERE)
}

// A directory by its absolute path, no component of which may be a symlink.
// Subsequent effects are relative to it, never to a freshly resolved pathname.
pub(super) fn directory(path: &Path) -> Result<File> {
    let normal = |it| matches!(it, Component::RootDir | Component::Normal(_));
    ensure!(
        path.is_absolute() && path.components().all(normal),
        "Non-normal artifact path"
    );
    let resolve = ResolveFlags::NO_SYMLINKS;
    Ok(openat2(CWD, path, folder_flags(), Mode::empty(), resolve)?.into())
}
// A directory below an open one: never through a symlink, and never on another mount.
fn beneath(folder: &File, path: &Path) -> Result<File> {
    let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV;
    match openat2(folder, path, folder_flags(), Mode::empty(), resolve) {
        Ok(fd) => Ok(fd.into()),
        Err(Errno::XDEV) => anyhow::bail!(MOUNTED),
        Err(error) => Err(error.into()),
    }
}
fn folder_flags() -> OFlags {
    OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

// What the disk says about one entry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub(crate) inode: (u64, u64),
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    links: u64,
    mode: u32,
    blocks: u64,
    born: (i64, i64),
    // Two mounts of one file system are two mounts.
    pub(crate) mount: u64,
}
impl Seen {
    fn at(folder: &File, name: impl rustix::path::Arg) -> Result<Self> {
        Self::ask(folder, name, AtFlags::SYMLINK_NOFOLLOW)
    }
    pub(crate) fn of(file: &File) -> Result<Self> {
        Self::ask(file, c"", AtFlags::EMPTY_PATH)
    }
    fn ask(folder: &File, name: impl rustix::path::Arg, flags: AtFlags) -> Result<Self> {
        let wanted = StatxFlags::BASIC_STATS | StatxFlags::BTIME | StatxFlags::MNT_ID;
        let it = statx(folder, name, flags, wanted)?;
        let needed = StatxFlags::BASIC_STATS | StatxFlags::MNT_ID;
        ensure!(
            StatxFlags::from_bits_retain(it.stx_mask).contains(needed),
            "The file system does not say what this is"
        );
        let time = |it: rustix::fs::StatxTimestamp| (it.tv_sec, i64::from(it.tv_nsec));
        Ok(Self {
            inode: (makedev(it.stx_dev_major, it.stx_dev_minor), it.stx_ino),
            size: it.stx_size,
            modified: time(it.stx_mtime),
            changed: time(it.stx_ctime),
            links: it.stx_nlink.into(),
            mode: it.stx_mode.into(),
            blocks: it.stx_blocks,
            born: time(it.stx_btime),
            mount: it.stx_mnt_id,
        })
    }
    fn measured(meta: &Metadata) -> Self {
        Self {
            inode: (meta.dev(), meta.ino()),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
            links: meta.nlink(),
            mode: meta.mode(),
            blocks: meta.blocks(),
            born: (0, 0),
            mount: 0,
        }
    }
    fn is_dir(&self) -> bool {
        rustix::fs::FileType::from_raw_mode(self.mode).is_dir()
    }
    // Moving an entry changes its ctime, and nothing else of it.
    fn same_but_moved(&self, other: &Self) -> bool {
        (self.inode, self.size, self.modified, self.links, self.mode)
            == (
                other.inode,
                other.size,
                other.modified,
                other.links,
                other.mode,
            )
    }
    fn same(&self, other: &Self) -> bool {
        self.same_but_moved(other) && self.changed == other.changed
    }
}

// What was measured of a tree, to compare with what has arrived.
pub(super) struct Measured<'t> {
    entries: HashMap<&'t Path, &'t Metadata>,
    // How many entries each of its directories has.
    children: HashMap<&'t Path, usize>,
    // The directory that the tree itself is in.
    above: (PathBuf, (u64, u64)),
    // Files with several names, as our own removal of one of them left them.
    relinked: HashMap<(u64, u64), Seen>,
}
impl<'t> Measured<'t> {
    pub(super) fn new(tree: &'t crate::tree::Tree, above: (PathBuf, (u64, u64))) -> Self {
        let all = || tree.dirs.iter().chain(&tree.files);
        let mut children = HashMap::new();
        for parent in all().filter_map(|(path, _)| path.parent()) {
            *children.entry(parent).or_default() += 1;
        }
        Self {
            entries: all().map(|(path, meta)| (path.as_path(), meta)).collect(),
            children,
            above,
            relinked: HashMap::new(),
        }
    }
    fn expected(&self, path: &Path, seen: &Seen) -> Option<Seen> {
        let measured = Seen::measured(self.entries.get(path)?);
        let relinked = self.relinked.get(&seen.inode);
        (measured.inode == seen.inode).then(|| relinked.copied().unwrap_or(measured))
    }
    fn same(&self, path: &Path, seen: &Seen) -> bool {
        self.expected(path, seen).is_some_and(|it| it.same(seen))
    }
    fn same_but_moved(&self, path: &Path, seen: &Seen) -> bool {
        let expected = self.expected(path, seen);
        expected.is_some_and(|it| it.same_but_moved(seen))
    }
    // The directory that `path` is in, found at its place now and still the measured
    // one, and the name within it.
    pub(super) fn parent<'p>(&self, path: &'p Path) -> Result<(File, &'p OsStr)> {
        let parent = path.parent().context("Artifact parent")?;
        let name = path.file_name().context("Artifact name")?;
        let expected = match self.entries.get(parent) {
            Some(meta) => (meta.dev(), meta.ino()),
            None if parent == self.above.0 => self.above.1,
            None => anyhow::bail!("Unmeasured parent"),
        };
        let folder = directory(parent).context("Artifact parent moved")?;
        ensure!(
            Seen::of(&folder)?.inode == expected,
            "Artifact parent replaced"
        );
        Ok((folder, name))
    }
}

// One folder of this daemon, open for as long as the cleanup goes on.
struct Place {
    folder: File,
    path: PathBuf,
    mount: u64,
    // The link in the state folder that says it is ours, for one that is elsewhere.
    record: Option<OsString>,
}
impl Place {
    fn new(folder: File, path: PathBuf, record: Option<OsString>) -> Result<Self> {
        let seen = Seen::of(&folder)?;
        ensure!(
            seen.mode & 0o7777 == 0o700 && folder.metadata()?.uid() == crate::caches::uid(),
            "{} is not private",
            path.display()
        );
        Ok(Self {
            mount: seen.mount,
            folder,
            path,
            record,
        })
    }
    fn names(&self) -> Result<Vec<OsString>> {
        names(&self.folder)
    }
    // What is there on its way, in the order that it came.
    fn stems(&self, state: &str) -> Vec<String> {
        let names = self.names().unwrap_or_default();
        let stem = |name: &OsString| {
            let name = name.to_str()?;
            let stem = name.strip_suffix(state)?.strip_suffix('.')?;
            Some(stem.to_owned())
        };
        let mut stems: Vec<_> = names.iter().filter_map(stem).collect();
        stems.sort();
        stems
    }
    fn origin(&self, stem: &str) -> Option<PathBuf> {
        let link = readlinkat(&self.folder, name(stem, FROM), Vec::new()).ok()?;
        Some(OsString::from_vec(link.into_bytes()).into())
    }
    fn forget(&self, stem: &str) {
        let _ = unlinkat(&self.folder, name(stem, FROM), AtFlags::empty());
    }
    fn rename(&self, stem: &str, from: &str, to: &str) -> Result<()> {
        let (from, to) = (name(stem, from), name(stem, to));
        let folder = &self.folder;
        renameat_with(folder, from, folder, to, RenameFlags::NOREPLACE)?;
        Ok(())
    }
    // Back to where it was, unless something is there by now.
    fn put_back(&self, stem: &str, parent: &File, original: &OsStr) -> Result<()> {
        let held = name(stem, HELD);
        renameat_with(&self.folder, held, parent, original, RenameFlags::NOREPLACE)?;
        self.forget(stem);
        Ok(())
    }
    // What has arrived is what was measured: every entry of it, nothing besides, and
    // all of it on this mount.
    fn compare(&self, stem: &str, path: &Path, measured: &Measured) -> Result<Seen> {
        let held = PathBuf::from(name(stem, HELD));
        let top = Seen::at(&self.folder, &held)?;
        ensure!(top.mount == self.mount, MOUNTED);
        ensure!(measured.same_but_moved(path, &top), CHANGED);
        let mut folders = vec![];
        if top.is_dir() {
            folders.push(PathBuf::new());
        }
        while let Some(below) = folders.pop() {
            let folder = beneath(&self.folder, &held.join(&below))?;
            let names = names(&folder)?;
            let here = path.join(&below);
            let here = if below.as_os_str().is_empty() {
                path
            } else {
                &here
            };
            let expected = measured.children.get(here).copied().unwrap_or(0);
            ensure!(names.len() == expected, CHANGED);
            for name in names {
                let seen = Seen::at(&folder, &name)?;
                ensure!(seen.mount == self.mount, MOUNTED);
                ensure!(measured.same(&here.join(&name), &seen), CHANGED);
                if seen.is_dir() {
                    folders.push(below.join(name));
                }
            }
        }
        Ok(top)
    }
    // Deletes what was compared, from the bottom up. With `measured` every entry is
    // looked at once more, and one that is another by now stays. Without, one stays that
    // was written or made after the link to where all of it was, which is from before the
    // move: everything that was compared is older.
    fn destroy(
        &self,
        stem: &str,
        mut measured: Option<(&Path, &mut Measured)>,
        report: &mut dyn Removing,
    ) -> Result<Destroyed> {
        let gone = PathBuf::from(name(stem, GONE));
        let top = Seen::at(&self.folder, &gone)?;
        let moved_at = Seen::at(&self.folder, name(stem, FROM)).ok();
        let moved_at = moved_at.filter(|_| measured.is_none()).map(|it| it.changed);
        let mut left = false;
        if !top.is_dir() {
            if report.stop() {
                return Ok(Destroyed::Stopped);
            }
            let path = measured.as_ref().map(|(path, _)| path.to_path_buf());
            let entry = (&self.folder, gone.as_os_str(), true);
            left |= later(&top, moved_at)
                || !self.unlink(entry, path.as_deref(), &mut measured, report)?;
        } else {
            let mut folders = vec![PathBuf::new()];
            let mut next = 0;
            while let Some(below) = folders.get(next).cloned() {
                next += 1;
                let folder = beneath(&self.folder, &gone.join(&below))?;
                for name in names(&folder)? {
                    if report.stop() {
                        return Ok(Destroyed::Stopped);
                    }
                    let below = below.join(&name);
                    let seen = Seen::at(&folder, &name)?;
                    if seen.is_dir() {
                        folders.push(below);
                        continue;
                    }
                    if later(&seen, moved_at) {
                        left = true;
                        continue;
                    }
                    let path = measured.as_ref().map(|(path, _)| path.join(&below));
                    let entry = (&folder, name.as_os_str(), false);
                    left |= !self.unlink(entry, path.as_deref(), &mut measured, report)?;
                }
            }
            // A directory that has something in it stays, whatever that is.
            for below in folders.iter().rev() {
                let path = gone.join(below);
                let path = path.components().as_path();
                let (parent, name) = (path.parent(), path.file_name());
                let (parent, name) = parent.zip(name).context("Artifact name")?;
                let folder = match parent.as_os_str().is_empty() {
                    true => self.folder.try_clone()?,
                    false => beneath(&self.folder, parent)?,
                };
                left |= unlinkat(&folder, name, AtFlags::REMOVEDIR).is_err();
            }
        }
        if left {
            return Ok(Destroyed::Left);
        }
        self.forget(stem);
        Ok(Destroyed::Whole)
    }
    // One file. False when it is not what was compared, or cannot go.
    fn unlink(
        &self,
        (folder, name, moved): (&File, &OsStr, bool),
        path: Option<&Path>,
        measured: &mut Option<(&Path, &mut Measured)>,
        report: &mut dyn Removing,
    ) -> Result<bool> {
        let seen = Seen::at(folder, name)?;
        let as_compared = match (path, measured.as_ref()) {
            (Some(path), Some((_, measured))) if moved => measured.same_but_moved(path, &seen),
            (Some(path), Some((_, measured))) => measured.same(path, &seen),
            _ => true,
        };
        if seen.mount != self.mount || !as_compared {
            return Ok(false);
        }
        // Another name of it changes with this one, and is still what was measured.
        let handle = (seen.links > 1).then(|| {
            let flags = OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW;
            openat(folder, name, flags, Mode::empty()).map(File::from)
        });
        let handle = handle.transpose()?;
        match unlinkat(folder, name, AtFlags::empty()) {
            Ok(()) => {}
            // Somebody has mounted something on it.
            Err(Errno::BUSY) => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        report.removed(if seen.links == 1 {
            seen.blocks * 512
        } else {
            0
        });
        if let (Some(handle), Some((_, measured))) = (handle, measured) {
            let now = Seen::of(&handle)?;
            measured.relinked.insert(now.inode, now);
        }
        Ok(true)
    }
}
// By its times, and not by its ctime: another name of it may have gone since then.
fn later(seen: &Seen, moved_at: Option<(i64, i64)>) -> bool {
    moved_at.is_some_and(|at| seen.modified > at || seen.born > at)
}
enum Destroyed {
    Whole,
    // The cleanup had to stop. The next one goes on with it.
    Stopped,
    // Something in it is not to be deleted.
    Left,
}
// Who wants it gone: told of every file, and asked before every one.
pub(super) trait Removing {
    fn stop(&mut self) -> bool;
    fn removed(&mut self, bytes: u64);
}

fn name(stem: &str, state: &str) -> String {
    format!("{stem}.{state}")
}
fn names(folder: &File) -> Result<Vec<OsString>> {
    let mut names = vec![];
    for entry in Dir::read_from(folder)? {
        let name = entry?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            names.push(OsString::from_vec(name));
        }
    }
    names.sort();
    Ok(names)
}

// Every folder of this daemon, for one cleanup.
pub(super) struct Vault {
    // The first is the one in the state folder.
    places: Vec<Place>,
    id: String,
    count: usize,
}
impl Vault {
    pub(super) fn open(holder: &Owner, id: &str) -> Result<Self> {
        let path = holder.removals();
        let home = Place::new(directory(&path)?, path, None)?;
        let records: Vec<_> = home.names()?;
        let mut places = vec![home];
        for record in records {
            if record.to_string_lossy().starts_with("at-")
                && let Some(place) = recorded(&places[0].folder, record)
            {
                places.push(place);
            }
        }
        Ok(Self {
            places,
            id: id.into(),
            count: 0,
        })
    }
    // The folder on `mount`: the one in the state folder if that is where it is, since a
    // move never goes from one mount to another. Else one in `near`.
    fn place(&mut self, near: &Path, mount: u64) -> Result<usize> {
        if let Some(known) = self.places.iter().position(|it| it.mount == mount) {
            return Ok(known);
        }
        let folder = directory(near)?;
        ensure!(
            Seen::of(&folder)?.mount == mount,
            "It is on a mount of its own"
        );
        let name = format!("{ELSEWHERE}{}", self.id);
        mkdirat(&folder, &name, Mode::RWXU)?;
        let made = self.record(&folder, near.join(&name));
        if made.is_err() {
            let _ = unlinkat(&folder, &name, AtFlags::REMOVEDIR);
        }
        self.places.push(made.context("No place for the removal")?);
        Ok(self.places.len() - 1)
    }
    // Written down before anything is moved there: nobody would find it after a crash.
    fn record(&self, parent: &File, path: PathBuf) -> Result<Place> {
        let name = path.file_name().context("Folder name")?;
        let folder = beneath(parent, Path::new(name))?;
        let (home, record) = (&self.places[0].folder, identity(&Seen::of(&folder)?));
        symlinkat(&path, home, &record)?;
        home.sync_all()?;
        Place::new(folder, path, Some(record))
    }
    // Moves `path` in and compares it there. What is not what was measured goes back.
    // `still` has the last word, with the place where it is now.
    pub(super) fn take(
        &mut self,
        path: &Path,
        near: &Path,
        measured: &mut Measured,
        still: &dyn Fn(&Path) -> Result<()>,
    ) -> Result<Taken> {
        let (parent, original) = measured.parent(path)?;
        let before = Seen::at(&parent, original)?;
        ensure!(measured.same(path, &before), CHANGED);
        let place = self.place(near, Seen::of(&parent)?.mount)?;
        let stem = format!("{}-{}", self.id, self.count);
        self.count += 1;
        let (taken, place) = (Taken { place, stem }, &self.places[place]);
        let stem = taken.stem.as_str();
        // Without room for the link it is still not deleted before it is compared. After
        // a crash in between, it only does not find its way back by itself.
        let _ = symlinkat(path, &place.folder, name(stem, FROM));
        let (held, flags) = (name(stem, HELD), RenameFlags::NOREPLACE);
        if let Err(error) = renameat_with(&parent, original, &place.folder, held, flags) {
            place.forget(stem);
            return Err(error).context("Artifact cannot be moved");
        }
        let arrived = || -> Result<Seen> {
            // It was in the measured cache when it went, and not somewhere else with it.
            measured.parent(path)?;
            let top = place.compare(stem, path, measured)?;
            still(&place.path.join(name(stem, HELD)))?;
            place.rename(stem, HELD, GONE)?;
            Ok(top)
        };
        match arrived() {
            Ok(top) => {
                if top.links > 1 && !top.is_dir() {
                    measured.relinked.insert(top.inode, top);
                }
                Ok(taken)
            }
            Err(error) => Err(back(place, stem, (&parent, original), error)),
        }
    }
    // Deletes it. False when the cleanup had to stop.
    pub(super) fn destroy(
        &self,
        taken: &Taken,
        path: &Path,
        measured: &mut Measured,
        report: &mut dyn Removing,
    ) -> Result<bool> {
        let (place, stem) = (&self.places[taken.place], taken.stem.as_str());
        match place.destroy(stem, Some((path, measured)), report)? {
            Destroyed::Whole => Ok(true),
            Destroyed::Stopped => Ok(false),
            // Somebody still had it open, and has changed it here.
            Destroyed::Left => {
                place.rename(stem, GONE, HELD)?;
                let parent = measured.parent(path);
                let changed = anyhow::anyhow!(CHANGED);
                Err(match parent {
                    Ok((parent, original)) => back(place, stem, (&parent, original), changed),
                    Err(_) => changed.context(kept(place, stem)),
                })
            }
        }
    }
    // Whether there is anything that an earlier cleanup has not deleted to the end.
    pub(super) fn unfinished(&self) -> bool {
        self.places.iter().any(|it| !it.stems(GONE).is_empty())
    }
    // Goes on with what an earlier cleanup has compared and not deleted to the end.
    // False when this one had to stop too.
    pub(super) fn finish(&self, report: &mut dyn Removing) -> Result<bool> {
        for place in &self.places {
            for stem in place.stems(GONE) {
                if report.stop() {
                    return Ok(false);
                }
                match place.destroy(&stem, None, report)? {
                    Destroyed::Whole => {}
                    Destroyed::Stopped => return Ok(false),
                    // Somebody has written there. It goes back, like what was not compared.
                    Destroyed::Left => place.rename(&stem, GONE, HELD)?,
                }
            }
        }
        Ok(true)
    }
    // Puts back what was moved and never compared.
    fn put_back(&self) {
        for place in &self.places {
            for stem in place.stems(HELD) {
                let back = || -> Result<()> {
                    let origin = place.origin(&stem).context("It is not known from where")?;
                    let (parent, name) = origin
                        .parent()
                        .zip(origin.file_name())
                        .context("Artifact name")?;
                    place.put_back(&stem, &directory(parent)?, name)
                };
                if let Err(error) = back() {
                    tracing::error!("{}: {error:#}", kept(place, &stem));
                }
            }
            let (held, gone) = (place.stems(HELD), place.stems(GONE));
            for stem in place.stems(FROM) {
                if !held.contains(&stem) && !gone.contains(&stem) {
                    place.forget(&stem);
                }
            }
        }
    }
    fn leftovers(&self) -> Vec<Leftover> {
        let mut found = vec![];
        for place in &self.places {
            for (state, kept) in [(GONE, false), (HELD, true)] {
                found.extend(place.stems(state).into_iter().map(|stem| Leftover {
                    path: place.origin(&stem),
                    at: place.path.join(name(&stem, state)),
                    kept,
                }));
            }
        }
        found.truncate(MOST_LEFTOVERS);
        found
    }
}
const MOST_LEFTOVERS: usize = 64;
impl Drop for Vault {
    // Nothing of ours stays beside a cache once it is empty.
    fn drop(&mut self) {
        let home = &self.places[0].folder;
        for place in &self.places[1..] {
            let parent = place.path.parent().map(directory);
            let (Some(Ok(parent)), Some(name)) = (parent, place.path.file_name()) else {
                continue;
            };
            let ours = Seen::at(&parent, name)
                .ok()
                .zip(Seen::of(&place.folder).ok());
            if ours.is_some_and(|(there, open)| there.inode == open.inode)
                && unlinkat(&parent, name, AtFlags::REMOVEDIR).is_ok()
                && let Some(record) = &place.record
            {
                let _ = unlinkat(home, record, AtFlags::empty());
            }
        }
    }
}
// Something that is moved in and compared.
pub(super) struct Taken {
    place: usize,
    stem: String,
}
fn kept(place: &Place, stem: &str) -> String {
    let at = place.path.join(name(stem, HELD));
    format!("Kept as {}, not put back", at.display())
}
fn back(
    place: &Place,
    stem: &str,
    (parent, original): (&File, &OsStr),
    why: anyhow::Error,
) -> anyhow::Error {
    match place.put_back(stem, parent, original) {
        Ok(()) => why,
        Err(_) => why.context(kept(place, stem)),
    }
}
// Names a folder for as long as it exists, also after a restart of the machine.
fn identity(seen: &Seen) -> OsString {
    let (seconds, nanos) = seen.born;
    format!("at-{}-{seconds}-{nanos}", seen.inode.1).into()
}
// A folder elsewhere that the state folder knows, if it is still that one.
fn recorded(home: &File, record: OsString) -> Option<Place> {
    let link = readlinkat(home, &record, Vec::new()).ok()?;
    let path = PathBuf::from(OsString::from_vec(link.into_bytes()));
    // What it is in may only not be mounted now.
    let parent = directory(path.parent()?).ok()?;
    let folder = beneath(&parent, Path::new(path.file_name()?)).ok();
    let ours = folder.filter(|it| Seen::of(it).is_ok_and(|seen| identity(&seen) == record));
    let Some(folder) = ours else {
        let _ = unlinkat(home, &record, AtFlags::empty());
        return None;
    };
    Place::new(folder, path, Some(record)).ok()
}

// Between two cleanups: puts back what was never compared, and says what is left.
pub(crate) fn settle(holder: &Owner) -> Vec<Leftover> {
    match Vault::open(holder, "settle") {
        Ok(vault) => {
            vault.put_back();
            vault.leftovers()
        }
        Err(error) => {
            tracing::error!("what removals have left is not known: {error:#}");
            vec![]
        }
    }
}
