//! The open database file: the engine's connection, and statements on it.
use super::{
    files::{private_file, protect_sidecars},
    schema::SCHEMA,
};
use crate::backend::{
    BackendError, BackendErrorKind, BackendResult, invalid_data, operation_error,
};
use futures_lite::future::block_on;
use std::{collections::HashSet, fs::File, path::Path};
use turso::{Connection, IntoParams, Row};

pub(super) const APP_ID: i64 = 0x434c_4950;
pub(super) const IDENTITY: &str = "clip-daemon-history-v1";
/// Layouts 1 and 2 had a full-text index; see [`super::upgrade`].
pub(super) const SCHEMA_VERSION: i64 = 3;

pub(super) struct Engine {
    conn: Connection,
    _database: turso::Database,
    _file: File,
}

impl Engine {
    /// Connect to `path`, which is `file`. Nothing is checked yet.
    pub fn connect(path: &Path, file: File) -> BackendResult<Self> {
        let path = path
            .to_str()
            .ok_or_else(|| invalid_data("History path must be UTF-8"))?;
        let database = block_on(
            turso::Builder::new_local(path)
                .with_io(turso::IoBackend::Syscall)
                .build(),
        )
        .map_err(|error| match error {
            // Of a schema that nobody wrote, or that is no longer whole.
            turso::Error::Error(said) if said.starts_with("Parse error") => unreadable(&said),
            error => engine_error(error),
        })?;
        let conn = database.connect().map_err(engine_error)?;
        Ok(Self {
            conn,
            _database: database,
            _file: file,
        })
    }

    /// Make a new, empty history at `path`, where nothing may be.
    pub fn create(path: &Path) -> BackendResult<Self> {
        let engine = Self::connect(path, private_file(path, true)?)?;
        engine.require_durability()?;
        engine.initialize()?;
        protect_sidecars(path)?;
        Ok(engine)
    }

    /// Open the history that was at `path` a moment ago.
    pub fn reopen(path: &Path) -> BackendResult<Self> {
        let engine = Self::connect(path, private_file(path, false)?)?;
        engine.require_durability()?;
        engine.identify()?;
        protect_sidecars(path)?;
        Ok(engine)
    }

    /// Move everything from the log into the file and empty the log.
    pub fn checkpoint(&self) -> BackendResult<()> {
        let rows = self.rows("PRAGMA wal_checkpoint(TRUNCATE)", ())?;
        let row = rows
            .first()
            .ok_or_else(|| BackendError::unavailable("History checkpoint returned no status"))?;
        if integer(row, 0)? != 0 || integer(row, 1)? != integer(row, 2)? {
            return Err(BackendError::unavailable(
                "History checkpoint was incomplete",
            ));
        }
        Ok(())
    }

    /// Checkpoint and disconnect. The file is all there is then.
    pub fn close(self) -> BackendResult<()> {
        self.checkpoint()
    }

    pub fn initialize(&self) -> BackendResult<()> {
        self.exec("BEGIN IMMEDIATE", ())?;
        block_on(self.conn.execute_batch(SCHEMA)).map_err(engine_error)?;
        self.exec(&format!("PRAGMA application_id={APP_ID}"), ())?;
        self.exec(&format!("PRAGMA user_version={SCHEMA_VERSION}"), ())?;
        self.exec("COMMIT", ()).map(drop)
    }

    /// Refuse a file that does not prove to be a history of this layout.
    pub fn identify(&self) -> BackendResult<()> {
        if self.scalar("PRAGMA application_id", ())? != APP_ID
            || self.scalar("PRAGMA user_version", ())? != SCHEMA_VERSION
        {
            return Err(invalid_data(
                "Unrecognized history database identity or schema",
            ));
        }
        let rows = self.rows("SELECT identity FROM store_meta WHERE id=1", ())?;
        if rows.len() != 1 || text(&rows[0], 0)? != IDENTITY {
            return Err(invalid_data("Unrecognized history database identity"));
        }
        Ok(())
    }

    pub fn require_durability(&self) -> BackendResult<()> {
        self.exec("PRAGMA foreign_keys=ON", ())?;
        self.exec("PRAGMA synchronous=FULL", ())?;
        if self.scalar("PRAGMA foreign_keys", ())? != 1
            || self.scalar("PRAGMA synchronous", ())? != 2
        {
            return Err(BackendError::unavailable(
                "History durability settings were not applied",
            ));
        }
        Ok(())
    }

    /// Version tags alone are not permission to trust a partially created or
    /// foreign schema. Compare application objects, including constraints and
    /// indexes, to the one supported schema.
    pub fn validate_schema(&self) -> BackendResult<()> {
        let expected = SCHEMA
            .split(';')
            .map(str::trim)
            .filter(|sql| sql.starts_with("CREATE "))
            .map(normalize_schema)
            .collect::<HashSet<_>>();
        let actual = self
            .rows(
                "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '\\_\\_turso\\_internal\\_%' ESCAPE '\\'",
                (),
            )?
            .iter()
            .map(|row| text(row, 0).map(|sql| normalize_schema(&sql)))
            .collect::<BackendResult<HashSet<_>>>()?;
        if actual != expected {
            return Err(invalid_data("Unrecognized or incomplete history schema"));
        }
        if !self.rows("PRAGMA foreign_key_check", ())?.is_empty() {
            return Err(invalid_data(
                "History database referential integrity check failed",
            ));
        }
        Ok(())
    }

    pub fn exec(&self, sql: &str, params: impl IntoParams) -> BackendResult<u64> {
        block_on(async { self.conn.prepare_cached(sql).await?.execute(params).await })
            .map_err(engine_error)
    }

    pub fn rows(&self, sql: &str, params: impl IntoParams) -> BackendResult<Vec<Row>> {
        block_on(async {
            let mut statement = self.conn.prepare_cached(sql).await?;
            let mut rows = statement.query(params).await?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await? {
                result.push(row);
            }
            Ok::<_, turso::Error>(result)
        })
        .map_err(engine_error)
    }

    pub fn scalar(&self, sql: &str, params: impl IntoParams) -> BackendResult<i64> {
        let rows = self.rows(sql, params)?;
        rows.first()
            .ok_or_else(|| invalid_data("Missing history metadata"))
            .and_then(|r| integer(r, 0))
    }
}

/// Whether the file is damaged is known only to the engine. It has no name of its own for a
/// file that was cut off.
fn engine_error(error: turso::Error) -> BackendError {
    let message = error.to_string();
    match error {
        turso::Error::Corrupt(_) | turso::Error::NotAdb(_) => unreadable(&message),
        _ if message.contains("short read") => unreadable(&message),
        // Only what an older history says can break the rules of the tables.
        turso::Error::Constraint(_) => BackendError::new(BackendErrorKind::InvalidData, message),
        _ => operation_error(message),
    }
}

/// What the engine found is of help only to who knows it, but it is all there is to say.
pub(super) fn unreadable(found: &str) -> BackendError {
    BackendError::damaged(format!("The history database cannot be read: {found}"))
}

fn normalize_schema(sql: &str) -> String {
    let mut quoted = false;
    sql.trim()
        .trim_end_matches(';')
        .chars()
        .filter(|&c| {
            if c == '\'' {
                quoted = !quoted;
            }
            quoted || !c.is_whitespace()
        })
        .collect()
}

/// SQL INTEGER for an unsigned value; validated callers stay below `i64::MAX`.
pub(super) fn sql_int(value: impl TryInto<i64>) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}
/// A stored INTEGER the schema constrains to the target type's range.
pub(super) fn in_range<T: TryFrom<i64>>(value: i64) -> BackendResult<T> {
    T::try_from(value).map_err(|_| invalid_data("Stored history value is out of range"))
}
pub(super) fn text(row: &Row, index: usize) -> BackendResult<String> {
    row.get(index).map_err(engine_error)
}
pub(super) fn integer(row: &Row, index: usize) -> BackendResult<i64> {
    row.get(index).map_err(engine_error)
}
pub(super) fn unsigned<T: TryFrom<i64>>(row: &Row, index: usize) -> BackendResult<T> {
    in_range(integer(row, index)?)
}
