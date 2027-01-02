// Where a removal happens: a folder that belongs to this daemon alone. What goes is
// moved there first, in one step, so that nobody who uses its old place can change it
// any more. There it is compared with what was measured, and only then deleted.
//
// A name in such a folder says how far that has come:
//   <n>.of    a link whose text says what it is and whose
//   <n>.in    a link to the cache that it was in
//   <n>.from  a link to where it was. All three are there before anything is moved
//   <n>.held  moved and not compared yet. It is not deleted: after a crash it goes back
//   <n>.gone  compared. It is deleted, by a later cleanup too, if that one may
//   <n>.upto  a link to the folder in it where its deletion was stopped. Its ctime says when
use super::reserve::{Reserve, no_room};
use crate::{
    model::{Kind, Pins, now, on_request},
    state::Owner,
};
use anyhow::{Context, Error, Result, anyhow, bail, ensure};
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
    os::unix::{
        ffi::{OsStrExt as _, OsStringExt as _},
        fs::MetadataExt as _,
    },
    path::{Component, Path, PathBuf},
};
use storage_api::model::{Leftover, WaitsFor};

// The beginning of its name where it cannot be in the state folder, because the cache is
// on another mount.
const ELSEWHERE: &str = ".she3list-storage-removals-";
const OF: &str = "of";
const IN: &str = "in";
const FROM: &str = "from";
const UPTO: &str = "upto";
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

// Seconds and nanoseconds.
type Time = (i64, i64);

// What the disk says about one entry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub(crate) inode: (u64, u64),
    size: u64,
    modified: Time,
    changed: Time,
    links: u64,
    mode: u32,
    blocks: u64,
    born: Time,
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

// How it is known that an entry of what was taken out is what was compared.
enum Known<'k, 't> {
    // It was just measured at this path.
    Measured(&'k Path, &'k mut Measured<'t>),
    // An earlier cleanup has left it.
    Since(Since),
}
// Nothing is left of what an earlier cleanup had measured but the time. Everything that it
// compared has not changed since before the move, and that shows in the ctime, which nobody
// can set: a write, a new name and a move all change it. So an entry with a ctime from then or
// later is somebody's, also when its other times are old.
//
// Our own deletions change the ctime too: that of the folder, and that of the other names of a
// file. The folders are written down when a removal stops. The files are not, so what is left of
// a file with several names, one of which has gone by then, counts as somebody's and goes back.
struct Since {
    // When it was written down, just before the move.
    at: Time,
    // The folder where the deletion was stopped, and when. Until then it had deleted something
    // there and in the folders around it, and nowhere else. Of a single file only the time.
    upto: Option<(PathBuf, Time)>,
    // Files with several names, as this removal of one of them left them.
    relinked: HashMap<(u64, u64), Seen>,
}
impl Known<'_, '_> {
    // A folder in it, which may be entered and go.
    fn folder(&self, below: &Path, seen: &Seen) -> bool {
        match self {
            Self::Measured(path, measured) => {
                let found = measured.entries.get(joined(path, below).as_path());
                found.is_some_and(|it| (it.dev(), it.ino()) == seen.inode)
            }
            // What it was moved out of itself is not looked at: it has its name from us.
            Self::Since(since) => {
                let stopped = |(upto, when): &(PathBuf, Time)| {
                    upto.starts_with(below) && seen.changed < *when
                };
                nowhere(below)
                    || seen.changed < since.at
                    || since.upto.as_ref().is_some_and(stopped)
            }
        }
    }
    fn file(&self, below: &Path, seen: &Seen) -> bool {
        match self {
            Self::Measured(path, measured) if nowhere(below) => measured.same_but_moved(path, seen),
            Self::Measured(path, measured) => measured.same(&joined(path, below), seen),
            // The move has changed its ctime. What counts is when it was left.
            Self::Since(since) if nowhere(below) => {
                let left = since.upto.as_ref().is_some_and(|it| seen.changed < it.1);
                left && seen.modified < since.at
            }
            Self::Since(since) => {
                let relinked = since.relinked.get(&seen.inode);
                seen.changed < since.at || relinked.is_some_and(|it| it.same(seen))
            }
        }
    }
    fn relink(&mut self, now: Seen) {
        let relinked = match self {
            Self::Measured(_, measured) => &mut measured.relinked,
            Self::Since(since) => &mut since.relinked,
        };
        relinked.insert(now.inode, now);
    }
}
fn nowhere(below: &Path) -> bool {
    below.as_os_str().is_empty()
}
// Without a `/` at the end for what is nowhere below it.
fn joined(path: &Path, below: &Path) -> PathBuf {
    match nowhere(below) {
        true => path.into(),
        false => path.join(below),
    }
}

// What is taken out: whose it is, and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub(super) path: PathBuf,
    // All of what the plan had selected. It is this that a pin holds, as it does before.
    pub(super) cache: PathBuf,
    pub(super) kind: Kind,
    pub(super) owner: PathBuf,
}
impl Record {
    fn text(&self) -> OsString {
        let mut text = OsString::from(format!("{:?} ", self.kind));
        text.push(&self.owner);
        text
    }
    fn read(of: &OsStr, cache: PathBuf, path: PathBuf) -> Option<Self> {
        let of = of.as_bytes();
        let end = of.iter().position(|byte| *byte == b' ')?;
        let (kind, owner) = (&of[..end], OsStr::from_bytes(&of[end + 1..]));
        let kind = |it: &&Kind| format!("{it:?}").as_bytes() == kind;
        Some(Self {
            path,
            cache,
            kind: *KINDS.iter().find(kind)?,
            owner: owner.into(),
        })
    }
}
const KINDS: [Kind; 13] = [
    Kind::Node,
    Kind::NodeModules,
    Kind::Gradle,
    Kind::Python,
    Kind::Playwright,
    Kind::CargoRegistry,
    Kind::Cargo,
    Kind::CargoShared,
    Kind::CargoAux,
    Kind::CargoUnits,
    Kind::CargoIncremental,
    Kind::Logs,
    Kind::AgentScratch,
];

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
    fn link(&self, stem: &str, state: &str) -> Option<OsString> {
        let link = readlinkat(&self.folder, name(stem, state), Vec::new()).ok()?;
        Some(OsString::from_vec(link.into_bytes()))
    }
    fn origin(&self, stem: &str) -> Option<PathBuf> {
        self.link(stem, FROM).map(Into::into)
    }
    fn record(&self, stem: &str) -> Option<Record> {
        let cache = self.link(stem, IN)?;
        Record::read(&self.link(stem, OF)?, cache.into(), self.origin(stem)?)
    }
    // Before anything is moved. Where it was is written last: that is from when on everything
    // in it that changes is somebody's.
    fn write_down(&self, stem: &str, record: &Record) -> Result<()> {
        let write = || -> Result<()> {
            symlinkat(record.text(), &self.folder, name(stem, OF))?;
            symlinkat(&record.cache, &self.folder, name(stem, IN))?;
            symlinkat(&record.path, &self.folder, name(stem, FROM))?;
            ensure!(
                self.record(stem).as_ref() == Some(record),
                "It was not read back"
            );
            Ok(())
        };
        write().inspect_err(|_| self.forget(stem))
    }
    fn forget(&self, stem: &str) {
        for state in [UPTO, FROM, IN, OF] {
            let _ = unlinkat(&self.folder, name(stem, state), AtFlags::empty());
        }
    }
    // What an earlier cleanup has left is known by the time at which it took it. Nothing is
    // when the clock has not come to that yet.
    fn since(&self, stem: &str) -> Option<Since> {
        let at = Seen::at(&self.folder, name(stem, FROM)).ok()?.changed;
        let upto = || {
            let path = PathBuf::from(self.link(stem, UPTO)?);
            let when = Seen::at(&self.folder, name(stem, UPTO)).ok()?.changed;
            Some((path.strip_prefix(".").ok()?.to_owned(), when))
        };
        (at.0 <= i64::try_from(now()).ok()?).then(|| Since {
            at,
            upto: upto(),
            relinked: HashMap::new(),
        })
    }
    // Where a deletion was stopped. Without it the next one takes the folders in which this one
    // has deleted something, or the single file that it was, for changed by somebody, and they
    // go back.
    fn stopped_in(&self, stem: &str, below: &Path) {
        let _ = unlinkat(&self.folder, name(stem, UPTO), AtFlags::empty());
        // Later than the last deletion, also for a clock that goes in steps.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let below = Path::new(".").join(below);
        let _ = symlinkat(below, &self.folder, name(stem, UPTO));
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
    // The same by what is written down about it. The place where it was may be another one now.
    fn put_back_there(&self, stem: &str) -> Result<()> {
        let origin = self.origin(stem).context("It is not known where it was")?;
        let (parent, name) = origin
            .parent()
            .zip(origin.file_name())
            .context("Artifact name")?;
        self.put_back(stem, &directory(parent)?, name)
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
    // Deletes what was compared, one folder after the other, each with all that is in it.
    // Every entry is looked at once more, and one that is not what was compared stays, with
    // the folders that it is in.
    fn destroy(
        &self,
        stem: &str,
        known: &mut Known,
        report: &mut dyn Removing,
    ) -> Result<Destroyed> {
        let (gone, nowhere) = (OsString::from(name(stem, GONE)), PathBuf::new());
        // Why something stays, for the first that does.
        let mut left: Option<Error> = None;
        let mut touched = false;
        let mut open: Vec<Opened> = vec![];
        let top = Seen::at(&self.folder, &gone)?;
        if !top.is_dir() {
            if report.stop() {
                // Only the cleanup that compared it can say from when on it has to stay as it is.
                if matches!(known, Known::Measured(..)) {
                    self.stopped_in(stem, &nowhere);
                }
                return Ok(Destroyed::Stopped);
            }
            if let Err(error) = self.unlink((&self.folder, &gone), top, &nowhere, known, report) {
                return Ok(Destroyed::Left(error));
            }
        } else {
            match self.enter(&self.folder, &gone, nowhere, known) {
                Ok(folder) => open.push(folder),
                Err(error) => return Ok(Destroyed::Left(error)),
            }
        }
        while let Some(here) = open.last_mut() {
            let Some(name) = here.names.next() else {
                // It goes when nothing stays in it, and when it still is the one that was
                // entered.
                let done = open.pop();
                let Some(done) = done else { break };
                let (folder, name) = match (open.last(), done.below.file_name()) {
                    (Some(around), Some(name)) => (&around.folder, name),
                    _ => (&self.folder, gone.as_os_str()),
                };
                let go = || -> Result<()> {
                    ensure!(Seen::at(folder, name)?.inode == done.inode, CHANGED);
                    unlinkat(folder, name, AtFlags::REMOVEDIR)?;
                    Ok(())
                };
                match go() {
                    Ok(()) => touched = true,
                    Err(error) => _ = left.get_or_insert(error),
                }
                continue;
            };
            if report.stop() {
                // What is somebody's goes back now, and not when somebody cleans again.
                if let Some(why) = left {
                    return Ok(Destroyed::Left(why));
                }
                if touched {
                    self.stopped_in(stem, &here.below);
                }
                return Ok(Destroyed::Stopped);
            }
            let below = here.below.join(&name);
            let went = match Seen::at(&here.folder, &name) {
                Ok(seen) if seen.is_dir() => match self.enter(&here.folder, &name, below, known) {
                    Ok(folder) => {
                        open.push(folder);
                        continue;
                    }
                    Err(error) => Err(error),
                },
                Ok(seen) => self.unlink((&here.folder, &name), seen, &below, known, report),
                Err(error) => Err(error),
            };
            match went {
                Ok(()) => touched = true,
                Err(error) => _ = left.get_or_insert(error),
            }
        }
        if let Some(why) = left {
            return Ok(Destroyed::Left(why));
        }
        self.forget(stem);
        Ok(Destroyed::Whole)
    }
    // A folder in what was taken out, if it is one of those that were compared.
    fn enter(&self, around: &File, name: &OsStr, below: PathBuf, known: &Known) -> Result<Opened> {
        let folder = beneath(around, Path::new(name))?;
        let seen = Seen::of(&folder)?;
        ensure!(seen.mount == self.mount, MOUNTED);
        ensure!(known.folder(&below, &seen), CHANGED);
        Ok(Opened {
            names: names(&folder)?.into_iter(),
            inode: seen.inode,
            folder,
            below,
        })
    }
    // One file, as it was just seen. An error when it is not what was compared, or cannot go.
    fn unlink(
        &self,
        (folder, name): (&File, &OsStr),
        seen: Seen,
        below: &Path,
        known: &mut Known,
        report: &mut dyn Removing,
    ) -> Result<()> {
        ensure!(seen.mount == self.mount, MOUNTED);
        ensure!(known.file(below, &seen), CHANGED);
        // Another name of it changes with this one, and is still what was measured.
        let handle = (seen.links > 1).then(|| {
            let flags = OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW;
            openat(folder, name, flags, Mode::empty()).map(File::from)
        });
        let handle = handle.transpose()?;
        unlinkat(folder, name, AtFlags::empty())?;
        report.removed(if seen.links == 1 {
            seen.blocks * 512
        } else {
            0
        });
        if let Some(handle) = handle {
            known.relink(Seen::of(&handle)?);
        }
        Ok(())
    }
}
// A folder that is being deleted, with the names in it that nobody has looked at yet.
struct Opened {
    folder: File,
    inode: (u64, u64),
    below: PathBuf,
    names: std::vec::IntoIter<OsString>,
}
enum Destroyed {
    Whole,
    // The cleanup had to stop. The next one that may goes on with it.
    Stopped,
    // Something in it is not to be deleted, or cannot be.
    Left(Error),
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
    // Folders beside a cache whose disk is not there now.
    away: Vec<PathBuf>,
    reserve: Reserve,
    id: String,
    count: usize,
}
impl Vault {
    pub(super) fn open(holder: &Owner, id: &str) -> Result<Self> {
        let path = holder.removals();
        let home = Place::new(directory(&path)?, path, None)?;
        let records: Vec<_> = home.names()?;
        let (mut places, mut away) = (vec![home], vec![]);
        for record in records {
            if !record.to_string_lossy().starts_with("at-") {
                continue;
            }
            match recorded(&places[0].folder, record) {
                Ok(Some(place)) => places.push(place),
                Ok(None) => {}
                Err(path) => away.push(path),
            }
        }
        let reserve = Reserve::of(holder);
        reserve.make();
        Ok(Self {
            places,
            away,
            reserve,
            id: id.into(),
            count: 0,
        })
    }
    // Once something has gone there may be room again for what is kept.
    pub(super) fn keep_room(&self) {
        self.reserve.make();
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
        // Its disk may be another one than that of the state, and then what is kept here is no
        // room there.
        (self.reserve)
            .with_room(|| Ok(mkdirat(&folder, &name, Mode::RWXU)?))
            .context("No place for the removal")?;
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
        let home = &self.places[0].folder;
        let (ours, parent) = (Seen::of(&folder)?, Seen::of(parent)?);
        let record = OsString::from(format!("at-{}-{}", identity(&ours), identity(&parent)));
        (self.reserve).with_room(|| Ok(symlinkat(&path, home, &record)?))?;
        home.sync_all()?;
        Place::new(folder, path, Some(record))
    }
    // Moves `path` in and compares it there. What is not what was measured goes back.
    // `still` has the last word, with the place where it is now.
    pub(super) fn take(
        &mut self,
        record: &Record,
        near: &Path,
        measured: &mut Measured,
        still: &dyn Fn(&Path) -> Result<()>,
    ) -> Result<Taken> {
        let path = record.path.as_path();
        let (parent, original) = measured.parent(path)?;
        let before = Seen::at(&parent, original)?;
        ensure!(measured.same(path, &before), CHANGED);
        let place = self.place(near, Seen::of(&parent)?.mount)?;
        let stem = format!("{}-{}", self.id, self.count);
        self.count += 1;
        let (taken, place) = (Taken { place, stem }, &self.places[place]);
        let stem = taken.stem.as_str();
        (self.reserve)
            .with_room(|| place.write_down(stem, record))
            .context("What it is cannot be written down")?;
        let (held, flags) = (name(stem, HELD), RenameFlags::NOREPLACE);
        let held = held.as_str();
        let go = || {
            Ok(renameat_with(
                &parent,
                original,
                &place.folder,
                held,
                flags,
            )?)
        };
        if let Err(error) = self.reserve.with_room(go) {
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
        match place.destroy(stem, &mut Known::Measured(path, measured), report)? {
            Destroyed::Whole => Ok(true),
            Destroyed::Stopped => Ok(false),
            // Somebody still had it open, and has changed it here.
            Destroyed::Left(why) => {
                place.rename(stem, GONE, HELD)?;
                Err(match measured.parent(path) {
                    Ok((parent, original)) => back(place, stem, (&parent, original), why),
                    Err(_) => why.context(kept(place, stem)),
                })
            }
        }
    }
    // Whether an earlier cleanup has left anything, whoever may have it.
    pub(super) fn has_left(&self) -> bool {
        self.places.iter().any(|it| !it.stems(GONE).is_empty())
    }
    // What an earlier cleanup has compared and not deleted to the end, as far as this one may
    // have it. Without a record of what it was, nobody may.
    fn unfinished(&self, may: &dyn Fn(&Record, &Path) -> bool) -> Vec<(&Place, String)> {
        let of = |place| move |stem| (place, stem);
        let all =
            (self.places.iter()).flat_map(|place| place.stems(GONE).into_iter().map(of(place)));
        all.filter(|(place, stem)| {
            let at = place.path.join(name(stem, GONE));
            place.record(stem).is_some_and(|record| may(&record, &at))
        })
        .collect()
    }
    // Goes on with that. False when this cleanup had to stop too.
    pub(super) fn finish(
        &self,
        may: &dyn Fn(&Record, &Path) -> bool,
        report: &mut dyn Removing,
    ) -> Result<bool> {
        for (place, stem) in self.unfinished(may) {
            if report.stop() {
                return Ok(false);
            }
            let destroyed = match place.since(&stem) {
                Some(since) => place.destroy(&stem, &mut Known::Since(since), report)?,
                None => Destroyed::Left(anyhow!("It is from a time that is still to come")),
            };
            match destroyed {
                Destroyed::Whole => {}
                Destroyed::Stopped => return Ok(false),
                // It goes back, like what was not compared.
                Destroyed::Left(why) => {
                    place.rename(&stem, GONE, HELD)?;
                    tracing::info!("{}: {why:#}", kept(place, &stem));
                    return_home(place, &stem);
                }
            }
        }
        Ok(true)
    }
    // Puts back what was moved and never compared, and what nobody can say anything about.
    fn put_back(&self) {
        for place in &self.places {
            for stem in place.stems(GONE) {
                if place.record(&stem).is_none()
                    && let Err(error) = place.rename(&stem, GONE, HELD)
                {
                    tracing::error!("{}: {error:#}", kept(place, &stem));
                }
            }
            for stem in place.stems(HELD) {
                return_home(place, &stem);
            }
            let (held, gone) = (place.stems(HELD), place.stems(GONE));
            let written = [OF, IN, FROM, UPTO];
            for stem in written.iter().flat_map(|it| place.stems(it)) {
                if !held.contains(&stem) && !gone.contains(&stem) {
                    place.forget(&stem);
                }
            }
        }
    }
    fn leftovers(&self, pins: &Pins) -> Vec<Leftover> {
        let mut found: Vec<_> = (self.away.iter())
            .map(|path| Leftover {
                path: None,
                at: path.clone(),
                kind: None,
                owner: None,
                waits_for: WaitsFor::Disk,
            })
            .collect();
        for place in &self.places {
            for state in [HELD, GONE] {
                found.extend(place.stems(state).into_iter().map(|stem| {
                    let record = place.record(&stem);
                    let waits_for = match &record {
                        Some(record) if state == GONE => waits_for(record, pins),
                        _ => WaitsFor::Place,
                    };
                    Leftover {
                        path: place.origin(&stem),
                        at: place.path.join(name(&stem, state)),
                        kind: record.as_ref().map(|it| it.kind),
                        owner: record.map(|it| it.owner),
                        waits_for,
                    }
                }));
            }
        }
        // What goes by itself is what may be left out.
        found.sort_by_key(|it| it.waits_for == WaitsFor::Cleanup);
        found.truncate(MOST_LEFTOVERS);
        found
    }
}
fn waits_for(record: &Record, pins: &Pins) -> WaitsFor {
    if pins.hold(&record.cache) {
        WaitsFor::Unpinning
    } else if on_request(record.kind) {
        WaitsFor::Request
    } else {
        WaitsFor::Cleanup
    }
}
fn return_home(place: &Place, stem: &str) {
    if let Err(error) = place.put_back_there(stem) {
        tracing::error!("{}: {error:#}", kept(place, stem));
    }
}
const MOST_LEFTOVERS: usize = 64;
impl Drop for Vault {
    // Nothing of ours stays beside a cache once it is empty.
    fn drop(&mut self) {
        self.reserve.make();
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
// Names a folder for as long as it exists, also after a restart of the machine: the number of
// its device may be another one then.
fn identity(seen: &Seen) -> String {
    let (seconds, nanos) = seen.born;
    format!("{}-{seconds}-{nanos}", seen.inode.1)
}
// A folder elsewhere that the state folder knows. None when it is gone, and its path when that
// cannot be said: the folder that it was in is not there, or is another one, as the place is
// where a disk was mounted.
fn recorded(home: &File, record: OsString) -> Result<Option<Place>, PathBuf> {
    let link = readlinkat(home, &record, Vec::new()).map(|it| it.into_bytes());
    let path = PathBuf::from(OsString::from_vec(link.unwrap_or_default()));
    let look = || -> Result<Option<Place>> {
        let (parent, name) = (path.parent().zip(path.file_name())).context("Folder name")?;
        let parent = directory(parent)?;
        let recorded = record.to_string_lossy();
        let is = |it: &Seen| recorded.starts_with(&format!("at-{}-", identity(it)));
        match Seen::at(&parent, name) {
            Ok(seen) if is(&seen) => {
                let folder = beneath(&parent, Path::new(name))?;
                ensure!(is(&Seen::of(&folder)?), CHANGED);
                return Place::new(folder, path.clone(), Some(record.clone())).map(Some);
            }
            Ok(_) => {}
            Err(error) if error.downcast_ref() == Some(&Errno::NOENT) => {}
            Err(error) => return Err(error),
        }
        let around = format!("-{}", identity(&Seen::of(&parent)?));
        ensure!(recorded.ends_with(&around), "Its disk is away");
        unlinkat(home, &record, AtFlags::empty())?;
        Ok(None)
    };
    look().map_err(|_| path.clone())
}

// Whether the system does what a removal needs to be safe. Without it none is begun. It is tried
// with a file, a link and a move of our own: some systems say only then that they cannot.
pub(crate) fn able(holder: &Owner) -> Result<()> {
    const TRIAL: [&str; 3] = ["trial-file", "trial-link", "trial-moved"];
    let look = || -> Result<()> {
        let folder = directory(&holder.removals()).context("openat2")?;
        Seen::of(&beneath(&folder, Path::new(".")).context("openat2")?).context("statx")?;
        let [file, link, moved] = TRIAL;
        let clear = || {
            for name in TRIAL {
                let _ = unlinkat(&folder, name, AtFlags::empty());
            }
        };
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
        let rename = |to| renameat_with(&folder, file, &folder, to, RenameFlags::NOREPLACE);
        let try_all = || -> Result<()> {
            clear();
            openat(&folder, file, flags, Mode::RUSR | Mode::WUSR)?;
            symlinkat("where it was", &folder, link).context("symlinkat")?;
            match rename(link) {
                Err(Errno::EXIST) => {}
                Ok(()) => bail!("renameat2: it replaces what is there"),
                Err(error) => return Err(error).context("renameat2"),
            }
            rename(moved).context("renameat2")
        };
        let tried = Reserve::of(holder).with_room(try_all);
        clear();
        // On a full disk nobody can say. The removal itself would.
        tried.or_else(|error| if no_room(&error) { Ok(()) } else { Err(error) })
    };
    look().context("This system does not do what a removal needs")
}

// Between two cleanups: puts back what was never compared, and says what is left.
pub(crate) fn settle(holder: &Owner, pins: &Pins) -> Vec<Leftover> {
    match Vault::open(holder, "settle") {
        Ok(vault) => {
            vault.put_back();
            vault.leftovers(pins)
        }
        Err(error) => {
            tracing::error!("what removals have left is not known: {error:#}");
            vec![]
        }
    }
}
