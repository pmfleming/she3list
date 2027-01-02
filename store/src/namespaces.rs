//! Bringing one namespace's tables up to date, and keeping them small.
use crate::{
    config::{Registration, TableLimit},
    engine::{self, Connection},
    error::{EngineError, WriteError},
    files::{self, Layout},
    guard::{self, Allowed},
    statement::Row,
    turns,
    written::LogNote,
};
use std::time::{Duration, Instant};
use store_logic::{
    lifecycle::Refusal,
    migration::{Plan, plan},
    retention,
};
use turso::Value;

pub(crate) enum NotPrepared {
    /// This namespace stays off; the others go on.
    Rejected(Refusal, String),
    /// Nothing is wrong with the namespace. Try again later.
    Later(EngineError),
}

impl From<EngineError> for NotPrepared {
    fn from(error: EngineError) -> Self {
        Self::Later(error)
    }
}

fn recorded(connection: &Connection, name: &str) -> Result<Option<(String, u32)>, EngineError> {
    let output = engine::run(
        connection,
        "SELECT identity, version FROM store__namespaces WHERE name=?1",
        &[name.into()],
        None,
    )?;
    let Some(row) = output.rows.into_iter().next().map(Row) else {
        return Ok(None);
    };
    let version = row
        .integer(1)
        .and_then(|version| u32::try_from(version).ok());
    match (row.text(0), version) {
        (Some(identity), Some(version)) => Ok(Some((identity.to_owned(), version))),
        _ => Err(EngineError::Unreadable(
            "a namespace record is malformed".into(),
        )),
    }
}

fn missing(connection: &Connection, registration: &Registration) -> Result<usize, NotPrepared> {
    let version = match recorded(connection, registration.name)? {
        None => 0,
        Some((identity, _)) if identity != registration.identity => {
            return Err(NotPrepared::Rejected(
                Refusal::IdentityMismatch,
                format!("the namespace belongs to `{identity}`"),
            ));
        }
        Some((_, version)) => version,
    };
    let known: Vec<u32> = registration
        .migrations
        .iter()
        .map(|next| next.version)
        .collect();
    match plan(version, &known) {
        Plan::RunFrom(index) => Ok(index),
        Plan::Newer => Err(NotPrepared::Rejected(
            Refusal::SchemaNewer,
            format!(
                "the file has schema version {version}, this program knows {}",
                known.len()
            ),
        )),
        Plan::Malformed => Err(NotPrepared::Rejected(
            Refusal::RegistrationInvalid,
            "migrations must be numbered 1, 2, 3, ...".into(),
        )),
    }
}

/// Everything the namespace does not own: (type, name, definition).
fn foreign(connection: &Connection, prefix: &str) -> Result<Vec<Vec<Value>>, EngineError> {
    let output = engine::run(
        connection,
        "SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY name",
        &[],
        None,
    )?;
    Ok(output
        .rows
        .into_iter()
        .filter(|row| {
            let name = |index: usize| row.get(index).and_then(Value::as_text);
            let own = |name: &String| name.starts_with(prefix);
            // Automatic indexes and counters belong to the table they serve.
            let engine = name(1).is_some_and(|name| {
                name.starts_with("sqlite_") || name.starts_with("__turso_internal_")
            });
            !(engine || name(1).is_some_and(own) && name(2).is_some_and(own))
        })
        .collect())
}

fn check_tables(connection: &Connection, registration: &Registration) -> Result<(), NotPrepared> {
    let rejected = |detail: String| NotPrepared::Rejected(Refusal::SchemaRejected, detail);
    let output = engine::run(
        connection,
        "SELECT name FROM sqlite_schema WHERE type='table'",
        &[],
        None,
    )?;
    let prefix = format!("{}__", registration.name);
    let tables: Vec<&String> = output
        .rows
        .iter()
        .filter_map(|row| row.first().and_then(Value::as_text))
        .filter(|name| name.starts_with(&prefix))
        .collect();
    for table in &tables {
        if !registration
            .limits
            .iter()
            .any(|limit| limit.table() == table.as_str())
        {
            return Err(rejected(format!("table `{table}` has no size limit")));
        }
    }
    for limit in &registration.limits {
        if !tables.iter().any(|table| table.as_str() == limit.table()) {
            return Err(rejected(format!(
                "there is no table `{}` to limit",
                limit.table()
            )));
        }
        if let TableLimit::KeepNewest {
            table, order_by, ..
        } = limit
        {
            engine::run(
                connection,
                &format!("SELECT {order_by} FROM {table} LIMIT 0"),
                &[],
                None,
            )
            .map_err(|error| match error {
                EngineError::Other(message) => rejected(message),
                other => other.into(),
            })?;
        }
    }
    Ok(())
}

/// Run what is missing, all of it in one transaction. Takes the write lock
/// only when there is something to do.
pub(crate) fn prepare(
    connection: &Connection,
    registration: &Registration,
    (layout, note, busy_wait): (&Layout, Option<&LogNote>, Duration),
    deadline: Instant,
) -> Result<(), NotPrepared> {
    {
        let _reading = turns::reading(layout, busy_wait, || false)?;
        if missing(connection, registration)? == registration.migrations.len() {
            return check_tables(connection, registration);
        }
    }
    let turn = turns::begin(connection, layout, busy_wait)?;
    let result = migrate(connection, registration, deadline);
    if result.is_ok() {
        // If the outcome is unknown the file is reopened, and the recorded
        // version then says whether the migration happened.
        let commit = || {
            if let Some(note) = note {
                note.begins()?;
            }
            engine::run(connection, "COMMIT", &[], None)?;
            note.map_or(Ok(()), |note| note.ends(connection))
        };
        commit().map_err(NotPrepared::Later)?;
    } else if engine::in_transaction(connection) {
        engine::run(connection, "ROLLBACK", &[], None)?;
    }
    turn.finish();
    result
}

fn migrate(
    connection: &Connection,
    registration: &Registration,
    deadline: Instant,
) -> Result<(), NotPrepared> {
    // Look again, now that nobody else can write.
    let first = missing(connection, registration)?;
    let prefix = format!("{}__", registration.name);
    let before = foreign(connection, &prefix)?;
    let now = files::now_ms();
    for migration in &registration.migrations[first..] {
        engine::run_script(connection, migration.sql, Some(deadline), |sql| {
            guard::check(sql, registration.name, Allowed::Migrate)
        })
        .map_err(|error| match error {
            EngineError::Unreadable(_) | EngineError::Panicked(_) => NotPrepared::Later(error),
            other => NotPrepared::Rejected(
                Refusal::MigrationFailed,
                format!("migration {}: {other}", migration.version),
            ),
        })?;
        engine::run(
            connection,
            "INSERT INTO store__migrations(namespace,version,applied_ms) VALUES (?1,?2,?3)",
            &[
                registration.name.into(),
                migration.version.into(),
                now.into(),
            ],
            None,
        )?;
    }
    if foreign(connection, &prefix)? != before {
        return Err(NotPrepared::Rejected(
            Refusal::SchemaRejected,
            format!("a migration touched something not named `{prefix}...`"),
        ));
    }
    check_tables(connection, registration)?;
    let version = registration
        .migrations
        .last()
        .map_or(0, |last| last.version);
    engine::run(
        connection,
        "INSERT INTO store__namespaces(name,identity,version,updated_ms) VALUES (?1,?2,?3,?4) \
         ON CONFLICT(name) DO UPDATE SET version=excluded.version, updated_ms=excluded.updated_ms",
        &[
            registration.name.into(),
            registration.identity.into(),
            version.into(),
            now.into(),
        ],
        None,
    )?;
    Ok(())
}

fn count(connection: &Connection, table: &str) -> Result<u64, EngineError> {
    let rows = engine::integer(connection, &format!("SELECT count(*) FROM {table}"), &[])?;
    Ok(rows.unwrap_or(0).max(0).cast_unsigned())
}

/// Before a commit: tables that must not lose rows may not grow past their
/// limit either.
pub(crate) fn check_caps(
    connection: &Connection,
    registration: &Registration,
) -> Result<(), WriteError> {
    for limit in &registration.limits {
        if let TableLimit::RefuseBeyond { table, max_rows } = limit
            && retention::excess_rows(count(connection, table)?, *max_rows) > 0
        {
            return Err(WriteError::TableFull {
                table: (*table).to_owned(),
                limit: *max_rows,
            });
        }
    }
    Ok(())
}

/// Delete up to `most` surplus rows of each table. Returns whether more remain.
pub(crate) fn sweep(
    connection: &Connection,
    registration: &Registration,
    most: u64,
    deadline: Instant,
) -> Result<bool, EngineError> {
    let mut more = false;
    let most_rows = i64::try_from(most).unwrap_or(i64::MAX);
    for limit in &registration.limits {
        let TableLimit::KeepNewest {
            table,
            order_by,
            max_rows,
            max_age,
        } = limit
        else {
            continue;
        };
        if let Some(age) = max_age {
            let age = u64::try_from(age.as_millis()).unwrap_or(u64::MAX);
            let oldest = retention::oldest_kept(files::now_ms(), age);
            let output = engine::run(
                connection,
                &format!(
                    "DELETE FROM {table} WHERE rowid IN \
                     (SELECT rowid FROM {table} WHERE {order_by} < ?1 ORDER BY {order_by} LIMIT ?2)"
                ),
                &[oldest.into(), most_rows.into()],
                Some(deadline),
            )?;
            more |= output.changed >= most;
        }
        let surplus = retention::excess_rows(count(connection, table)?, *max_rows);
        if surplus > 0 {
            engine::run(
                connection,
                &format!(
                    "DELETE FROM {table} WHERE rowid IN \
                     (SELECT rowid FROM {table} ORDER BY {order_by}, rowid LIMIT ?1)"
                ),
                &[i64::try_from(surplus.min(most)).unwrap_or(i64::MAX).into()],
                Some(deadline),
            )?;
            more |= surplus > most;
        }
    }
    Ok(more)
}
