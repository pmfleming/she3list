//! The store's directory: names, safe opening, locks and small records.
use crate::{
    error::EngineError,
    faults::{Fault, Faults},
    health::SetAsideLog,
};
use sha2::{Digest as _, Sha256};
use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read as _, Write as _},
    num::ParseIntError,
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use store_logic::recovery::Copies;

/// Where everything is. The only place that knows the physical layout: which
/// namespaces are in which file, and what lies beside it.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) directory: PathBuf,
    /// The namespace that has this file to itself. `None`: all of them share it.
    pub(crate) only: Option<&'static str>,
    /// What may be kept beside it.
    pub(crate) copies: Copies,
    /// The namespace has a directory for large contents.
    pub(crate) with_contents: bool,
}

/// Part of the name of every file that was rejected and kept.
pub(crate) const SET_ASIDE: &str = ".unreadable-";

/// Part of the name of a log that lay beside a database and was not its own. It never has the
/// name of a log of anything that is there, so nothing reads it. After it comes the time.
const FOREIGN: &str = ".foreign-";
const LOG: &str = SIDE_FILES[0];
/// How long the store keeps such a log: what is in it may be nowhere else. Decided by the
/// owner on 2 January 2027.
const KEPT_ASIDE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How old such a log can be. If it seems to be older, the clock was wrong, then or now.
const BELIEVED_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// By how much the clock has to be corrected before a log gets another time for it.
const CORRECTED_MS: i64 = 60 * 1000;
/// The ending of a log while the store takes it away and has not looked at it there yet. If the
/// process is killed then, the next start gives the name back (`return_log`).
const PARTING: &str = ".parting-wal";

/// Beside a database while it is being moved aside: under which name.
const MOVING: &str = ".moving";

/// What Turso puts beside a database: the log, and the memory it shares
/// between processes.
pub(crate) const SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-tshm"];

/// Which files the engine has open beside a database (`Layout::beside_open`).
pub(crate) type Beside = [Option<Identity>; 2];

/// How a record of these files calls them, in the same order.
pub(crate) const BESIDE: [&str; 2] = ["log", "index"];

/// The directory for contents that are too large for rows. Named like a side
/// file, so that it is moved and deleted together with its database.
const CONTENTS: &str = "-contents";

/// Everything that may belong to a database, in the order in which it is moved
/// or deleted.
fn whole_set() -> impl Iterator<Item = &'static str> {
    std::iter::once("").chain(SIDE_FILES).chain([CONTENTS])
}

impl Layout {
    /// What the names of this file and of everything that belongs to it begin
    /// with. A namespace has only letters and digits, so no name can be taken
    /// for that of another file.
    fn stem(&self) -> String {
        match self.only {
            None => "she3list".into(),
            Some(namespace) => format!("she3list.{namespace}"),
        }
    }
    fn named(&self, name: &str) -> PathBuf {
        self.directory.join(format!("{}.{name}", self.stem()))
    }
    /// A name in `directory` that has always gone without a beginning in the
    /// shared layout.
    fn plain(&self, directory: &Path, name: &str) -> PathBuf {
        match self.only {
            None => directory.join(name),
            Some(_) => directory.join(format!("{}.{name}", self.stem())),
        }
    }
    pub(crate) fn main(&self) -> PathBuf {
        self.named("db")
    }
    pub(crate) fn contents(&self) -> PathBuf {
        beside(&self.main(), CONTENTS)
    }
    pub(crate) fn log(&self) -> PathBuf {
        beside(&self.main(), "-wal")
    }
    /// The log, and where several processes share the file, the index of it that
    /// they share. The engine opens each once, empties the log in its place, and
    /// never makes another. So as long as the database is open, these are the same
    /// files, unless somebody else has deleted or replaced them.
    pub(crate) fn beside_open(&self) -> Beside {
        let index = self.only.is_none().then(|| beside(&self.main(), "-tshm"));
        [Some(self.log()), index].map(|path| Identity::of(&path?).ok())
    }
    /// Exclusive, held only while opening or recovering. Shared file only.
    pub(crate) fn gate(&self) -> PathBuf {
        self.named("gate.lock")
    }
    /// Exclusive, for one write transaction or one opening of the database.
    /// Shared file only.
    pub(crate) fn turn(&self) -> PathBuf {
        self.named("write.lock")
    }
    /// Shared by readers, exclusive for whoever empties the log.
    pub(crate) fn readers(&self) -> PathBuf {
        self.named("read.lock")
    }
    /// Shared by every process that has the database open. Shared file only.
    pub(crate) fn session(&self) -> PathBuf {
        self.named("session.lock")
    }
    /// Which engine version has the database open, or had it last. Written by
    /// whoever opens it while nobody else has.
    pub(crate) fn engine(&self) -> PathBuf {
        self.named("engine")
    }
    /// How the log ends that lies beside the database (`written`). Only for a file of its own.
    pub(crate) fn written(&self) -> PathBuf {
        self.named("written")
    }
    /// Exists while the database needs to be checked.
    pub(crate) fn marker(&self) -> PathBuf {
        self.named("recover")
    }
    pub(crate) fn last_recovery(&self) -> PathBuf {
        self.plain(&self.directory, "last-recovery")
    }
    /// The report of a recovery that has begun, until it has ended.
    pub(crate) fn recovering(&self) -> PathBuf {
        self.named("recovering")
    }
    /// Exists from the moment when a person is asked about the database until it
    /// can be opened again.
    pub(crate) fn asked(&self) -> PathBuf {
        self.named("asked")
    }
    /// Exclusive, held by the process that writes the namespace. If the
    /// namespace has a file to itself, this is what keeps everybody else out
    /// of it.
    pub(crate) fn ownership(&self, namespace: &str) -> PathBuf {
        self.directory.join(format!("{namespace}.owner.lock"))
    }
    pub(crate) fn snapshots(&self) -> PathBuf {
        self.directory.join("snapshots")
    }
    /// The name of a finished snapshot begins with this.
    pub(crate) fn snapshot_prefix(&self) -> String {
        format!("{}-", self.stem())
    }
    /// What the name of a finished snapshot says between that and its end.
    pub(crate) fn snapshot_named<'a>(&self, name: &'a str) -> Option<&'a str> {
        let named = name.strip_prefix(&self.snapshot_prefix())?;
        let named = named.strip_suffix(".db")?;
        named
            .starts_with(|first: char| first.is_ascii_digit())
            .then_some(named)
    }
    pub(crate) fn partial_snapshot(&self) -> PathBuf {
        self.plain(&self.snapshots(), "partial.db")
    }
    pub(crate) fn snapshot_lock(&self) -> PathBuf {
        self.plain(&self.snapshots(), "lock")
    }
    pub(crate) fn last_snapshot(&self) -> PathBuf {
        self.plain(&self.snapshots(), "last-attempt")
    }

    /// Check the files of the open database, and let nobody else read them.
    pub(crate) fn protect(&self) -> io::Result<()> {
        match self.only {
            None => protect(&self.main()),
            Some(_) => protect_unopened(&self.main()),
        }
    }
}

pub(crate) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn modified_ms(path: &Path) -> Option<i64> {
    let modified = fs::symlink_metadata(path).ok()?.modified().ok()?;
    i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

pub(crate) fn length(path: &Path) -> u64 {
    fs::symlink_metadata(path).map_or(0, |meta| meta.len())
}

/// What is in a directory of the store: nothing if it is missing. Never through
/// a link, because then the names in it are not the store's, whatever they look
/// like.
pub(crate) fn entries(directory: &Path) -> io::Result<Vec<PathBuf>> {
    if !present(directory)? {
        return Ok(Vec::new());
    }
    own_directory(directory)?;
    let entries = fs::read_dir(directory)?;
    entries.map(|entry| Ok(entry?.path())).collect()
}

/// Which of the files that were ever in the store's directory has a name. The
/// number alone does not say that: a file system may give a new file the number
/// of the one that was just deleted. When a file was made belongs to it for as
/// long as it exists, whatever is written into it, and nothing can set it.
///
/// The device is left out. It can have another number after a restart of the
/// machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Identity {
    number: u64,
    /// In nanoseconds since 1970. 0 where the file system does not know it.
    made: u64,
}

impl Identity {
    pub(crate) fn of(path: &Path) -> io::Result<Self> {
        fs::symlink_metadata(path).map(|meta| Self::from(&meta))
    }
}

/// As a line of a record has it.
impl fmt::Display for Identity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.number, self.made)
    }
}

impl FromStr for Identity {
    type Err = ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (number, made) = text.split_once(' ').unwrap_or((text, ""));
        Ok(Self {
            number: number.parse()?,
            made: made.parse()?,
        })
    }
}

impl From<&fs::Metadata> for Identity {
    fn from(meta: &fs::Metadata) -> Self {
        let made = meta.created().ok();
        let made = made.and_then(|made| made.duration_since(UNIX_EPOCH).ok());
        Self {
            number: meta.ino(),
            made: made
                .and_then(|made| u64::try_from(made.as_nanos()).ok())
                .unwrap_or(0),
        }
    }
}

/// Which file has a name, and how it looks. Enough to notice that it was
/// replaced or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) identity: Identity,
    length: u64,
    modified: (i64, i64),
}

impl Mark {
    /// `None` if there is nothing.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        Some(Self::from(&meta))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.length == 0
    }

    pub(crate) fn is_as_long_as(&self, other: &Self) -> bool {
        self.length == other.length
    }
}

impl From<&fs::Metadata> for Mark {
    fn from(meta: &fs::Metadata) -> Self {
        Self {
            identity: meta.into(),
            length: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
        }
    }
}

/// The same for a time in which nobody is to touch the file, the store included.
/// Any change shows, also one that hides itself: nothing can set the time of the
/// last change, but a new name or the rights of a file change it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sight {
    pub(crate) mark: Mark,
    changed: (i64, i64),
}

impl Sight {
    /// `None` if there is nothing.
    pub(crate) fn of(path: &Path) -> io::Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(Self {
                mark: (&meta).into(),
                changed: (meta.ctime(), meta.ctime_nsec()),
            })),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// As a line of a record has it.
impl fmt::Display for Mark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (seconds, rest) = self.modified;
        write!(
            formatter,
            "{} {} {seconds} {rest}",
            self.identity, self.length
        )
    }
}

impl FromStr for Mark {
    type Err = ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split(' ').chain(std::iter::repeat(""));
        let mut next = || parts.next().unwrap_or_default();
        Ok(Self {
            identity: Identity {
                number: next().parse()?,
                made: next().parse()?,
            },
            length: next().parse()?,
            modified: (next().parse()?, next().parse()?),
        })
    }
}

/// What is in this file, as a short text that another content does not have. `None` if the
/// file does not look like this, or not any more when all of it was read.
pub(crate) fn digest_of(path: &Path, mark: Mark) -> io::Result<Option<String>> {
    let mut file = private_file(path, Create::Never)?;
    let mut digest = Sha256::new();
    let mut part = vec![0; 1 << 20];
    while Mark::from(&file.metadata()?) == mark {
        let length = file.read(&mut part)?;
        if length == 0 {
            let whole = digest.finalize();
            return Ok(Some(
                whole.iter().map(|byte| format!("{byte:02x}")).collect(),
            ));
        }
        digest.update(&part[..length]);
    }
    Ok(None)
}

fn unsafe_file(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} {why}", path.display()),
    )
}

/// Create a directory only this user can enter, or make sure it is one.
pub(crate) fn private_directory(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    own_directory(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn own_directory(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(unsafe_file(
            path,
            "must be a directory owned by this user, not a symlink",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Create {
    Never,
    IfMissing,
    /// Fail if anything is there.
    New,
}

/// Open a file for reading and writing: never through a link, only if it is a
/// plain file of this user with one name, and readable by nobody else. Whatever is wrong with
/// it, the error names it.
pub(crate) fn private_file(path: &Path, create: Create) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create == Create::IfMissing)
        .create_new(create == Create::New)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .map_err(|error| {
            let why = format!("{} cannot be opened: {error}", path.display());
            io::Error::new(error.kind(), why)
        })?;
    let meta = file.metadata()?;
    check_private(path, &meta)?;
    // Only if it is needed: this counts as a change of the file (`Sight`).
    if meta.mode() & 0o777 != 0o600 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

fn check_private(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if !meta.is_file() || meta.uid() != rustix::process::geteuid().as_raw() || meta.nlink() != 1 {
        return Err(unsafe_file(
            path,
            "must be a plain file of this user without other names",
        ));
    }
    Ok(())
}

/// Whether anything, even a dangling link, has this name.
pub(crate) fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Check and protect a database's files. Turso's own locks survive this: in
/// multi-process mode they belong to an open file description on `-tshm`, not
/// to the process, so closing another descriptor does not drop them.
fn protect(main: &Path) -> io::Result<()> {
    drop(private_file(main, Create::Never)?);
    for suffix in SIDE_FILES {
        let path = beside(main, suffix);
        if present(&path)? {
            drop(private_file(&path, Create::Never)?);
        }
    }
    Ok(())
}

/// The same for a database that has a file to itself, while it is open. The
/// lock that Turso holds on such a file belongs to the process and ends as soon
/// as the process closes any descriptor of the file, so this opens nothing. The
/// directory belongs to this user alone, so nobody can put a link there between
/// the look and the change.
fn protect_unopened(main: &Path) -> io::Result<()> {
    for suffix in std::iter::once("").chain(SIDE_FILES) {
        let path = beside(main, suffix);
        let meta = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && !suffix.is_empty() => continue,
            meta => meta?,
        };
        check_private(&path, &meta)?;
        if meta.mode() & 0o777 != 0o600 {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// The engine keeps files beside a database, and no directories. One that has the name of
/// such a file is somebody else's. Nobody can use the database then, and that is not its fault.
pub(crate) fn no_directory_beside(main: &Path) -> io::Result<()> {
    for path in SIDE_FILES.map(|suffix| beside(main, suffix)) {
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            let kind = io::ErrorKind::IsADirectory;
            let why = "is a directory, which the store has not made; nothing is done to it or to \
                       the database, which is used again when the directory is not there any more";
            return Err(io::Error::new(kind, format!("{} {why}", path.display())));
        }
    }
    Ok(())
}

/// Rename without ever replacing anything.
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(Into::into)
}

pub(crate) fn only_present(paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for path in paths {
        if present(path)? {
            found.push(path.clone());
        }
    }
    Ok(found)
}

/// Whether anything is there of a database and of what belongs to it.
pub(crate) fn anything(main: &Path, contents_too: bool) -> io::Result<bool> {
    let suffixes = whole_set().filter(|suffix| contents_too || *suffix != CONTENTS);
    let all: Vec<_> = suffixes.map(|suffix| beside(main, suffix)).collect();
    Ok(!only_present(&all)?.is_empty())
}

/// The new name of one file of a set: that of the database, then the suffix.
/// The engine finds a log by the name of its database, so a set only opens
/// together if it is renamed together.
fn aside(main: &Path, stamp: i64, suffix: &str) -> PathBuf {
    beside(main, &format!("{SET_ASIDE}{stamp}{suffix}"))
}

/// Of what a name is that `aside` has made: of a database or a snapshot.
fn set_aside_from(name: &str) -> Option<&str> {
    let (main, rest) = name.rsplit_once(SET_ASIDE)?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let known = digits > 0 && whole_set().any(|suffix| suffix == &rest[digits..]);
    known.then_some(main)
}

/// Whether this is the database itself of a set that was moved aside, and not
/// what belongs to it.
pub(crate) fn is_database_aside(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    let stamp = name.and_then(|name| Some(name.rsplit_once(SET_ASIDE)?.1));
    stamp.is_some_and(|stamp| stamp.bytes().all(|digit| digit.is_ascii_digit()))
}

/// Whether the store itself has given this name to something that it moved
/// aside for this layout, in the place where it does that. A path that was read
/// from anywhere is deleted only if this holds. The path is compared as it is
/// written: nothing is looked up, so no link can lead away from there.
pub(crate) fn is_set_aside(layout: &Layout, path: &Path) -> bool {
    is_database_set_aside(layout, path) || is_snapshot_set_aside(layout, path)
}

/// The database or what belongs to it. They are in the store's own directory,
/// which is never a link.
pub(crate) fn is_database_set_aside(layout: &Layout, path: &Path) -> bool {
    let main = layout.main();
    path.parent() == Some(&layout.directory)
        && set_aside_name(path).is_some_and(|from| main.file_name() == Some(from.as_ref()))
}

/// A snapshot. Their directory is looked at before anything in it is deleted.
pub(crate) fn is_snapshot_set_aside(layout: &Layout, path: &Path) -> bool {
    path.parent() == Some(&layout.snapshots())
        && set_aside_name(path).is_some_and(|from| layout.snapshot_named(from).is_some())
}

fn set_aside_name(path: &Path) -> Option<&str> {
    set_aside_from(path.file_name()?.to_str()?)
}

/// What exists of a set that was moved aside.
fn set_aside(main: &Path, stamp: i64) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for suffix in whole_set() {
        let path = aside(main, stamp, suffix);
        if present(&path)? {
            found.push(path);
        }
    }
    Ok(found)
}

/// The name of the set whose move was begun and not finished.
fn begun_move(main: &Path) -> io::Result<Option<i64>> {
    let mut lines = read_record(&beside(main, MOVING))?.into_iter();
    let stamp = lines.find_map(|(name, value)| (name == "stamp").then(|| value.parse().ok())?);
    Ok(stamp.filter(|stamp: &i64| *stamp >= 0))
}

/// Choose the name of a set, and write it down until all of it has moved. If
/// an earlier move was interrupted, its name is used again for the rest.
fn begin_move(main: &Path) -> io::Result<i64> {
    let record = beside(main, MOVING);
    let begun = begun_move(main)?;
    // The database itself may have been gone already, so any file will do that
    // has the name. No other set can have it: it was free when it was chosen.
    if let Some(stamp) = begun
        && !present(main)?
        && !set_aside(main, stamp)?.is_empty()
    {
        let mut free = true;
        for suffix in whole_set().skip(1) {
            let both = present(&beside(main, suffix))? && present(&aside(main, stamp, suffix))?;
            free &= !both;
        }
        if free {
            return Ok(stamp);
        }
    }
    let mut stamp = now_ms();
    while !set_aside(main, stamp)?.is_empty() {
        stamp += 1;
    }
    write_record(&record, &[("stamp", stamp.to_string())])?;
    Ok(stamp)
}

/// Take a database out of its place, and look at it only then: whatever had the
/// name until that moment is what would be lost. `expected` says what it has to
/// be; `None` means that there is no database, only what belonged to one. Anything
/// else gets its name back, and the answer is `None`. Otherwise it is the number
/// under which the rest has to follow.
///
/// If the process is killed in between, the next one does the same
/// (`return_strangers`).
pub(crate) fn take(
    main: &Path,
    expected: Option<Mark>,
    faults: &Faults,
) -> io::Result<Option<i64>> {
    let stamp = begin_move(main)?;
    let taken = move_one(main, stamp, "")?;
    if taken {
        interruption(faults, Fault::RecoveryPanicsBetweenFiles);
    }
    let found = if taken {
        Mark::of(&aside(main, stamp, ""))
    } else {
        None
    };
    if found == expected {
        return Ok(Some(stamp));
    }
    if taken {
        give_back(main, stamp)?;
    }
    forget_move(main)?;
    Ok(None)
}

fn give_back(main: &Path, stamp: i64) -> io::Result<()> {
    give_name_back(&aside(main, stamp, ""), main)?;
    main.parent().map_or(Ok(()), sync_directory)
}

fn give_name_back(taken: &Path, place: &Path) -> io::Result<()> {
    match rename_new(taken, place) {
        // Somebody has put yet another one there, which would have replaced this
        // one if it had not been taken away for a moment.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            tracing::error!(path = %taken.display(), "another file has its name");
            Ok(())
        }
        result => result,
    }
}

/// The process was killed when it had just taken a database out of its place. If
/// that is not the one which was to be replaced, it gets its name back.
pub(crate) fn return_strangers(main: &Path, expected: Option<Mark>) -> io::Result<()> {
    let Some(stamp) = begun_move(main)? else {
        return Ok(());
    };
    let taken = aside(main, stamp, "");
    // The rest follows only when it was the right one.
    let alone = set_aside(main, stamp)? == [taken.clone()];
    if alone && !present(main)? && Mark::of(&taken) != expected {
        give_back(main, stamp)?;
        forget_move(main)?;
    }
    Ok(())
}

/// Whether there was anything to move.
fn move_one(main: &Path, stamp: i64, suffix: &str) -> io::Result<bool> {
    let source = beside(main, suffix);
    let there = present(&source)?;
    if there {
        rename_new(&source, &aside(main, stamp, suffix))?;
    }
    Ok(there)
}

/// Snapshots whose move has begun and was not finished. It may not even have
/// moved the first file.
fn begun_moves(layout: &Layout) -> io::Result<Vec<PathBuf>> {
    let moving = |path: PathBuf| {
        let name = path.file_name()?.to_str()?.strip_suffix(MOVING)?;
        layout.snapshot_named(name)?;
        Some(path.with_file_name(name))
    };
    let all = entries(&layout.snapshots())?;
    Ok(all.into_iter().filter_map(moving).collect())
}

/// Those that were moved aside by a process that was killed before it had said
/// so.
pub(crate) fn interrupted_moves(layout: &Layout) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for path in begun_moves(layout)? {
        if !present(&path)? {
            found.push(path);
        }
    }
    Ok(found)
}

/// Rename a database to `<name>.unreadable-<ms>` and its side files to match.
/// They are never changed or deleted, and nothing is replaced. The main file
/// goes first: if this is interrupted, side files without a database are
/// recognised and follow it the next time, while a database without its log
/// would open and silently miss its last writes.
///
/// The large contents go along if there will be no row any more that names them.
/// A snapshot has such rows, so when one is restored they stay.
///
/// `note` is told the new names while it is still written down that a move is
/// under way. If it is interrupted, the next one is told them again.
pub(crate) fn move_aside(
    main: &Path,
    contents_too: bool,
    faults: &Faults,
    note: impl FnOnce(&[PathBuf]) -> io::Result<()>,
) -> io::Result<()> {
    let stamp = begin_move(main)?;
    if move_one(main, stamp, "")? {
        interruption(faults, Fault::RecoveryPanicsBetweenFiles);
    }
    move_rest(main, stamp, contents_too, faults, note)
}

/// What follows a database that `take` has taken.
fn side_suffixes(contents_too: bool) -> impl Iterator<Item = &'static str> {
    let all = whole_set().skip(1);
    all.filter(move |suffix| contents_too || *suffix != CONTENTS)
}

/// The second half of `move_aside`.
pub(crate) fn move_rest(
    main: &Path,
    stamp: i64,
    contents_too: bool,
    faults: &Faults,
    note: impl FnOnce(&[PathBuf]) -> io::Result<()>,
) -> io::Result<()> {
    for suffix in side_suffixes(contents_too) {
        if move_one(main, stamp, suffix)? {
            interruption(faults, Fault::RecoveryPanicsBetweenFiles);
        }
    }
    if let Some(directory) = main.parent() {
        sync_directory(directory)?;
    }
    note(&set_aside(main, stamp)?)?;
    fs::remove_file(beside(main, MOVING))
}

/// Delete a database that may not be kept and that `take` has taken, and whatever
/// belongs to it. The database itself goes first, for the same reason.
pub(crate) fn delete_taken(
    main: &Path,
    stamp: i64,
    contents_too: bool,
    faults: &Faults,
) -> io::Result<()> {
    let rest = side_suffixes(contents_too).map(|suffix| beside(main, suffix));
    for path in std::iter::once(aside(main, stamp, "")).chain(rest) {
        let there = present(&path)?;
        remove_member(&path)?;
        if let Some(directory) = main.parent() {
            sync_directory(directory)?;
        }
        if there {
            interruption(faults, Fault::RecoveryPanicsBetweenFiles);
        }
    }
    Ok(())
}

/// Move aside the log that lies beside a database and does not belong to it. What the engine
/// has made for that log holds nothing that is not in there, and is deleted.
///
/// Returns where it is now. If there is another log in its place by then, nobody has judged that
/// one, and it stays.
///
/// It is moved twice. Under the first name it is looked at (`is_it`), and only under the second
/// it counts as set aside. `None`: it is not the right one, and has got its old name back.
pub(crate) fn part(
    main: &Path,
    faults: &Faults,
    is_it: impl FnOnce(&Path) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    let (taken, place) = (beside(main, PARTING), beside(main, LOG));
    rename_new(&place, &taken)?;
    faults.replace(Fault::LogWhileParting, &place)?;
    interruption(faults, Fault::PartingPanics);
    if !is_it(&taken)? {
        return_log(main)?;
        return Ok(None);
    }
    let log = free_name(main, now_ms())?;
    rename_new(&taken, &log)?;
    for suffix in SIDE_FILES.into_iter().filter(|suffix| *suffix != LOG) {
        remove_member(&beside(main, suffix))?;
    }
    main.parent().map_or(Ok(()), sync_directory)?;
    Ok(Some(log))
}

/// Give a log its name back that was taken away and that nobody has looked at since. Only while
/// nobody has the database open. If another log has the name by now, this one is set aside.
pub(crate) fn return_log(main: &Path) -> io::Result<()> {
    let (taken, place) = (beside(main, PARTING), beside(main, LOG));
    if !present(&taken)? {
        return Ok(());
    }
    match rename_new(&taken, &place) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let log = free_name(main, now_ms())?;
            rename_new(&taken, &log)?;
            tracing::error!(path = %log.display(), "another log has the name of this one");
        }
        returned => returned?,
    }
    main.parent().map_or(Ok(()), sync_directory)
}

/// What a log is called that is set aside now.
fn free_name(main: &Path, now: i64) -> io::Result<PathBuf> {
    let name = |stamp: i64| beside(main, &format!("{FOREIGN}{stamp}{LOG}"));
    let mut stamp = now;
    while present(&name(stamp))? {
        stamp += 1;
    }
    Ok(name(stamp))
}

/// What an earlier version of `part` has moved as well, and when.
fn parted(layout: &Layout) -> io::Result<Vec<(PathBuf, i64)>> {
    let main = beside(&layout.main(), FOREIGN);
    let known = |path: &Path| {
        let rest = path.to_str()?.strip_prefix(main.to_str()?)?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (stamp, suffix) = rest.split_at(digits);
        SIDE_FILES.contains(&suffix).then_some(stamp)?.parse().ok()
    };
    let found = entries(&layout.directory)?.into_iter();
    let mut found: Vec<_> = found
        .filter_map(|path| known(&path).map(|stamp| (path, stamp)))
        .collect();
    found.sort();
    Ok(found)
}

/// The logs that `part` has moved, now or earlier, and that are still there.
pub(crate) fn foreign_logs(layout: &Layout) -> io::Result<Vec<SetAsideLog>> {
    let logs = parted(layout)?.into_iter().filter(|(path, _)| {
        let name = path.as_os_str().as_encoded_bytes();
        name.ends_with(LOG.as_bytes())
    });
    Ok(logs
        .map(|(path, stamp)| SetAsideLog {
            path,
            until_ms: stamp.saturating_add(KEPT_ASIDE_MS),
        })
        .collect())
}

/// Delete every log that was set aside, with the database or the contents that somebody has
/// chosen to delete.
pub(crate) fn delete_foreign_logs(layout: &Layout) -> io::Result<()> {
    let found = parted(layout)?;
    for (path, _) in &found {
        remove_member(path)?;
        tracing::warn!(path = %path.display(), "what was set aside is deleted with its database");
    }
    if found.is_empty() {
        return Ok(());
    }
    sync_directory(&layout.directory)
}

/// The clock of the computer, as long as one process runs. If it was behind and is corrected, the
/// process finds that out: how long the computer has been on is counted without this clock.
#[derive(Debug, Default)]
pub(crate) struct Clock {
    /// When the computer was started, as the clock had it at the last look that was finished.
    started_ms: i64,
    /// The same at the last look of all.
    looked_ms: i64,
    /// The logs that were there at the first look. Their names are not from this process, and
    /// nobody knows by which clock they are.
    earlier: Option<Vec<PathBuf>>,
}

/// For how long the computer has been on, also asleep.
pub(crate) fn up_ms() -> i64 {
    let up = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    up.tv_sec * 1000 + up.tv_nsec / 1_000_000
}

impl Clock {
    /// As if it had been behind at the last look.
    pub(crate) fn was_behind(&mut self, by: Duration) {
        let by = i64::try_from(by.as_millis()).unwrap_or_default();
        (self.started_ms, self.looked_ms) = (self.started_ms - by, self.looked_ms - by);
    }

    /// Whether the clock is another one than at the last look. One that could not be finished is
    /// not made again for that: each makes the names later that the one before has given.
    pub(crate) fn is_corrected(&self, now: i64, up: i64) -> bool {
        let moved = now.saturating_sub(up).saturating_sub(self.looked_ms);
        self.earlier.is_some() && moved.saturating_abs() >= CORRECTED_MS
    }

    /// If the clock was behind until now, the logs that this process has set aside have names
    /// that are too old by as much. Give them the right ones, and say whether there were any.
    ///
    /// Not those from before. A computer may be that much behind at every start, and then each
    /// of them would make such a log younger, so that it is never deleted.
    pub(crate) fn correct(&mut self, layout: &Layout, now: i64, up: i64) -> io::Result<bool> {
        let started = now.saturating_sub(up);
        self.looked_ms = started;
        let logs = parted(layout)?;
        let behind = started.saturating_sub(self.started_ms);
        let Some(earlier) = &self.earlier else {
            self.earlier = Some(logs.into_iter().map(|(path, _)| path).collect());
            self.started_ms = started;
            return Ok(false);
        };
        if behind.saturating_abs() < CORRECTED_MS {
            return Ok(false);
        }
        let mut changed = false;
        if behind > 0 {
            let is_log = |path: &Path| {
                path.as_os_str()
                    .as_encoded_bytes()
                    .ends_with(LOG.as_bytes())
            };
            let own = |path: &Path| is_log(path) && !earlier.iter().any(|known| known == path);
            for (path, since) in logs.iter().filter(|(path, _)| own(path)) {
                let name = free_name(&layout.main(), since.saturating_add(behind))?;
                rename_new(path, &name)?;
                changed = true;
                tracing::warn!(
                    path = %name.display(),
                    "the clock was behind when this log was set aside, and now it has the right time"
                );
            }
        }
        // If it did not work, the next look tries again. A log that has its new name already
        // gets a later one then, and stays for longer.
        self.started_ms = started;
        Ok(changed)
    }
}

/// Delete the logs whose time is over. Say whether anything was changed, and when the time of
/// the next one is over.
///
/// Only the clock of the computer says how long a log has been there, and that may have been
/// wrong then or be wrong now: without a battery it begins far in the past, until the network
/// corrects it. So a log that seems to come from the future, or to be older than
/// [`BELIEVED_MS`], is not deleted. Its time begins again. So it does if its last change is
/// younger than the time in its name: nobody writes into it any more, so that time is wrong.
///
/// `settled`: the clock has had time to be corrected since the computer may have been started.
/// Before that, a log from the future says that the clock is not right yet, and is left alone.
/// Otherwise the seven days would begin again at every start, and never be over.
pub(crate) fn expire_foreign_logs(
    layout: &Layout,
    now: i64,
    settled: bool,
) -> io::Result<(bool, Option<i64>)> {
    let logs = foreign_logs(layout)?;
    let mut changed = false;
    for (path, since) in parted(layout)? {
        let age = now.saturating_sub(since);
        let is_log = logs.iter().any(|log| log.path == path);
        let written = modified_ms(&path).filter(|written| *written <= now);
        let wrong = written.is_some_and(|written| written > since);
        if is_log && !wrong && ((0..KEPT_ASIDE_MS).contains(&age) || (age < 0 && !settled)) {
            continue;
        }
        changed = true;
        if is_log && (wrong || !(0..=BELIEVED_MS).contains(&age)) {
            let name = free_name(&layout.main(), now)?;
            rename_new(&path, &name)?;
            tracing::warn!(
                path = %name.display(),
                "the clock has changed, so the time of a log that was set aside begins again"
            );
        } else {
            remove_member(&path)?;
            tracing::info!(path = %path.display(), "a log that was set aside is deleted");
        }
    }
    let left = foreign_logs(layout)?.into_iter().map(|log| log.until_ms);
    Ok((changed, left.min()))
}

/// What a move that was not finished has moved. Its name was free when it was
/// chosen, so nothing else has it.
pub(crate) fn half_moved(main: &Path) -> io::Result<Vec<PathBuf>> {
    begun_move(main)?.map_or(Ok(Vec::new()), |stamp| set_aside(main, stamp))
}

/// Where a process may be killed between two files.
fn interruption(faults: &Faults, fault: Fault) {
    assert!(!faults.strikes(fault), "injected fault: {fault:?}");
}

/// Delete a file that may be missing.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    may_be_missing(fs::remove_file(path))
}

/// Delete one member of a set. The large contents are a directory with files, the only one
/// that the store makes beside a database; links in it are not followed. Any other directory
/// is somebody else's and stays.
pub(crate) fn remove_member(path: &Path) -> io::Result<()> {
    let contents = path
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(CONTENTS.as_bytes());
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && contents => may_be_missing(fs::remove_dir_all(path)),
        Ok(meta) if meta.is_dir() => {
            tracing::error!(path = %path.display(), "a directory that is not the store's stays");
            Ok(())
        }
        Ok(_) => remove(path),
        Err(error) => may_be_missing(Err(error)),
    }
}

fn may_be_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// What was moved aside in one of the two directories where that is done, now or
/// earlier: databases and their side files, or snapshots.
pub(crate) fn set_aside_in(layout: &Layout, directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = entries(directory)?;
    found.retain(|path| is_set_aside(layout, path));
    Ok(found)
}

/// A move that was not finished will not be: there is a database again. What
/// comes later must not get the name of that set.
pub(crate) fn forget_move(main: &Path) -> io::Result<()> {
    remove(&beside(main, MOVING))
}

/// The same for the snapshots.
pub(crate) fn forget_moves(layout: &Layout) -> io::Result<()> {
    for path in begun_moves(layout)? {
        forget_move(&path)?;
    }
    Ok(())
}

/// An advisory lock on a file, let go when dropped.
#[derive(Debug)]
pub(crate) struct Lock(File);

impl Lock {
    pub(crate) fn exclusive(path: &Path) -> io::Result<Option<Self>> {
        let file = private_file(path, Create::IfMissing)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Try for a limited time, and stop early when `cancelled`.
    pub(crate) fn exclusive_within(
        path: &Path,
        limit: Duration,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Option<Self>> {
        Self::within(path, limit, cancelled, File::try_lock)
    }

    /// The same, together with others.
    pub(crate) fn shared_within(
        path: &Path,
        limit: Duration,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Option<Self>> {
        Self::within(path, limit, cancelled, File::try_lock_shared)
    }

    /// The pauses are short and uneven, so that a process that takes the lock
    /// again and again cannot win every time.
    fn within(
        path: &Path,
        limit: Duration,
        cancelled: impl Fn() -> bool,
        attempt: fn(&File) -> Result<(), TryLockError>,
    ) -> io::Result<Option<Self>> {
        let started = Instant::now();
        let file = private_file(path, Create::IfMissing)?;
        let mut spread = u64::from(std::process::id()) | 1;
        loop {
            match attempt(&file) {
                Ok(()) => return Ok(Some(Self(file))),
                Err(TryLockError::Error(error)) => return Err(error),
                Err(TryLockError::WouldBlock) => {}
            }
            if started.elapsed() >= limit || cancelled() {
                return Ok(None);
            }
            // A xorshift generator; the numbers only have to differ.
            spread ^= spread << 13;
            spread ^= spread >> 7;
            spread ^= spread << 17;
            std::thread::sleep(Duration::from_micros(200 + spread % 1000));
        }
    }

    /// A note in the lock's file. It outlives the process, but need not outlive
    /// the computer: after a restart the log is read from the start anyway.
    pub(crate) fn note(&self, set: bool) -> io::Result<()> {
        self.0.write_all_at(&[u8::from(set)], 0)
    }

    pub(crate) fn noted(&self) -> io::Result<bool> {
        let mut byte = [0];
        Ok(self.0.read_at(&mut byte, 0)? == 1 && byte[0] != 0)
    }

    /// Write down who has it, for whoever finds it taken.
    pub(crate) fn sign(&self) -> io::Result<()> {
        self.0.set_len(0)?;
        self.0
            .write_all_at(std::process::id().to_string().as_bytes(), 0)
    }

    /// Whether this is still the file with that name. If it was deleted or
    /// replaced, somebody else may have a lock on the new one.
    pub(crate) fn is_at(&self, path: &Path) -> bool {
        match (self.0.metadata(), fs::symlink_metadata(path)) {
            (Ok(own), Ok(there)) => (own.dev(), own.ino()) == (there.dev(), there.ino()),
            _ => false,
        }
    }

    /// Hold it together with others. Called on an exclusive lock this turns it
    /// into a shared one; the caller holds the gate, so nobody slips between.
    pub(crate) fn shared(path: &Path) -> io::Result<Option<Self>> {
        Self(private_file(path, Create::IfMissing)?).into_shared()
    }

    pub(crate) fn into_shared(self) -> io::Result<Option<Self>> {
        match self.0.try_lock_shared() {
            Ok(()) => Ok(Some(self)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // A child that is just being spawned may hold a copy of the descriptor
        // for a moment, so closing it is not enough.
        let _ = self.0.unlock();
    }
}

/// The note in a lock's file, whoever has the lock.
pub(crate) fn noted(path: &Path) -> io::Result<bool> {
    Lock(private_file(path, Create::IfMissing)?).noted()
}

/// Write a small record so that readers see the old one or the new one.
pub(crate) fn write_record(path: &Path, lines: &[(&str, String)]) -> io::Result<()> {
    place_record(path, lines, |draft| fs::rename(draft, path))
}

/// Write a record that nobody has written yet. Whoever is first decides.
pub(crate) fn write_first_record(path: &Path, lines: &[(&str, String)]) -> io::Result<()> {
    match place_record(path, lines, |draft| rename_new(draft, path)) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

/// Write a record under a name that nobody else has, also no other thread of
/// this process, and then give it its own.
fn place_record(
    path: &Path,
    lines: &[(&str, String)],
    place: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let draft = beside(path, &format!(".{}-{number}.tmp", std::process::id()));
    // Left by a process that was killed and had the same number.
    remove(&draft)?;
    let placed = write_lines(&draft, lines).and_then(|()| place(&draft));
    if placed.is_err() {
        // The first error is the one that says what is wrong.
        let _ = remove(&draft);
    }
    placed?;
    path.parent().map_or(Ok(()), sync_directory)
}

fn write_lines(path: &Path, lines: &[(&str, String)]) -> io::Result<()> {
    let mut file = private_file(path, Create::New)?;
    for (name, value) in lines {
        writeln!(file, "{name}={}", value.replace('\n', " "))?;
    }
    file.sync_all()
}

/// The value of a line that appears once. `None` as well if it is not what such a
/// line has.
pub(crate) fn read_line<T: FromStr>(path: &Path, name: &str) -> io::Result<Option<T>> {
    let mut lines = read_record(path)?.into_iter();
    let line = lines.find(|(found, _)| found == name);
    Ok(line.and_then(|(_, value)| value.parse().ok()))
}

/// A record that is not there is an empty one, and what cannot be understood is
/// left out. Any other error may pass, and nobody may take it for either.
pub(crate) fn read_record(path: &Path) -> io::Result<Vec<(String, String)>> {
    let text = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            let detail = format!("{} cannot be read: {error}", path.display());
            return Err(io::Error::new(error.kind(), detail));
        }
        Ok(text) => text,
    };
    Ok(lines_of(&text))
}

/// The same for a record that is written in its place, and read as it is written: as a file of
/// this user, and not through a link.
pub(crate) fn read_private_record(path: &Path) -> io::Result<Vec<(String, String)>> {
    let mut text = Vec::new();
    match private_file(path, Create::Never) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        file => drop(file?.read_to_end(&mut text)?),
    }
    Ok(lines_of(&text))
}

fn lines_of(text: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(text)
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

impl From<io::Error> for EngineError {
    fn from(error: io::Error) -> Self {
        Self::Files(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// The seven days are counted by the clock of the computer. If that was behind when a log was
    /// set aside, or jumps ahead, the log has not been there for as long as it seems: the seven
    /// days begin again, and none is deleted before they are over.
    #[test]
    fn a_clock_that_jumps_deletes_no_log() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const NOW: i64 = 20_000 * DAY;
        for (since, deleted) in [
            (NOW - 7 * DAY + 1, false),
            (NOW - 7 * DAY, true),
            (NOW - 30 * DAY, true),
            // The clock has jumped ahead, or it was at its beginning then.
            (NOW - 30 * DAY - 1, false),
            (NOW - 400 * DAY, false),
            (5 * DAY, false),
            // It was ahead then.
            (NOW + 1, false),
            (NOW + 400 * DAY, false),
        ] {
            let root = tempfile::tempdir()?;
            let layout = Layout {
                directory: root.path().to_owned(),
                only: Some("alpha"),
                copies: store_logic::recovery::Copies::Snapshots,
                with_contents: false,
            };
            let log = beside(&layout.main(), &format!("{FOREIGN}{since}{LOG}"));
            fs::write(&log, "a log")?;
            let (_, next) = expire_foreign_logs(&layout, NOW, true)?;
            let left = foreign_logs(&layout)?;
            assert_eq!(left.is_empty(), deleted, "{since}");
            let Some(left) = left.first() else {
                continue;
            };
            assert_eq!(fs::read(&left.path)?, b"a log", "{since}");
            assert!(
                (NOW..=NOW + 7 * DAY).contains(&left.until_ms),
                "{since}: until {}",
                left.until_ms
            );
            assert_eq!(next, Some(left.until_ms), "{since}");
            // By then it goes, and not a moment before.
            expire_foreign_logs(&layout, left.until_ms - 1, true)?;
            assert_eq!(foreign_logs(&layout)?.len(), 1, "{since}");
            assert_eq!(
                expire_foreign_logs(&layout, left.until_ms, true)?,
                (true, None)
            );
            assert_eq!(foreign_logs(&layout)?, [], "{since}");
        }
        Ok(())
    }

    /// A computer whose clock begins in the past at every start, and is right a minute later.
    /// A log that it has set aside stays for seven days, however long the computer was off and
    /// whenever the log was set aside, and then it goes.
    #[test]
    fn a_clock_that_begins_in_the_past_keeps_to_the_seven_days() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const NOW: i64 = 20_000 * DAY;
        // So late is the clock at a start, and was it when the log was set aside.
        for late in [NOW, 400 * DAY, 20 * DAY, 10 * DAY, 2 * DAY] {
            for wrong_then in [false, true] {
                let case = format!("{} days late, then {wrong_then}", late / DAY);
                let (root, layout) = one_directory()?;
                let set_aside = if wrong_then { NOW - late } else { NOW };
                let log = beside(&layout.main(), &format!("{FOREIGN}{set_aside}{LOG}"));
                // The last change was written a moment before, with the right clock.
                fs::write(&log, "a log")?;
                date(&log, NOW - 1)?;
                // Started every day, a little later each time.
                for day in 0..7 {
                    let now = NOW + day * (DAY + 1) + 1;
                    let mut clock = Clock::default();
                    for (now, up, settled) in [(now - late, 1, false), (now + 60_000, 60_001, true)]
                    {
                        clock.correct(&layout, now, up)?;
                        expire_foreign_logs(&layout, now, settled)?;
                        assert_eq!(foreign_logs(&layout)?.len(), 1, "{case}: day {day}");
                    }
                }
                // It was set aside on the first day, and the clock was right a minute later.
                let until = foreign_logs(&layout)?[0].until_ms;
                assert!((until - NOW - 7 * DAY) < DAY / 2, "{case}: {until}");
                let end = NOW + 7 * DAY + DAY / 2;
                expire_foreign_logs(&layout, end - late, false)?;
                expire_foreign_logs(&layout, end, true)?;
                assert_eq!(foreign_logs(&layout)?, [], "{case}");
                drop(root);
            }
        }
        Ok(())
    }

    /// The clock is behind, is later than the last change of a log, and is corrected while the
    /// process runs that has given the log its name. The log stays for seven days all the same.
    /// So does one that came by its name earlier and by the right clock, if this process has
    /// given it another one because its own clock was behind for so long.
    #[test]
    fn a_clock_that_is_corrected_takes_no_days_from_a_log() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const HOUR: i64 = DAY / 24;
        const NOW: i64 = 20_000 * DAY;
        for late in [2, 3, 6, 7, 10, 20, 29, 31, 400].map(|days| days * DAY) {
            for earlier in [false, true] {
                let case = format!("{} days late, set aside earlier: {earlier}", late / DAY);
                let (_root, layout) = one_directory()?;
                let named = |at: i64| beside(&layout.main(), &format!("{FOREIGN}{at}{LOG}"));
                // The computer starts at this moment, and its clock is right two hours later.
                let mut clock = Clock::default();
                let mut look = |after: i64, late: i64| {
                    let now = NOW + after - late;
                    clock.correct(&layout, now, after)?;
                    expire_foreign_logs(&layout, now, after > HOUR)?;
                    foreign_logs(&layout)
                };
                let set_aside = if earlier { NOW - DAY } else { NOW + HOUR };
                let put = |at: i64| -> io::Result<()> {
                    fs::write(named(at), "a log")?;
                    date(&named(at), NOW - 500 * DAY)
                };
                if earlier {
                    put(set_aside)?;
                }
                look(1, late)?;
                if !earlier {
                    put(set_aside - late)?;
                }
                look(HOUR + 1, late)?;
                look(2 * HOUR, 0)?;
                for day in 1..6 {
                    assert_eq!(look(day * DAY, 0)?.len(), 1, "{case}: after {day} days");
                }
                let until = foreign_logs(&layout)?[0].until_ms;
                if !earlier {
                    assert_eq!(until, set_aside + 7 * DAY, "{case}");
                }
                assert!(until <= NOW + 2 * HOUR + 7 * DAY, "{case}: {until}");
                assert_eq!(look(until - 1 - NOW, 0)?.len(), 1, "{case}: too early");
                assert_eq!(look(until - NOW, 0)?, [], "{case}: too late");
            }
        }
        Ok(())
    }

    /// The same left over for a clock that is right and then jumps ahead, say because somebody
    /// sets it wrong. A log that this process has set aside keeps its days. One from before seems
    /// to be older by as much: it goes early, or its days begin again if it seems too old.
    #[test]
    fn known_left_over_a_clock_that_is_ahead_takes_days_from_an_earlier_log() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const NOW: i64 = 20_000 * DAY;
        for (earlier, ahead, left) in [
            (false, 10 * DAY, Some(6 * DAY)),
            (true, 3 * DAY, Some(3 * DAY)),
            (true, 10 * DAY, None),
            (true, 30 * DAY, Some(7 * DAY)),
        ] {
            let (_root, layout) = one_directory()?;
            let log = beside(&layout.main(), &format!("{FOREIGN}{NOW}{LOG}"));
            let mut clock = Clock::default();
            if !earlier {
                clock.correct(&layout, NOW, 1)?;
            }
            fs::write(&log, "a log")?;
            date(&log, NOW - DAY)?;
            // A day later, before and after the jump.
            for now in [NOW + DAY, NOW + DAY + ahead] {
                clock.correct(&layout, now, DAY + 1)?;
                expire_foreign_logs(&layout, now, true)?;
            }
            let end = NOW + DAY + ahead;
            let found = foreign_logs(&layout)?.first().map(|log| log.until_ms - end);
            assert_eq!(
                found,
                left,
                "{} days ahead, earlier: {earlier}",
                ahead / DAY
            );
        }
        Ok(())
    }

    /// The rule that is left. Nobody sees it if the clock is corrected while the store does not
    /// run, and then a log loses as many days as the clock was behind, unless it seems to be older
    /// than thirty. A correction of less than a minute is not made good.
    #[test]
    fn known_left_over_a_correction_that_nobody_sees_takes_days_from_a_log() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const NOW: i64 = 20_000 * DAY;
        for (late, seen, left) in [
            (3 * DAY, false, Some(4 * DAY)),
            (10 * DAY, false, None),
            (30 * DAY, false, None),
            (30 * DAY + 1, false, Some(7 * DAY)),
            (59_999, true, Some(7 * DAY - 59_999)),
            (60_000, true, Some(7 * DAY)),
        ] {
            let (_root, layout) = one_directory()?;
            let mut clock = Clock::default();
            clock.correct(&layout, NOW - late, 1000)?;
            let log = beside(&layout.main(), &format!("{FOREIGN}{}{LOG}", NOW - late));
            fs::write(&log, "a log")?;
            date(&log, NOW - 500 * DAY)?;
            if !seen {
                clock = Clock::default();
            }
            clock.correct(&layout, NOW, 1000)?;
            expire_foreign_logs(&layout, NOW, true)?;
            let found = foreign_logs(&layout)?.first().map(|log| log.until_ms - NOW);
            assert_eq!(found, left, "{late} ms late, seen: {seen}");
        }
        Ok(())
    }

    /// The writer asks that at every tick. A look that cannot be finished is not made again at
    /// each of them, and a later one still makes the correction good.
    #[test]
    fn a_correction_is_noticed_once() -> io::Result<()> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        const NOW: i64 = 20_000 * DAY;
        let (root, layout) = one_directory()?;
        let mut clock = Clock::default();
        assert!(!clock.is_corrected(NOW, 1), "nobody has looked yet");
        clock.correct(&layout, NOW, 1)?;
        let log = beside(&layout.main(), &format!("{FOREIGN}{NOW}{LOG}"));
        fs::write(&log, "a log")?;
        assert!(!clock.is_corrected(NOW + 1000 + CORRECTED_MS - 1, 1001));
        for moved in [CORRECTED_MS, -CORRECTED_MS, DAY] {
            assert!(clock.is_corrected(NOW + 1000 + moved, 1001), "{moved}");
        }
        let away = root.path().with_extension("away");
        fs::rename(root.path(), &away)?;
        fs::write(root.path(), "no directory")?;
        assert!(clock.correct(&layout, NOW + DAY, 1).is_err());
        fs::remove_file(root.path())?;
        fs::rename(&away, root.path())?;
        assert!(!clock.is_corrected(NOW + DAY, 1), "not at every tick");
        assert!(clock.correct(&layout, NOW + DAY, 1)?);
        let kept = foreign_logs(&layout)?;
        assert_eq!(kept[0].until_ms, NOW + DAY + KEPT_ASIDE_MS);
        Ok(())
    }

    /// A log is taken away, turns out to be the right one, and yet another log has its name by
    /// then. That one stays, because nobody has judged it, and the first is set aside and not
    /// lost. The same at the next start, if the process was killed in between.
    #[test]
    fn a_log_whose_name_is_taken_meanwhile_is_set_aside() -> io::Result<()> {
        for killed in [false, true] {
            let (_root, layout) = one_directory()?;
            let main = layout.main();
            let (log, taken) = (beside(&main, LOG), beside(&main, PARTING));
            fs::write(&log, "the right one")?;
            if killed {
                fs::rename(&log, &taken)?;
                fs::write(&log, "another one")?;
                return_log(&main)?;
            } else {
                let found = part(&main, &Faults::default(), |_| {
                    fs::write(&log, "another one").map(|()| false)
                })?;
                assert_eq!(found, None, "nobody is told that it was set aside for good");
            }
            assert_eq!(fs::read_to_string(&log)?, "another one", "{killed}");
            assert!(!taken.exists(), "{killed}");
            let kept = foreign_logs(&layout)?;
            assert_eq!(kept.len(), 1, "{killed}: {kept:?}");
            assert_eq!(fs::read_to_string(&kept[0].path)?, "the right one");
        }
        Ok(())
    }

    /// When a file was written last, by some clock.
    fn date(path: &Path, at_ms: i64) -> io::Result<()> {
        let since = Duration::from_millis(u64::try_from(at_ms).map_err(io::Error::other)?);
        let file = File::options().write(true).open(path)?;
        file.set_modified(std::time::UNIX_EPOCH + since)
    }

    fn one_directory() -> io::Result<(tempfile::TempDir, Layout)> {
        let root = tempfile::tempdir()?;
        let layout = Layout {
            directory: root.path().to_owned(),
            only: Some("alpha"),
            copies: store_logic::recovery::Copies::Snapshots,
            with_contents: false,
        };
        Ok((root, layout))
    }

    #[test]
    fn unsafe_files_and_directories_are_refused() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let real = root.path().join("real");
        drop(private_file(&real, Create::New)?);
        let link = root.path().join("link");
        symlink(&real, &link)?;
        assert!(private_file(&link, Create::Never).is_err());
        let hard = root.path().join("hard");
        fs::hard_link(&real, &hard)?;
        assert!(private_file(&real, Create::Never).is_err());
        fs::remove_file(&hard)?;
        fs::set_permissions(&real, fs::Permissions::from_mode(0o666))?;
        drop(private_file(&real, Create::Never)?);
        assert_eq!(fs::metadata(&real)?.mode() & 0o777, 0o600);
        let directory = root.path().join("directory");
        private_directory(&directory)?;
        assert_eq!(fs::metadata(&directory)?.mode() & 0o777, 0o700);
        let linked = root.path().join("linked");
        symlink(&directory, &linked)?;
        assert!(private_directory(&linked).is_err());
        assert!(private_file(&directory, Create::Never).is_err());
        Ok(())
    }

    /// Also where the file system gives it the number of the one before. And what
    /// is written into a file, or its name, does not make another one of it.
    #[test]
    fn a_new_file_is_another_one() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("a.db");
        let pause = || std::thread::sleep(Duration::from_millis(20));
        fs::write(&path, "one")?;
        let first = Identity::of(&path)?;
        pause();
        fs::write(&path, "another length")?;
        fs::rename(&path, root.path().join("b.db"))?;
        fs::rename(root.path().join("b.db"), &path)?;
        assert_eq!(Identity::of(&path)?, first);
        fs::remove_file(&path)?;
        fs::write(&path, "one")?;
        assert_ne!(Identity::of(&path)?, first);
        let mark = Mark::of(&path).expect("there");
        assert_eq!(mark.to_string().parse(), Ok(mark));
        Ok(())
    }

    /// Another database is copied over the file, which keeps its number, and is as
    /// long as the one before. Then the time of the last write is set back, as some
    /// tools that copy do. Only the time of the last change tells.
    #[test]
    fn a_file_that_was_written_over_in_secret_is_noticed() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("a.db");
        fs::write(&path, "one")?;
        let written = fs::metadata(&path)?.modified()?;
        let before = Sight::of(&path)?.expect("there");
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&path, "two")?;
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(written)?;
        let after = Sight::of(&path)?.expect("there");
        assert_eq!(after.mark, before.mark, "nothing else tells");
        assert_ne!(after, before);
        Ok(())
    }

    fn moved(main: &Path) -> io::Result<Vec<PathBuf>> {
        let mut told = Vec::new();
        move_aside(main, true, &Faults::default(), |moved| {
            told.extend_from_slice(moved);
            Ok(())
        })?;
        Ok(told)
    }

    #[test]
    fn moving_aside_keeps_every_byte_and_replaces_nothing() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        fs::write(&main, "main")?;
        fs::write(beside(&main, "-wal"), "log")?;
        let moved = moved(&main)?;
        assert_eq!(moved.len(), 2);
        assert_eq!(fs::read_to_string(&moved[0])?, "main");
        assert_eq!(fs::read_to_string(&moved[1])?, "log");
        assert!(!present(&main)? && !present(&beside(&main, "-wal"))?);
        assert_eq!(
            moved[1],
            beside(&moved[0], "-wal"),
            "the engine looks there"
        );
        assert!(!present(&beside(&main, MOVING))?);
        fs::write(&main, "next")?;
        assert!(rename_new(&main, &moved[0]).is_err());
        assert_eq!(fs::read_to_string(&moved[0])?, "main");
        Ok(())
    }

    /// Whatever has one of the names already, the whole set takes another.
    #[test]
    fn a_taken_name_is_not_used_for_any_file_of_a_set() -> io::Result<()> {
        for taken in ["", "-wal", "-tshm"] {
            let root = tempfile::tempdir()?;
            let main = root.path().join("a.db");
            fs::write(&main, "main")?;
            fs::write(beside(&main, "-wal"), "log")?;
            // Every name of the next two seconds.
            let now = now_ms();
            for stamp in now..now + 2000 {
                fs::write(aside(&main, stamp, taken), "older")?;
            }
            let moved = moved(&main)?;
            assert_eq!(moved.len(), 2, "{taken}: {moved:?}");
            assert_eq!(fs::read_to_string(&moved[0])?, "main");
            assert_eq!(fs::read_to_string(beside(&moved[0], "-wal"))?, "log");
            for stamp in now..now + 2000 {
                assert_eq!(fs::read_to_string(aside(&main, stamp, taken))?, "older");
            }
        }
        Ok(())
    }

    /// The process may die between any two renames. The next one finishes the
    /// move under the same name.
    #[test]
    fn an_interrupted_move_is_finished_under_the_same_name() -> io::Result<()> {
        for done in 0..=4 {
            let root = tempfile::tempdir()?;
            let main = root.path().join("a.db");
            for suffix in ["", "-wal", "-shm", "-tshm"] {
                fs::write(beside(&main, suffix), format!("old{suffix}"))?;
            }
            // An earlier set without a log must not be given this one's.
            fs::write(aside(&main, 7, ""), "earlier")?;
            let stamp = begin_move(&main)?;
            for suffix in ["", "-wal", "-shm", "-tshm"].into_iter().take(done) {
                move_one(&main, stamp, suffix)?;
            }
            let moved = moved(&main)?;
            assert_eq!(moved.len(), 4, "after {done}: {moved:?}");
            for (path, suffix) in moved.iter().zip(["", "-wal", "-shm", "-tshm"]) {
                assert_eq!(*path, beside(&moved[0], suffix));
                assert_eq!(fs::read_to_string(path)?, format!("old{suffix}"));
            }
            assert_eq!(set_aside(&main, 7)?.len(), 1);
            assert!(!present(&beside(&main, MOVING))?);
        }
        Ok(())
    }

    /// Everything has moved, but whoever wanted to know the names is gone.
    #[test]
    fn the_names_are_told_until_they_were_heard() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        fs::write(&main, "main")?;
        fs::write(beside(&main, "-wal"), "log")?;
        let mut first = Vec::new();
        let unheard = move_aside(&main, true, &Faults::default(), |moved| {
            first.extend_from_slice(moved);
            Err(io::Error::other("killed"))
        });
        assert!(unheard.is_err() && !present(&main)?);
        assert_eq!((moved(&main)?, moved(&main)?), (first, Vec::new()));
        Ok(())
    }

    /// Whatever has a name that the store gives, where the store gives it, and
    /// nothing else.
    #[test]
    fn the_store_knows_what_it_has_set_aside() {
        let layout = |only| Layout {
            directory: "/data/store".into(),
            only,
            copies: Copies::Never,
            with_contents: true,
        };
        for only in [None, Some("alpha")] {
            let layout = layout(only);
            let main = layout.main();
            let snapshot = layout.snapshots().join(format!(
                "{}0000000000005-before-turso-0.7.0.db",
                layout.snapshot_prefix()
            ));
            for path in [&main, &snapshot] {
                for suffix in whole_set() {
                    assert!(is_set_aside(&layout, &aside(path, 5, suffix)));
                }
                for wrong in [
                    "",
                    "-wal",
                    ".moving",
                    ".unreadable-",
                    ".unreadable--5",
                    ".unreadable-x",
                    ".unreadable-5.txt",
                    ".unreadable-5-walk",
                    ".unreadable-5/inside",
                    ".unreadable-5/..",
                    ".old.unreadable-5",
                ] {
                    let path = beside(path, wrong);
                    assert!(!is_set_aside(&layout, &path), "{}", path.display());
                }
            }
            for (from, to) in [
                (&main, layout.snapshots()),
                (&snapshot, "/data/store".into()),
            ] {
                let name = aside(from, 5, "");
                let elsewhere = to.join(name.file_name().expect("a name"));
                assert!(!is_set_aside(&layout, &elsewhere));
            }
            for path in [
                "/data/store/.unreadable-5",
                "/data/store/she3list.beta.db.unreadable-5",
                "/data/store/snapshots/../she3list.alpha.db.unreadable-5",
                "/data/other/she3list.alpha.db.unreadable-5",
                "she3list.alpha.db.unreadable-5",
                "",
                "/",
            ] {
                assert!(!is_set_aside(&layout, path.as_ref()), "{path}");
            }
        }
    }

    /// Only the directory of the large contents is the store's. Any other one stays, with what
    /// is in it, and of a link only the link goes.
    #[test]
    fn only_its_own_directory_is_removed() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir(&elsewhere)?;
        fs::write(elsewhere.join("letter"), "a letter")?;
        for suffix in whole_set() {
            let place = beside(&main, suffix);
            fs::create_dir(&place)?;
            fs::write(place.join("letter"), "a letter")?;
            remove_member(&place)?;
            let stays = suffix != CONTENTS;
            assert_eq!(present(&place.join("letter"))?, stays, "{suffix}");
            assert_eq!(present(&place)?, stays, "{suffix}");
            let link = beside(&root.path().join("b.db"), suffix);
            symlink(&elsewhere, &link)?;
            remove_member(&link)?;
            assert!(!present(&link)?, "{suffix}");
        }
        assert_eq!(fs::read_to_string(elsewhere.join("letter"))?, "a letter");
        Ok(())
    }

    /// The name of a finished move is not given to files that came later.
    #[test]
    fn a_later_log_does_not_join_an_earlier_set() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        fs::write(&main, "first")?;
        let first = moved(&main)?;
        fs::write(beside(&main, "-wal"), "of another database")?;
        let second = moved(&main)?;
        assert_eq!((first.len(), second.len()), (1, 1));
        assert!(!present(&beside(&first[0], "-wal"))?);
        Ok(())
    }

    #[test]
    fn locks_exclude_and_are_released() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("lock");
        let first = Lock::exclusive(&path)?.expect("free");
        assert!(Lock::exclusive(&path)?.is_none() && Lock::shared(&path)?.is_none());
        let first = first.into_shared()?.expect("own lock");
        let second = Lock::shared(&path)?.expect("shared");
        assert!(Lock::exclusive(&path)?.is_none());
        drop((first, second));
        assert!(Lock::exclusive(&path)?.is_some());
        Ok(())
    }

    /// A service's thread and the writer may leave the same note at once.
    #[test]
    fn a_record_is_written_whole_by_several_threads() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("note");
        let work = |thread: usize| {
            let lines: Vec<_> = (0..20 * (thread + 1))
                .map(|_| ("thread", thread.to_string()))
                .collect();
            for _ in 0..200 {
                write_record(&path, &lines)?;
                let found = read_record(&path)?;
                let first = found.first().map_or("", |(_, value)| value.as_str());
                let thread: usize = first.parse().expect("a whole line");
                assert_eq!(found.len(), 20 * (thread + 1));
            }
            Ok(())
        };
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|thread| scope.spawn(move || work(thread)))
                .collect();
            let ended = threads
                .into_iter()
                .map(|thread| thread.join().expect("no panic"));
            ended.collect::<io::Result<()>>()
        })?;
        assert_eq!(
            fs::read_dir(root.path())?.count(),
            1,
            "nothing else is left"
        );
        Ok(())
    }

    /// The database itself was gone already, and the process dies between the
    /// log and the large contents. They stay together all the same.
    #[test]
    fn what_is_left_of_a_set_keeps_one_name() -> io::Result<()> {
        for done in 0..=3 {
            let root = tempfile::tempdir()?;
            let main = root.path().join("a.db");
            fs::write(beside(&main, "-wal"), "log")?;
            fs::write(beside(&main, "-tshm"), "index")?;
            fs::create_dir(beside(&main, CONTENTS))?;
            let stamp = begin_move(&main)?;
            for suffix in ["-wal", "-tshm", CONTENTS].into_iter().take(done) {
                move_one(&main, stamp, suffix)?;
            }
            std::thread::sleep(Duration::from_millis(2));
            let moved = moved(&main)?;
            assert_eq!(moved.len(), 3, "after {done}: {moved:?}");
            let log = moved[0].to_string_lossy().into_owned();
            let name = log.strip_suffix("-wal").expect("the log");
            assert_eq!(moved[2], PathBuf::from(format!("{name}{CONTENTS}")));
        }
        Ok(())
    }
}
