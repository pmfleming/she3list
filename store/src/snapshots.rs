//! Verified copies of the whole database.
//!
//! Any process may take one. The lock lets one do it at a time, and the names
//! of the finished snapshots say when the last one was taken, so no process has
//! to be in charge.
use crate::{
    container,
    engine::{self, Connection, Database, Mode},
    error::EngineError,
    faults::{Fault, Faults},
    files::{self, Create, Layout, Lock, SIDE_FILES, beside},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use store_logic::snapshot as logic;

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
}

/// Finished snapshots, in no particular order. Everything here was verified
/// before it got its name.
pub(crate) fn list(layout: &Layout) -> io::Result<Vec<Found>> {
    let entries = match fs::read_dir(layout.snapshots()) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let taken_ms = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("she3list-")?.strip_suffix(".db"))
            .and_then(|stamp| stamp.parse().ok());
        if let Some(taken_ms) = taken_ms {
            found.push(Found { path, taken_ms });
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

/// Take a snapshot on a connection that has no transaction open. `None` when
/// another process has the lock or, for a periodic one, has just taken one.
pub(crate) fn take(
    layout: &Layout,
    connection: &Connection,
    keep: usize,
    only_if_due: Option<i64>,
    faults: &Faults,
) -> Option<Taken> {
    let attempted_ms = files::now_ms();
    let lock = match files::private_directory(&layout.snapshots())
        .and_then(|()| Lock::exclusive(&layout.snapshot_lock()))
    {
        Ok(Some(lock)) => lock,
        Ok(None) => return None,
        Err(error) => {
            return Some(Taken {
                record: SnapshotRecord {
                    attempted_ms,
                    result: Err(error.to_string()),
                },
                damaged: None,
            });
        }
    };
    if only_if_due
        .is_some_and(|interval| !store_logic::due(newest_ms(layout), attempted_ms, interval))
    {
        return None;
    }
    let made = make(layout, connection, keep, faults);
    drop(lock);
    let damaged = match &made {
        Err(EngineError::Unreadable(message)) => Some(message.clone()),
        _ => None,
    };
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

fn make(
    layout: &Layout,
    connection: &Connection,
    keep: usize,
    faults: &Faults,
) -> Result<PathBuf, EngineError> {
    let partial = layout.snapshots().join("partial.db");
    discard(&partial)?;
    let target = partial
        .to_str()
        .filter(|path| !path.contains(['\'', '"']))
        .ok_or_else(|| {
            EngineError::Other("VACUUM INTO cannot take a path with quotation marks".into())
        })?;
    faults.fail(Fault::Snapshot)?;
    engine::run(connection, &format!("VACUUM INTO '{target}'"), &[], None)?;
    faults.damage(Fault::DamageSnapshot, &partial)?;
    verify(&partial)?;
    files::private_file(&partial, Create::Never)?.sync_all()?;
    let finished = loop {
        let path = layout
            .snapshots()
            .join(format!("she3list-{:013}.db", files::now_ms()));
        match files::rename_new(&partial, &path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(error) => return Err(error.into()),
        }
    };
    discard(&partial)?;
    files::sync_directory(&layout.snapshots())?;
    let found = list(layout)?;
    let times: Vec<i64> = found.iter().map(|snapshot| snapshot.taken_ms).collect();
    for index in logic::expired(&times, keep) {
        fs::remove_file(&found[index].path)?;
    }
    Ok(finished)
}

/// Remove an unfinished copy of our own. Never called on anything else.
pub(crate) fn discard(copy: &Path) -> io::Result<()> {
    for path in std::iter::once(copy.to_owned()).chain(SIDE_FILES.map(|suffix| beside(copy, suffix)))
    {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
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
    for (name, value) in files::read_record(&layout.last_snapshot()) {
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
