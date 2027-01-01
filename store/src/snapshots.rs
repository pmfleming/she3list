//! Verified copies of the whole database.
//!
//! Any process that has the file open may take one. The lock lets one do it at
//! a time, and the names of the finished snapshots say when the last one was
//! taken, so no process has to be in charge.
use crate::{
    container,
    engine::{self, Connection, Database, Mode},
    error::EngineError,
    faults::{Fault, Faults},
    files::{self, Create, Layout, Lock, SIDE_FILES, beside},
    session,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use store_logic::{recovery::Copies, snapshot as logic};

/// In the name of a copy made before another engine version took over.
const BEFORE_UPGRADE: &str = "-before-turso-";

/// What became of the latest attempt, whichever process made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotRecord {
    pub attempted_ms: i64,
    /// The verified snapshot, or why there is none.
    pub result: Result<PathBuf, String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub(crate) path: PathBuf,
    pub(crate) taken_ms: i64,
    /// Taken before the engine changed; kept apart from the periodic ones.
    pub(crate) before_upgrade: bool,
}

/// Finished snapshots, in no particular order. Everything here was verified
/// before it got its name.
pub(crate) fn list(layout: &Layout) -> io::Result<Vec<Found>> {
    let mut found = Vec::new();
    for path in files::entries(&layout.snapshots())? {
        let name = path.file_name().and_then(|name| name.to_str());
        let Some(stem) = name.and_then(|name| layout.snapshot_named(name)) else {
            continue;
        };
        let (stamp, before_upgrade) = match stem.split_once(BEFORE_UPGRADE) {
            Some((stamp, _)) => (stamp, true),
            None => (stem, false),
        };
        if let Ok(taken_ms) = stamp.parse() {
            found.push(Found {
                path,
                taken_ms,
                before_upgrade,
            });
        }
    }
    Ok(found)
}

pub(crate) fn newest_ms(layout: &Layout) -> Option<i64> {
    list(layout).ok()?.iter().map(|found| found.taken_ms).max()
}

/// Open a copy and run the complete check on it.
pub(crate) fn verify(path: &Path) -> Result<(), EngineError> {
    drop(files::private_file(path, Create::Never)?);
    let database = Database::open(path, Mode::ReadOnly)?;
    let connection = database.connect()?;
    container::identify(&connection)?;
    engine::integrity(&connection, None)
}

pub(crate) struct Taken {
    pub(crate) record: SnapshotRecord,
    pub(crate) damaged: Option<String>,
}

/// Take a snapshot. `connection` has no transaction open, and the read
/// lock is held. `None` when another process has the lock or, for a periodic
/// one, has just taken one, and when the database is closed in the middle.
pub(crate) fn take(
    layout: &Layout,
    connection: &Connection,
    keep: usize,
    only_if_due: Option<i64>,
    closing: impl Fn() -> bool,
    faults: &Faults,
) -> Option<Taken> {
    let (lock, attempted_ms) = match turn(layout, only_if_due, files::now_ms) {
        Ok(Some(turn)) => turn,
        Ok(None) => return None,
        Err(error) => {
            return Some(Taken {
                record: SnapshotRecord {
                    attempted_ms: files::now_ms(),
                    result: Err(error.to_string()),
                },
                damaged: None,
            });
        }
    };
    let made = kept_if_good(layout, make(layout, connection, keep, faults));
    drop(lock);
    let damaged = made.as_ref().err().and_then(EngineError::alarm);
    // Interrupted, and not failed. What the engine says about it is misleading:
    // 0.8.4 begins again and then finds the file that it has made itself.
    if made.is_err() && damaged.is_none() && closing() {
        return None;
    }
    let record = SnapshotRecord {
        attempted_ms,
        result: made.map_err(|error| error.to_string()),
    };
    write(layout, &record);
    match &record.result {
        Ok(path) => tracing::info!(path = %path.display(), "database snapshot verified"),
        Err(error) => tracing::error!(%error, "database snapshot failed"),
    }
    Some(Taken { record, damaged })
}

/// The lock, and since when it is ours, if nobody else has it and a snapshot is
/// due.
fn turn(
    layout: &Layout,
    only_if_due: Option<i64>,
    now_ms: impl Fn() -> i64,
) -> io::Result<Option<(Lock, i64)>> {
    files::private_directory(&layout.snapshots())?;
    let Some(lock) = Lock::exclusive(&layout.snapshot_lock())? else {
        return Ok(None);
    };
    // Not before: a snapshot that somebody else has taken since then would look
    // as if it were from the future, and another one would be due at once.
    let now = now_ms();
    let due = |interval| store_logic::due(newest_ms(layout), now, interval);
    Ok(only_if_due.is_none_or(due).then_some((lock, now)))
}

fn make(
    layout: &Layout,
    connection: &Connection,
    keep: usize,
    faults: &Faults,
) -> Result<PathBuf, EngineError> {
    let partial = layout.partial_snapshot();
    let target = partial
        .to_str()
        .filter(|path| !path.contains(['\'', '"']))
        .ok_or_else(|| {
            EngineError::Other("VACUUM INTO cannot take a path with quotation marks".into())
        })?;
    faults.fail(Fault::Snapshot)?;
    discard(&partial)?;
    let taken_ms = files::now_ms();
    // `VACUUM INTO` does not take a read snapshot of its own: it copies the
    // state its connection saw last (fixed upstream in 1565c512ca, after
    // 0.8.4). So look first. The read lock keeps that state in the log.
    engine::run(connection, engine::LOOK, &[], None)?;
    engine::run(connection, &format!("VACUUM INTO '{target}'"), &[], None)?;
    faults.damage(Fault::DamageSnapshot, &partial)?;
    verify(&partial)?;
    files::private_file(&partial, Create::Never)?.sync_all()?;
    let finished = publish(layout, &partial, taken_ms, "")?;
    expire(layout, false, keep)?;
    Ok(finished)
}

/// An unfinished copy, or one that did not pass, is of no use to anybody. It
/// takes space, and it holds what its owner may want to wipe.
fn kept_if_good<T>(layout: &Layout, made: Result<T, EngineError>) -> Result<T, EngineError> {
    if made.is_err()
        && let Err(error) = discard(&layout.partial_snapshot())
    {
        tracing::warn!(%error, "an unfinished snapshot is left");
    }
    made
}

/// Give a verified copy its name, which says when its contents were current.
fn publish(
    layout: &Layout,
    partial: &Path,
    taken_ms: i64,
    kind: &str,
) -> Result<PathBuf, EngineError> {
    let mut stamp = taken_ms;
    let finished = loop {
        let path = layout
            .snapshots()
            .join(format!("{}{stamp:013}{kind}.db", layout.snapshot_prefix()));
        match files::rename_new(partial, &path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => stamp += 1,
            Err(error) => return Err(error.into()),
        }
    };
    discard(partial)?;
    files::sync_directory(&layout.snapshots())?;
    Ok(finished)
}

fn expire(layout: &Layout, before_upgrade: bool, keep: usize) -> io::Result<()> {
    let mut found = list(layout)?;
    found.retain(|snapshot| snapshot.before_upgrade == before_upgrade);
    let times: Vec<i64> = found.iter().map(|snapshot| snapshot.taken_ms).collect();
    for index in logic::expired(&times, keep) {
        fs::remove_file(&found[index].path)?;
    }
    Ok(())
}

/// Copy the files of a database that nobody has open, byte for byte, and
/// verify the copy. The original is not opened by this engine at all.
///
/// A namespace that may keep nothing has it too: otherwise nothing would protect
/// it from an engine that spoils the file. `forget` deletes the copy as soon as
/// the database is open.
pub(crate) fn before_upgrade(layout: &Layout, version: &str) -> Result<PathBuf, EngineError> {
    files::private_directory(&layout.snapshots())?;
    let _lock = Lock::exclusive(&layout.snapshot_lock())?
        .ok_or_else(|| EngineError::Other("a snapshot is being taken".into()))?;
    kept_if_good(layout, copy_files(layout, version))
}

fn copy_files(layout: &Layout, version: &str) -> Result<PathBuf, EngineError> {
    let main = layout.main();
    let partial = layout.partial_snapshot();
    discard(&partial)?;
    let taken_ms = files::now_ms();
    for suffix in ["", "-wal"] {
        let source = beside(&main, suffix);
        if files::present(&source)? {
            let mut from = files::private_file(&source, Create::Never)?;
            let mut to = files::private_file(&beside(&partial, suffix), Create::New)?;
            io::copy(&mut from, &mut to)?;
            to.sync_all()?;
        }
    }
    {
        let database = Database::open(&partial, Mode::Private)?;
        let connection = database.connect()?;
        container::identify(&connection)?;
        engine::empty_log(&connection)?;
    }
    if fs::metadata(beside(&partial, "-wal")).is_ok_and(|log| log.len() > 0) {
        return Err(EngineError::Other("the copy kept a log".into()));
    }
    verify(&partial)?;
    files::private_file(&partial, Create::Never)?.sync_all()?;
    let kind = format!("{BEFORE_UPGRADE}{version}");
    let finished = publish(layout, &partial, taken_ms, &kind)?;
    expire(layout, true, 1)?;
    Ok(finished)
}

/// Remove an unfinished copy of our own. Never called on anything else.
pub(crate) fn discard(copy: &Path) -> io::Result<()> {
    for path in
        std::iter::once(copy.to_owned()).chain(SIDE_FILES.map(|suffix| beside(copy, suffix)))
    {
        files::remove(&path)?;
    }
    Ok(())
}

/// The namespace takes no snapshots. Delete those from before that was laid
/// down, the one that a new engine began with, and, if nothing at all may be
/// kept, the databases that were set aside. Only what the latest recovery kept
/// under this very rule, because a person had been told so before, stays.
pub(crate) fn forget(layout: &Layout) -> io::Result<()> {
    if layout.copies == Copies::Snapshots {
        return Ok(());
    }
    for snapshot in list(layout)? {
        discard(&snapshot.path)?;
    }
    discard(&layout.partial_snapshot())?;
    files::remove(&layout.last_snapshot())?;
    if layout.copies == Copies::Never {
        let promised = session::kept_as_told(layout)?;
        for place in [layout.directory.clone(), layout.snapshots()] {
            let mut found = files::set_aside_in(layout, &place)?;
            found.retain(|path| !promised.contains(path));
            for path in found {
                files::remove_member(&path)?;
            }
        }
    }
    Ok(())
}

fn write(layout: &Layout, record: &SnapshotRecord) {
    let result = match &record.result {
        Ok(path) => ("snapshot", path.display().to_string()),
        Err(error) => ("error", error.clone()),
    };
    let lines = [("attempted_ms", record.attempted_ms.to_string()), result];
    if let Err(error) = files::write_record(&layout.last_snapshot(), &lines) {
        tracing::warn!(%error, "the snapshot record could not be written");
    }
}

pub(crate) fn last(layout: &Layout) -> Option<SnapshotRecord> {
    let mut attempted_ms = None;
    let mut result = None;
    for (name, value) in files::read_record(&layout.last_snapshot()).ok()? {
        match name.as_str() {
            "attempted_ms" => attempted_ms = value.parse().ok(),
            "snapshot" => result = Some(Ok(PathBuf::from(value))),
            "error" => result = Some(Err(value)),
            _ => {}
        }
    }
    Some(SnapshotRecord {
        attempted_ms: attempted_ms?,
        result: result?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another process takes a snapshot just when this one has looked at the
    /// clock. That one was not taken in the future, which would make the next
    /// one due at once.
    #[test]
    fn a_snapshot_of_somebody_else_counts_from_the_first_moment() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = Layout {
            directory: root.path().to_owned(),
            only: Some("alpha"),
            copies: Copies::Snapshots,
            with_contents: false,
        };
        files::private_directory(&layout.snapshots())?;
        let clock = || {
            let now = files::now_ms();
            // Nobody can while this one has the lock.
            if let Ok(Some(_lock)) = Lock::exclusive(&layout.snapshot_lock()) {
                let name = format!("{}{:013}.db", layout.snapshot_prefix(), now + 1);
                fs::write(layout.snapshots().join(name), "").expect("a snapshot");
            }
            now
        };
        let ours = turn(&layout, Some(3_600_000), clock)?.is_some();
        let theirs = list(&layout)?.len();
        assert_eq!(usize::from(ours) + theirs, 1, "one of the two is enough");
        Ok(())
    }
}
