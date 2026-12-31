//! The store's directory: names, safe opening, locks and small records.
use crate::error::EngineError;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Where everything is. The only place that knows the physical layout.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) directory: PathBuf,
}

/// Part of the name of every file that was rejected and kept.
pub(crate) const SET_ASIDE: &str = ".unreadable-";

/// Beside a database while it is being moved aside: under which name.
const MOVING: &str = ".moving";

/// What Turso puts beside a database: the log, and the memory it shares
/// between processes.
pub(crate) const SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-tshm"];

impl Layout {
    pub(crate) fn main(&self) -> PathBuf {
        self.directory.join("she3list.db")
    }
    pub(crate) fn log(&self) -> PathBuf {
        beside(&self.main(), "-wal")
    }
    /// Exclusive, held only while opening or recovering.
    pub(crate) fn gate(&self) -> PathBuf {
        self.directory.join("she3list.gate.lock")
    }
    /// Exclusive, for one write transaction or one opening of the database.
    pub(crate) fn turn(&self) -> PathBuf {
        self.directory.join("she3list.write.lock")
    }
    /// Shared by readers, exclusive for whoever empties the log.
    pub(crate) fn readers(&self) -> PathBuf {
        self.directory.join("she3list.read.lock")
    }
    /// Shared by every process that has the database open.
    pub(crate) fn session(&self) -> PathBuf {
        self.directory.join("she3list.session.lock")
    }
    /// Which engine version has the database open, or had it last. Written by
    /// whoever opens it while nobody else has.
    pub(crate) fn engine(&self) -> PathBuf {
        self.directory.join("she3list.engine")
    }
    /// Exists while the database needs to be checked.
    pub(crate) fn marker(&self) -> PathBuf {
        self.directory.join("she3list.recover")
    }
    pub(crate) fn last_recovery(&self) -> PathBuf {
        self.directory.join("last-recovery")
    }
    pub(crate) fn ownership(&self, namespace: &str) -> PathBuf {
        self.directory.join(format!("{namespace}.owner.lock"))
    }
    pub(crate) fn snapshots(&self) -> PathBuf {
        self.directory.join("snapshots")
    }
    pub(crate) fn snapshot_lock(&self) -> PathBuf {
        self.snapshots().join("lock")
    }
    pub(crate) fn last_snapshot(&self) -> PathBuf {
        self.snapshots().join("last-attempt")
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
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(unsafe_file(
            path,
            "must be a directory owned by this user, not a symlink",
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Create {
    Never,
    IfMissing,
    /// Fail if anything is there.
    New,
}

/// Open a file for reading and writing: never through a link, only if it is a
/// plain file of this user with one name, and readable by nobody else.
pub(crate) fn private_file(path: &Path, create: Create) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create == Create::IfMissing)
        .create_new(create == Create::New)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != rustix::process::geteuid().as_raw() || meta.nlink() != 1 {
        return Err(unsafe_file(
            path,
            "must be a plain file of this user without other names",
        ));
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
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
pub(crate) fn protect(main: &Path) -> io::Result<()> {
    drop(private_file(main, Create::Never)?);
    for suffix in SIDE_FILES {
        let path = beside(main, suffix);
        if present(&path)? {
            drop(private_file(&path, Create::Never)?);
        }
    }
    Ok(())
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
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

/// The new name of one file of a set: that of the database, then the suffix.
/// The engine finds a log by the name of its database, so a set only opens
/// together if it is renamed together.
fn aside(main: &Path, stamp: i64, suffix: &str) -> PathBuf {
    beside(main, &format!("{SET_ASIDE}{stamp}{suffix}"))
}

/// What exists of a set that was moved aside.
fn set_aside(main: &Path, stamp: i64) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for suffix in std::iter::once("").chain(SIDE_FILES) {
        let path = aside(main, stamp, suffix);
        if present(&path)? {
            found.push(path);
        }
    }
    Ok(found)
}

/// Choose the name of a set, and write it down until all of it has moved. If
/// an earlier move was interrupted, its name is used again for the rest.
fn begin_move(main: &Path) -> io::Result<i64> {
    let record = beside(main, MOVING);
    let begun = read_record(&record)
        .into_iter()
        .find_map(|(name, value)| (name == "stamp").then(|| value.parse::<i64>().ok())?);
    if let Some(stamp) = begun
        && !present(main)?
        && present(&aside(main, stamp, ""))?
    {
        let mut free = true;
        for suffix in SIDE_FILES {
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

fn move_one(main: &Path, stamp: i64, suffix: &str) -> io::Result<()> {
    let source = beside(main, suffix);
    if present(&source)? {
        rename_new(&source, &aside(main, stamp, suffix))?;
    }
    Ok(())
}

/// Rename a database to `<name>.unreadable-<ms>` and its side files to match.
/// They are never changed or deleted, and nothing is replaced. The main file
/// goes first: if this is interrupted, side files without a database are
/// recognised and follow it the next time, while a database without its log
/// would open and silently miss its last writes.
pub(crate) fn move_aside(main: &Path) -> io::Result<Vec<PathBuf>> {
    let stamp = begin_move(main)?;
    for suffix in std::iter::once("").chain(SIDE_FILES) {
        move_one(main, stamp, suffix)?;
    }
    if let Some(directory) = main.parent() {
        sync_directory(directory)?;
    }
    fs::remove_file(beside(main, MOVING))?;
    set_aside(main, stamp)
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

    pub(crate) fn shared_within(path: &Path, limit: Duration) -> io::Result<Option<Self>> {
        Self::within(path, limit, || false, File::try_lock_shared)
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
    let temporary = beside(path, &format!(".{}.tmp", std::process::id()));
    // Our own leftover of an interrupted write.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = private_file(&temporary, Create::New)?;
    for (name, value) in lines {
        writeln!(file, "{name}={}", value.replace('\n', " "))?;
    }
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    path.parent().map_or(Ok(()), sync_directory)
}

pub(crate) fn read_record(path: &Path) -> Vec<(String, String)> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

impl From<io::Error> for EngineError {
    fn from(error: io::Error) -> Self {
        Self::Other(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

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

    #[test]
    fn moving_aside_keeps_every_byte_and_replaces_nothing() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        fs::write(&main, "main")?;
        fs::write(beside(&main, "-wal"), "log")?;
        let moved = move_aside(&main)?;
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
            let moved = move_aside(&main)?;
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
            let moved = move_aside(&main)?;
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

    /// The name of a finished move is not given to files that came later.
    #[test]
    fn a_later_log_does_not_join_an_earlier_set() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let main = root.path().join("a.db");
        fs::write(&main, "first")?;
        let first = move_aside(&main)?;
        fs::write(beside(&main, "-wal"), "of another database")?;
        let second = move_aside(&main)?;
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
}
