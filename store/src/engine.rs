//! The only module that talks to Turso.
//!
//! It drives `turso::core` rather than the async wrapper for one reason: only
//! the core offers a time limit that stops a statement *while it runs*. The
//! wrapper's futures run a whole statement inside one poll, so a timeout around
//! them cannot interrupt anything.
use crate::error::EngineError;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Arc, OnceLock, Weak},
    time::{Duration, Instant},
};
use turso::{
    Value,
    core::{
        self, DatabaseOpts, LimboError, MemoryIO, OpenFlags, OpenOptions, SqliteDialect,
        StepResult, UnixIO,
    },
};

/// Reads the schema and nothing else.
pub(crate) const LOOK: &str = "SELECT count(*) FROM sqlite_schema";

pub(crate) type Connection = Arc<core::Connection>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The shared project database: Turso's multi-process WAL.
    Shared,
    /// A file only this process knows about.
    Private,
    /// A finished snapshot.
    ReadOnly,
}

pub(crate) struct Database(Arc<core::Database>);

/// Rows and the number of rows changed.
#[derive(Debug, Default)]
pub(crate) struct Output {
    pub(crate) rows: Vec<Vec<Value>>,
    pub(crate) changed: u64,
}

/// An engine panic must not take the store down with it. It is reported like
/// any other failure, but it proves nothing about the file: on 0.8.4 a sound
/// one can make the engine panic once.
pub(crate) fn contained<T>(
    body: impl FnOnce() -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied());
        Err(EngineError::Panicked(
            message.unwrap_or("without a message").to_owned(),
        ))
    })
}

fn classify(error: LimboError) -> EngineError {
    let message = error.to_string();
    match error {
        LimboError::Corrupt(_) | LimboError::NotADB => EngineError::Unreadable(message),
        LimboError::CompletionError(
            core::CompletionError::ShortRead { .. }
            | core::CompletionError::ShortReadWalFrame { .. }
            | core::CompletionError::WalFramePageMismatch { .. }
            | core::CompletionError::ChecksumMismatch { .. },
        ) => EngineError::Unreadable(message),
        LimboError::Busy | LimboError::BusySnapshot => EngineError::Busy,
        LimboError::Interrupt => EngineError::TimedOut,
        LimboError::SchemaUpdated | LimboError::SchemaConflict => EngineError::SchemaChanged,
        LimboError::LockingError(_) => EngineError::Locked(message),
        // A file could not be opened, so nobody has seen what is in it. An error while it is
        // read is another matter.
        LimboError::CompletionError(core::CompletionError::IOError(_, "open")) => {
            EngineError::Files(message)
        }
        LimboError::Constraint(_) | LimboError::ForeignKeyConstraint(_) => {
            EngineError::Constraint(message)
        }
        _ => EngineError::Other(message),
    }
}

/// Tells whether a database that was closed is really gone. Every connection
/// keeps its database alive.
pub(crate) struct Trace(Weak<core::Database>);

impl Trace {
    pub(crate) fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl Database {
    pub(crate) fn open(path: &Path, mode: Mode) -> Result<Self, EngineError> {
        let path = path
            .to_str()
            .ok_or_else(|| EngineError::Other("the path is not UTF-8".into()))?;
        contained(|| {
            let io = Arc::new(UnixIO::new().map_err(classify)?);
            let flags = match mode {
                Mode::Shared | Mode::Private => OpenFlags::default(),
                Mode::ReadOnly => OpenFlags::ReadOnly,
            };
            let options = OpenOptions::new(Arc::new(SqliteDialect))
                .flags(flags)
                .db_opts(DatabaseOpts::new().with_multiprocess_wal(mode == Mode::Shared));
            core::Database::open(io, path, options)
                .map(Self)
                .map_err(classify)
        })
    }

    pub(crate) fn trace(&self) -> Trace {
        Trace(Arc::downgrade(&self.0))
    }

    /// A connection that never touches the log on its own account: when the
    /// log is emptied is decided in `turns`.
    pub(crate) fn connect(&self) -> Result<Connection, EngineError> {
        contained(|| {
            let connection = self.0.connect().map_err(classify)?;
            connection.wal_auto_actions_disable();
            Ok(connection)
        })
    }
}

/// The version of the engine this program was built with. Turso exports no
/// constant for it, but an empty database answers with it.
pub(crate) fn version() -> Result<&'static str, EngineError> {
    static VERSION: OnceLock<String> = OnceLock::new();
    if let Some(version) = VERSION.get() {
        return Ok(version);
    }
    let options = OpenOptions::new(Arc::new(SqliteDialect));
    let database = contained(|| {
        core::Database::open(Arc::new(MemoryIO::new()), ":memory:", options)
            .map(Database)
            .map_err(classify)
    })?;
    let output = run(&database.connect()?, "SELECT turso_version()", &[], None)?;
    match output.rows.first().and_then(|row| row.first()) {
        Some(Value::Text(version)) => Ok(VERSION.get_or_init(|| version.clone())),
        other => Err(EngineError::Other(format!(
            "the engine has no version: {other:?}"
        ))),
    }
}

/// How much of the database a connection keeps in memory. The engine takes no
/// less than 200 pages.
pub(crate) fn set_cache(connection: &Connection, kib: u32) -> Result<(), EngineError> {
    let sql = format!("PRAGMA cache_size=-{kib}");
    run(connection, &sql, &[], None).map(drop)
}

/// Settings of the connection that writes. Reading them back proves that the
/// engine took them.
pub(crate) fn configure_writer(
    connection: &Connection,
    busy_wait: Duration,
    cache_kib: u32,
) -> Result<(), EngineError> {
    connection.set_busy_timeout(busy_wait);
    for sql in [
        "PRAGMA synchronous=FULL",
        "PRAGMA foreign_keys=ON",
        // Uncommitted pages stay out of the shared log. A transaction is small
        // enough for memory, and a writer killed after spilling would leave
        // frames there that stop every other writer (turso#9005).
        "PRAGMA cache_spill=OFF",
    ] {
        run(connection, sql, &[], None)?;
    }
    set_cache(connection, cache_kib)?;
    if integer(connection, "PRAGMA synchronous", &[])? != Some(2)
        || integer(connection, "PRAGMA foreign_keys", &[])? != Some(1)
    {
        return Err(EngineError::Other(
            "durability settings were not applied".into(),
        ));
    }
    Ok(())
}

pub(crate) fn configure_reader(
    connection: &Connection,
    busy_wait: Duration,
    cache_kib: u32,
) -> Result<(), EngineError> {
    connection.set_busy_timeout(busy_wait);
    set_cache(connection, cache_kib)?;
    run(connection, "PRAGMA query_only=1", &[], None).map(drop)
}

/// A statement that can be run many times with different values.
pub(crate) struct Prepared(core::Statement);

impl Prepared {
    pub(crate) fn new(connection: &Connection, sql: &str) -> Result<Self, EngineError> {
        contained(|| connection.prepare(sql).map(Self).map_err(classify))
    }

    fn start(&mut self, values: &[Value], deadline: Option<Instant>) -> Result<(), EngineError> {
        let wanted = self.0.parameters_count();
        if wanted != values.len() {
            return Err(EngineError::Other(format!(
                "the statement takes {wanted} values, {} were given",
                values.len()
            )));
        }
        self.0.reset().map_err(classify)?;
        for (index, value) in values.iter().enumerate() {
            let position = std::num::NonZero::new(index + 1)
                .ok_or_else(|| EngineError::Other("bind position".into()))?;
            self.0
                .bind_at(position, value.clone().into())
                .map_err(classify)?;
        }
        // The engine checks this limit every few instructions.
        let left = match deadline {
            None => None,
            Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                // The engine counts in milliseconds and reads zero as "no limit".
                Some(left) if left >= Duration::from_millis(1) => Some(left),
                _ => return Err(EngineError::TimedOut),
            },
        };
        self.0.set_query_timeout_override(Some(left));
        Ok(())
    }

    fn step(&mut self, deadline: Option<Instant>) -> Result<Option<Vec<Value>>, EngineError> {
        loop {
            match self.0.step().map_err(classify)? {
                StepResult::Row => {
                    let row = self
                        .0
                        .row()
                        .ok_or_else(|| EngineError::Other("the engine lost a row".into()))?;
                    return Ok(Some(row.get_values().cloned().map(Value::from).collect()));
                }
                StepResult::Done => return Ok(None),
                StepResult::Interrupt => return Err(EngineError::TimedOut),
                StepResult::Busy => {
                    let late = deadline.is_some_and(|deadline| Instant::now() >= deadline);
                    return Err(if late {
                        EngineError::TimedOut
                    } else {
                        EngineError::Busy
                    });
                }
                StepResult::Sleep { duration } => {
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        return Err(EngineError::TimedOut);
                    }
                    std::thread::sleep(duration);
                }
                StepResult::IO | StepResult::Yield => self.0._io().step().map_err(classify)?,
            }
        }
    }

    pub(crate) fn run(
        &mut self,
        values: &[Value],
        deadline: Option<Instant>,
    ) -> Result<Output, EngineError> {
        let mut rows = Vec::new();
        self.each(values, deadline, |row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(Output {
            rows,
            changed: self.0.n_change().max(0).cast_unsigned(),
        })
    }

    /// Run, handing over one row at a time.
    pub(crate) fn each(
        &mut self,
        values: &[Value],
        deadline: Option<Instant>,
        mut take: impl FnMut(Vec<Value>) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let result = contained(|| {
            self.start(values, deadline)?;
            while let Some(row) = self.step(deadline)? {
                take(row)?;
            }
            Ok(())
        });
        if result.is_err() {
            self.0.reset_best_effort();
        }
        result
    }
}

pub(crate) fn run(
    connection: &Connection,
    sql: &str,
    values: &[Value],
    deadline: Option<Instant>,
) -> Result<Output, EngineError> {
    Prepared::new(connection, sql)?.run(values, deadline)
}

/// Run every statement of a script, after `allow` has accepted its text.
pub(crate) fn run_script(
    connection: &Connection,
    script: &str,
    deadline: Option<Instant>,
    allow: impl Fn(&str) -> Result<(), String>,
) -> Result<(), EngineError> {
    let mut rest = script;
    loop {
        let next = contained(|| connection.consume_stmt(rest).map_err(classify))?;
        let Some((statement, length)) = next else {
            return Ok(());
        };
        allow(&rest[..length]).map_err(EngineError::Other)?;
        Prepared(statement).run(&[], deadline)?;
        rest = &rest[length..];
    }
}

pub(crate) fn integer(
    connection: &Connection,
    sql: &str,
    values: &[Value],
) -> Result<Option<i64>, EngineError> {
    let output = run(connection, sql, values, None)?;
    Ok(output
        .rows
        .first()
        .and_then(|row| row.first())
        .and_then(Value::as_integer)
        .copied())
}

/// The complete integrity check. `Unreadable` when it finds anything.
pub(crate) fn integrity(
    connection: &Connection,
    deadline: Option<Instant>,
) -> Result<(), EngineError> {
    let output = run(connection, "PRAGMA integrity_check", &[], deadline)?;
    match output.rows.as_slice() {
        [row] if matches!(row.as_slice(), [Value::Text(text)] if text == "ok") => Ok(()),
        rows => Err(EngineError::Unreadable(format!(
            "integrity check: {:?}",
            rows.iter().take(3).collect::<Vec<_>>()
        ))),
    }
}

/// Move the whole log into the database file and cut it to nothing.
pub(crate) fn empty_log(connection: &Connection) -> Result<(), EngineError> {
    match integer(connection, "PRAGMA wal_checkpoint(TRUNCATE)", &[])? {
        Some(0) => Ok(()),
        _ => Err(EngineError::Busy),
    }
}

/// How long a page of this database is. That stays so for as long as the file is open: only
/// `VACUUM` changes it, and that is never run on a database in use.
pub(crate) fn page_size(connection: &Connection) -> Result<usize, EngineError> {
    let page = integer(connection, "PRAGMA page_size", &[])?;
    let page = page.and_then(|page| usize::try_from(page).ok());
    page.ok_or_else(|| EngineError::Other("the pages have no size".into()))
}

/// The last frame of the log that this connection knows, and its number. `None`: there is
/// none. Read through the engine, because whoever opens the file and closes it again takes
/// the engine's lock on it away.
pub(crate) fn last_frame(
    connection: &Connection,
    page_size: usize,
) -> Result<Option<(u64, Vec<u8>)>, EngineError> {
    let number = contained(|| Ok(connection.wal_state().map_err(classify)?.max_frame))?;
    if number == 0 {
        return Ok(None);
    }
    let mut frame = vec![0; 24 + page_size];
    contained(|| {
        connection
            .wal_get_frame(number, &mut frame)
            .map_err(classify)
    })?;
    Ok(Some((number, frame)))
}

/// Whether this connection has a transaction open.
pub(crate) fn in_transaction(connection: &Connection) -> bool {
    !connection.get_auto_commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine takes the cache that is asked for, and each connection its own.
    #[test]
    fn a_connection_gets_the_cache_that_is_set() {
        let root = tempfile::tempdir().expect("directory");
        let path = root.path().join("a.db");
        let database = Database::open(&path, Mode::Private).expect("open");
        let writer = database.connect().expect("connect");
        let reader = database.connect().expect("connect");
        configure_writer(&writer, Duration::ZERO, 64 << 10).expect("writer");
        configure_reader(&reader, Duration::ZERO, 1 << 10).expect("reader");
        let cache = |connection| integer(connection, "PRAGMA cache_size", &[]);
        assert_eq!(cache(&writer), Ok(Some(-(64 << 10))));
        assert_eq!(cache(&reader), Ok(Some(-(1 << 10))));
    }
}
