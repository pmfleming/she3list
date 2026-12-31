//! Taking over the rows of a daemon's old database file.
//!
//! The old file is only ever read: its bytes are copied to a private place and
//! the copy is opened, because opening a Turso database may change its log.
use crate::{
    config::StoreConfig,
    container,
    engine::{self, Connection, Database, Mode, Prepared as PreparedStatement},
    error::{EngineError, ImportError, WriteError},
    files::{self, Create, Layout, beside},
    guard::{self, Allowed},
    snapshots,
};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};
use turso::Value;

/// Copy the rows of one old table.
#[derive(Clone, Debug)]
pub struct ImportTable {
    /// Run on the old database, for example `SELECT a, b FROM logs`.
    pub select: &'static str,
    /// Run in the namespace once per row, with the columns as `?1`, `?2`, ...
    pub insert: &'static str,
}

/// One old database file, imported at most once.
#[derive(Clone, Debug)]
pub struct Import {
    /// Names this import for ever. A second import of the same name does
    /// nothing, whatever the old file holds by then.
    pub name: &'static str,
    pub source: PathBuf,
    /// What `PRAGMA application_id` and `PRAGMA user_version` must say.
    pub application_id: i64,
    pub user_version: i64,
    pub tables: Vec<ImportTable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Imported {
    /// Rows inserted by the import, now or when it first ran.
    pub rows: u64,
    pub already_done: bool,
}

/// A private directory of ours that goes away with the import.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) =
            snapshots::discard(&self.0.join("copy.db")).and_then(|()| fs::remove_dir(&self.0))
        {
            tracing::warn!(%error, path = %self.0.display(), "import copy left behind");
        }
    }
}

pub(crate) struct Prepared {
    pub(crate) import: Import,
    source: Connection,
    _database: Database,
    _scratch: Scratch,
}

fn source_error(error: impl std::fmt::Display) -> ImportError {
    ImportError::Source(error.to_string())
}

/// Open for reading only, without touching permissions or following a link.
fn open_source(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a plain file of this user", path.display()),
        ));
    }
    Ok(file)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut target = files::private_file(to, Create::New)?;
    io::copy(&mut open_source(from)?, &mut target).map(drop)
}

/// Copy and check the old file. Runs away from the writer.
pub(crate) fn prepare(
    layout: &Layout,
    namespace: &str,
    import: Import,
) -> Result<Prepared, ImportError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for table in &import.tables {
        guard::check(table.insert, namespace, Allowed::Write).map_err(WriteError::NotAllowed)?;
    }
    // The old daemons lock `<database>.lock` for as long as they run.
    let lock = beside(&import.source, ".lock");
    let _held = if files::present(&lock).map_err(source_error)? {
        let file = open_source(&lock).map_err(source_error)?;
        match file.try_lock() {
            Ok(()) => Some(file),
            Err(TryLockError::WouldBlock) => return Err(ImportError::SourceInUse),
            Err(TryLockError::Error(error)) => return Err(source_error(error)),
        }
    } else {
        None
    };
    let scratch = layout.directory.join(format!(
        "import-{}-{}-{}",
        std::process::id(),
        files::now_ms(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    files::private_directory(&scratch).map_err(source_error)?;
    let scratch = Scratch(scratch);
    let main = scratch.0.join("copy.db");
    copy(&import.source, &main).map_err(source_error)?;
    // Committed rows may still be in the log only.
    let log = beside(&import.source, "-wal");
    if files::present(&log).map_err(source_error)? {
        copy(&log, &beside(&main, "-wal")).map_err(source_error)?;
    }
    let database = Database::open(&main, Mode::Private).map_err(source_error)?;
    let source = database.connect().map_err(source_error)?;
    let pragma = |name: &str| {
        engine::integer(&source, &format!("PRAGMA {name}"), &[]).map_err(source_error)
    };
    if pragma("application_id")? != Some(import.application_id)
        || pragma("user_version")? != Some(import.user_version)
        || import.application_id == container::APPLICATION_ID
    {
        return Err(ImportError::Source("the old file has another identity or version".into()));
    }
    engine::integrity(&source, None).map_err(source_error)?;
    Ok(Prepared {
        import,
        source,
        _database: database,
        _scratch: scratch,
    })
}

/// Whether the import has been done, and how many rows it brought.
pub(crate) fn done(
    connection: &Connection,
    namespace: &str,
    name: &str,
) -> Result<Option<u64>, EngineError> {
    let rows = engine::integer(
        connection,
        "SELECT rows FROM store__imports WHERE namespace=?1 AND name=?2",
        &[namespace.into(), name.into()],
    )?;
    Ok(rows.map(|rows| rows.max(0).cast_unsigned()))
}

/// Copy the rows and record the import, inside the caller's transaction.
pub(crate) fn run(
    connection: &Connection,
    namespace: &str,
    prepared: &Prepared,
    deadline: Instant,
) -> Result<Imported, EngineError> {
    if let Some(rows) = done(connection, namespace, prepared.import.name)? {
        return Ok(Imported {
            rows,
            already_done: true,
        });
    }
    let mut rows = 0;
    for table in &prepared.import.tables {
        let mut insert = PreparedStatement::new(connection, table.insert)?;
        let mut select = PreparedStatement::new(&prepared.source, table.select)?;
        select.each(&[], Some(deadline), |row| {
            rows += insert.run(&row, Some(deadline))?.changed;
            Ok(())
        })?;
    }
    engine::run(
        connection,
        "INSERT INTO store__imports(namespace,name,rows,imported_ms) VALUES (?1,?2,?3,?4)",
        &[
            namespace.into(),
            prepared.import.name.into(),
            Value::Integer(i64::try_from(rows).unwrap_or(i64::MAX)),
            files::now_ms().into(),
        ],
        None,
    )?;
    Ok(Imported {
        rows,
        already_done: false,
    })
}

pub(crate) fn limit(config: &StoreConfig) -> std::time::Duration {
    config.import_limit
}
