//! The store's own tables, and the identity of the file.
use crate::{
    engine::{self, Connection, Database, Mode},
    error::EngineError,
    files::{self, Create, Layout, beside},
    snapshots,
};
use std::fs;
use turso::Value;

/// "sh3l"
pub(crate) const APPLICATION_ID: i64 = 0x7368_336c;
const VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE store__namespaces (
  name TEXT PRIMARY KEY, identity TEXT NOT NULL,
  version INTEGER NOT NULL, updated_ms INTEGER NOT NULL) STRICT;
CREATE TABLE store__migrations (
  namespace TEXT NOT NULL, version INTEGER NOT NULL, applied_ms INTEGER NOT NULL,
  PRIMARY KEY(namespace, version)) STRICT;
CREATE TABLE store__engines (
  id INTEGER PRIMARY KEY, version TEXT NOT NULL, since_ms INTEGER NOT NULL) STRICT;
";

/// The file is ours but was written by a newer version of this crate.
pub(crate) const NEWER: &str = "written by a newer version of the store";

pub(crate) fn identify(connection: &Connection) -> Result<(), EngineError> {
    let application = engine::integer(connection, "PRAGMA application_id", &[])?;
    let version = engine::integer(connection, "PRAGMA user_version", &[])?;
    if application != Some(APPLICATION_ID) {
        return Err(EngineError::Unreadable(
            "this is not a she3list database".into(),
        ));
    }
    if version.is_some_and(|version| version > VERSION) {
        return Err(EngineError::Other(NEWER.into()));
    }
    if version != Some(VERSION) {
        return Err(EngineError::Unreadable(
            "the store version is missing".into(),
        ));
    }
    // Asked by name: a query that fails may do so for reasons of its own.
    let own = "SELECT count(*) FROM sqlite_schema WHERE type='table' \
               AND name IN ('store__namespaces','store__migrations','store__engines')";
    if engine::integer(connection, own, &[])? != Some(3) {
        return Err(EngineError::Unreadable(
            "the store's own tables are missing".into(),
        ));
    }
    Ok(())
}

/// Make an empty database under a temporary name and put it in place whole.
pub(crate) fn create(layout: &Layout) -> Result<(), EngineError> {
    let draft = beside(&layout.main(), ".new");
    snapshots::discard(&draft)?;
    drop(files::private_file(&draft, Create::New)?);
    {
        let database = Database::open(&draft, Mode::Private)?;
        let connection = database.connect()?;
        engine::run(&connection, "PRAGMA synchronous=FULL", &[], None)?;
        engine::run(&connection, "BEGIN IMMEDIATE", &[], None)?;
        engine::run_script(&connection, SCHEMA, None, |_| Ok(()))?;
        engine::run(
            &connection,
            &format!("PRAGMA application_id={APPLICATION_ID}"),
            &[],
            None,
        )?;
        engine::run(
            &connection,
            &format!("PRAGMA user_version={VERSION}"),
            &[],
            None,
        )?;
        engine::run(&connection, "COMMIT", &[], None)?;
        engine::empty_log(&connection)?;
    }
    if fs::metadata(beside(&draft, "-wal")).is_ok_and(|log| log.len() > 0) {
        return Err(EngineError::Other("the new database kept a log".into()));
    }
    files::private_file(&draft, Create::Never)?.sync_all()?;
    files::rename_new(&draft, &layout.main())?;
    snapshots::discard(&draft)?;
    files::sync_directory(&layout.directory)?;
    Ok(())
}

/// Whether this is the version that wrote this file last.
pub(crate) fn knows_engine(connection: &Connection, version: &str) -> Result<bool, EngineError> {
    let last = engine::run(
        connection,
        "SELECT version FROM store__engines ORDER BY id DESC LIMIT 1",
        &[],
        None,
    )?;
    let known = last.rows.first().and_then(|row| row.first());
    Ok(matches!(known, Some(Value::Text(known)) if known == version))
}

/// Keep a history of the engine versions that wrote this file.
pub(crate) fn note_engine(connection: &Connection, version: &str) -> Result<(), EngineError> {
    engine::run(
        connection,
        "INSERT INTO store__engines(version, since_ms) VALUES (?1, ?2)",
        &[
            Value::Text(version.to_owned()),
            Value::Integer(files::now_ms()),
        ],
        None,
    )
    .map(drop)
}
