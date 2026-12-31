//! The daemon's own log database: an embedded Turso file, no remote service.
//!
//! One running daemon owns the file. Nobody else opens it, also not to read: who wants
//! to see the log asks the daemon with `daemon.logs`. Nothing here repairs, resets or
//! deletes an unknown file.
use std::fs::{File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use nm_api::params::{LogLevel, LogsParams, MAX_LOG_RECORDS};
use nm_api::replies::{LogPage, LogRecord};
use turso::{Connection, Value, params_from_iter};

use crate::error::ErrorOperation;

/// "nmlg"
const APPLICATION_ID: i64 = 0x6e6d_6c67;
const SCHEMA_VERSION: i64 = 1;
const RETENTION_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const MAX_ROWS: i64 = 200_000;
const PRUNE_INTERVAL_MS: i64 = 60 * 60 * 1000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// A page is one line on the socket. These count its JSON text.
const MAX_PAGE_BYTES: usize = 900 * 1024;
const MAX_RECORD_BYTES: usize = 64 * 1024;
/// JSON writes a control character as six bytes.
const CUT_MESSAGE_BYTES: usize = 8 * 1024;
const COLUMNS: &str = "timestamp_ms,run_ms,level,target,message,fields";

/// One log event. `fields` is a JSON object, so values stay queryable.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Record {
    pub(crate) timestamp_ms: i64,
    /// When the daemon that wrote this started: tells restarts apart.
    pub(crate) run_ms: i64,
    /// 1 error, 2 warn, 3 info, 4 debug, 5 trace.
    pub(crate) level: i64,
    pub(crate) target: String,
    pub(crate) message: String,
    pub(crate) fields: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Query {
    since_ms: i64,
    max_level: i64,
    contains: String,
    from: From,
    limit: u32,
}

#[derive(Clone, Copy, Debug)]
enum From {
    /// The newest before this row.
    Before(i64),
    /// The oldest after this row.
    After(i64),
}

impl TryFrom<LogsParams> for Query {
    type Error = crate::error::DomainError;

    fn try_from(params: LogsParams) -> std::result::Result<Self, Self::Error> {
        let refuse = |message: String| Self::Error::validation(ErrorOperation::Logs, message);
        if !(1..=MAX_LOG_RECORDS).contains(&params.limit) {
            let message = format!("limit must be between 1 and {MAX_LOG_RECORDS}");
            return Err(refuse(message).with_detail("field", "limit"));
        }
        let from = match (params.after, params.before) {
            (None, before) => From::Before(before.unwrap_or(i64::MAX)),
            (Some(after), None) => From::After(after),
            (Some(_), Some(_)) => {
                let message = "after and before exclude each other".to_owned();
                return Err(refuse(message).with_detail("field", "before"));
            }
        };
        Ok(Self {
            since_ms: params.since_ms.unwrap_or(0),
            max_level: number(params.level),
            contains: params.contains.unwrap_or_default().to_lowercase(),
            from,
            limit: params.limit,
        })
    }
}

/// As the database keeps it.
pub(crate) fn number(level: LogLevel) -> i64 {
    match level {
        LogLevel::Error => 1,
        LogLevel::Warn => 2,
        LogLevel::Info => 3,
        LogLevel::Debug => 4,
        LogLevel::Trace => 5,
    }
}

fn level(number: i64) -> LogLevel {
    match number {
        ..=1 => LogLevel::Error,
        2 => LogLevel::Warn,
        3 => LogLevel::Info,
        4 => LogLevel::Debug,
        5.. => LogLevel::Trace,
    }
}

/// The record for a page, and the length of its JSON.
fn for_page(id: i64, record: Record) -> Result<(LogRecord, usize)> {
    let mut record = LogRecord {
        id,
        timestamp_ms: record.timestamp_ms,
        run_ms: record.run_ms,
        level: level(record.level),
        target: record.target,
        message: record.message,
        fields: serde_json::from_str(&record.fields).unwrap_or(serde_json::Value::Null),
        cut: false,
    };
    let mut bytes = serde_json::to_string(&record)?.len();
    if bytes > MAX_RECORD_BYTES {
        record.cut = true;
        record.fields = serde_json::json!({});
        let end = record.message.floor_char_boundary(CUT_MESSAGE_BYTES);
        record.message.truncate(end);
        bytes = serde_json::to_string(&record)?.len();
    }
    Ok((record, bytes))
}

pub(crate) struct LogStore {
    connection: Connection,
    _database: turso::Database,
    path: PathBuf,
    last_prune_ms: Option<i64>,
    // Released after the connection above has been dropped.
    _ownership: File,
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Logs name networks and devices: owner-only, never through a link.
fn private_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == rustix::process::geteuid().as_raw()
            && metadata.nlink() == 1,
        "unsafe log database file {}",
        path.display()
    );
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

async fn connect(path: &Path) -> Result<(turso::Database, Connection)> {
    let database = turso::Builder::new_local(path.to_str().context("non-UTF-8 log database path")?)
        .with_io(turso::IoBackend::Syscall)
        .experimental_multiprocess_wal(true)
        .build()
        .await?;
    let connection = database.connect()?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    Ok((database, connection))
}

async fn integer(connection: &Connection, sql: &str) -> Result<i64> {
    Ok(connection
        .query(sql, ())
        .await?
        .next()
        .await?
        .context("missing database scalar")?
        .get(0)?)
}

async fn check_identity(connection: &Connection) -> Result<()> {
    ensure!(
        integer(connection, "PRAGMA application_id").await? == APPLICATION_ID
            && integer(connection, "PRAGMA user_version").await? == SCHEMA_VERSION,
        "not a version {SCHEMA_VERSION} nm-daemon log database"
    );
    Ok(())
}

impl LogStore {
    pub(crate) async fn open(path: &Path) -> Result<Self> {
        crate::cache::create_private_dir_all(path.parent().context("log database directory")?)?;
        let ownership = private_file(&sidecar(path, ".lock"))?;
        ownership
            .try_lock()
            .context("another nm-daemon owns the log database")?;
        private_file(path)?;
        let (database, connection) = connect(path).await?;
        let store = Self {
            connection,
            _database: database,
            path: path.to_owned(),
            last_prune_ms: None,
            _ownership: ownership,
        };
        // Losing the last second of logs in a power cut is fine; fsync on every
        // batch is not worth the wakeups.
        store
            .connection
            .execute_batch("PRAGMA synchronous=NORMAL; PRAGMA cache_size=-1024;")
            .await?;
        if integer(&store.connection, "SELECT COUNT(*) FROM sqlite_schema").await? == 0 {
            store
                .transaction(store.connection.execute_batch(format!(
                    "CREATE TABLE logs (\
                       id INTEGER PRIMARY KEY, timestamp_ms INTEGER NOT NULL, \
                       run_ms INTEGER NOT NULL, level INTEGER NOT NULL, \
                       target TEXT NOT NULL, message TEXT NOT NULL, fields TEXT NOT NULL) STRICT; \
                     CREATE INDEX logs_timestamp ON logs(timestamp_ms); \
                     PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={SCHEMA_VERSION};"
                )))
                .await?;
        }
        check_identity(&store.connection).await?;
        store.protect_sidecars()?;
        Ok(store)
    }

    async fn transaction<T, E: Into<anyhow::Error>>(
        &self,
        body: impl Future<Output = std::result::Result<T, E>>,
    ) -> Result<T> {
        self.connection.execute("BEGIN IMMEDIATE", ()).await?;
        let result = match body.await {
            Ok(value) => self
                .connection
                .execute("COMMIT", ())
                .await
                .map(|_| value)
                .map_err(Into::into),
            Err(error) => Err(error.into()),
        };
        if result.is_err() {
            let _ = self.connection.execute("ROLLBACK", ()).await;
        }
        result
    }

    /// Store a batch atomically, and drop expired rows about once an hour.
    pub(crate) async fn append(&mut self, records: &[Record], now_ms: i64) -> Result<()> {
        let prune = self
            .last_prune_ms
            .is_none_or(|last| now_ms < last || now_ms - last >= PRUNE_INTERVAL_MS);
        self.transaction(async {
            for record in records {
                self.connection
                    .execute(
                        format!("INSERT INTO logs({COLUMNS}) VALUES (?,?,?,?,?,?)"),
                        params_from_iter([
                            Value::Integer(record.timestamp_ms),
                            Value::Integer(record.run_ms),
                            Value::Integer(record.level),
                            Value::Text(record.target.clone()),
                            Value::Text(record.message.clone()),
                            Value::Text(record.fields.clone()),
                        ]),
                    )
                    .await?;
            }
            if prune {
                self.connection
                    .execute(
                        "DELETE FROM logs WHERE timestamp_ms < ?",
                        [now_ms - RETENTION_MS],
                    )
                    .await?;
                self.connection
                    .execute(
                        "DELETE FROM logs WHERE id <= (SELECT MAX(id) FROM logs) - ?",
                        [MAX_ROWS],
                    )
                    .await?;
            }
            Ok::<_, turso::Error>(())
        })
        .await?;
        if prune {
            self.last_prune_ms = Some(now_ms);
        }
        self.protect_sidecars()
    }

    /// One page, oldest record first.
    pub(crate) async fn read(&self, query: &Query) -> Result<LogPage> {
        let (compare, order, row) = match query.from {
            From::Before(row) => ("<", "DESC", row),
            From::After(row) => (">", "ASC", row),
        };
        // instr() takes the text literally: no wildcard surprises.
        let mut rows = self
            .connection
            .query(
                format!(
                    "SELECT id,{COLUMNS} FROM logs \
                     WHERE id {compare} ?1 AND timestamp_ms >= ?2 AND level <= ?3 \
                       AND (?4 = '' OR instr(lower(target || ' ' || message || ' ' || fields), ?4) > 0) \
                     ORDER BY id {order} LIMIT ?5"
                ),
                params_from_iter([
                    Value::Integer(row),
                    Value::Integer(query.since_ms),
                    Value::Integer(query.max_level),
                    Value::Text(query.contains.clone()),
                    // One more than asked for tells whether there are more.
                    Value::Integer(i64::from(query.limit) + 1),
                ]),
            )
            .await?;
        let mut page = LogPage {
            records: Vec::new(),
            more: false,
        };
        let mut bytes = 0;
        while let Some(row) = rows.next().await? {
            let record = Record {
                timestamp_ms: row.get(1)?,
                run_ms: row.get(2)?,
                level: row.get(3)?,
                target: row.get(4)?,
                message: row.get(5)?,
                fields: row.get(6)?,
            };
            let (record, length) = for_page(row.get(0)?, record)?;
            bytes += length;
            page.more = page.records.len() == query.limit as usize || bytes > MAX_PAGE_BYTES;
            if page.more {
                break;
            }
            page.records.push(record);
        }
        if matches!(query.from, From::Before(_)) {
            page.records.reverse();
        }
        Ok(page)
    }

    /// Fold the WAL into the database on a clean exit.
    pub(crate) async fn checkpoint(&self) -> Result<()> {
        let mut rows = self
            .connection
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await?;
        while rows.next().await?.is_some() {}
        Ok(())
    }

    fn protect_sidecars(&self) -> Result<()> {
        for suffix in ["-wal", "-shm", "-tshm"] {
            let path = sidecar(&self.path, suffix);
            if path.symlink_metadata().is_ok() {
                private_file(&path)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{LogStore, MAX_PAGE_BYTES, MAX_ROWS, RETENTION_MS, Record, sidecar};
    use nm_api::params::{LogLevel, LogsParams};
    use nm_api::replies::LogPage;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    pub(crate) struct Directory(pub(crate) PathBuf);
    impl Directory {
        pub(crate) fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "nm-daemon-logs-{}",
                crate::random::random_uuid_v4().unwrap()
            )))
        }
        pub(crate) fn database(&self) -> PathBuf {
            self.0.join("logs.db")
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn record(timestamp_ms: i64, level: i64, message: &str) -> Record {
        Record {
            timestamp_ms,
            run_ms: 1,
            level,
            target: "nm_daemon::portal".into(),
            message: message.into(),
            fields: r#"{"reason":"Manual"}"#.into(),
        }
    }

    pub(crate) fn everything() -> LogsParams {
        LogsParams {
            level: LogLevel::Trace,
            limit: 500,
            ..Default::default()
        }
    }

    async fn page(store: &LogStore, params: LogsParams) -> LogPage {
        store.read(&params.try_into().unwrap()).await.unwrap()
    }

    async fn messages(store: &LogStore, params: LogsParams) -> Vec<String> {
        let page = page(store, params).await;
        page.records.into_iter().map(|it| it.message).collect()
    }

    #[tokio::test]
    async fn a_page_has_what_was_asked_for_and_says_what_is_beyond_it() {
        let directory = Directory::new();
        let path = directory.database();
        let mut store = LogStore::open(&path).await.unwrap();
        assert!(LogStore::open(&path).await.is_err(), "one owner at a time");
        assert_eq!(messages(&store, everything()).await, [""; 0]);
        let written = [
            record(1000, 3, "first"),
            record(2000, 2, "100% sure"),
            record(3000, 4, "last"),
        ];
        store.append(&written, 3000).await.unwrap();
        let all = page(&store, everything()).await;
        assert!(!all.more);
        let first = &all.records[0];
        assert_eq!((first.level, first.cut), (LogLevel::Info, false));
        assert_eq!(first.fields, serde_json::json!({"reason": "Manual"}));
        let ids = all.records.iter().map(|it| it.id).collect::<Vec<_>>();

        let all = &["first", "100% sure", "last"][..];
        type Change = fn(&mut LogsParams, &[i64]);
        let cases: [(Change, &[&str], bool); 11] = [
            (|_, _| {}, all, false),
            (|it, _| it.since_ms = Some(2000), &all[1..], false),
            (|it, _| it.level = LogLevel::Warn, &all[1..2], false),
            (|it, _| it.limit = 1, &all[2..], true),
            (|it, _| it.limit = 3, all, false),
            (|it, _| it.contains = Some("0% S".into()), &all[1..2], false),
            (|it, _| it.contains = Some("manual".into()), all, false),
            (|it, _| it.contains = Some("%%".into()), &[], false),
            (|it, ids| it.after = Some(ids[0]), &all[1..], false),
            (
                |it, ids| (it.after, it.limit) = (Some(ids[0]), 1),
                &all[1..2],
                true,
            ),
            (
                |it, ids| (it.before, it.limit) = (Some(ids[2]), 1),
                &all[1..2],
                true,
            ),
        ];
        for (index, (change, expected, more)) in cases.into_iter().enumerate() {
            let mut params = everything();
            change(&mut params, &ids);
            let page = page(&store, params).await;
            let messages: Vec<_> = page.records.iter().map(|it| it.message.as_str()).collect();
            assert_eq!((messages, page.more), (expected.to_vec(), more), "{index}");
        }
        for file in [
            path.clone(),
            sidecar(&path, ".lock"),
            sidecar(&path, "-wal"),
        ] {
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{}", file.display());
        }
    }

    #[tokio::test]
    async fn a_page_is_never_larger_than_a_line_may_be() {
        let directory = Directory::new();
        let mut store = LogStore::open(&directory.database()).await.unwrap();
        // The worst that JSON makes of a text: six bytes for each.
        let long = "\u{1}".repeat(200 * 1024);
        let mut written = vec![record(1, 3, &long); 60];
        written.push(Record {
            fields: serde_json::json!({ "it": long }).to_string(),
            ..record(2, 3, "with fields")
        });
        store.append(&written, 1).await.unwrap();

        let mut params = everything();
        let mut seen = 0;
        loop {
            let page = page(&store, params.clone()).await;
            let bytes = serde_json::to_string(&page).unwrap().len();
            assert!(bytes < MAX_PAGE_BYTES + 1024, "{bytes}");
            assert!(page.records.iter().all(|it| it.cut));
            seen += page.records.len();
            params.before = page.records.first().map(|it| it.id);
            if !page.more {
                break;
            }
        }
        assert_eq!(seen, written.len());
    }

    #[test]
    fn parameters_without_a_meaning_are_refused() {
        for (limit, after, before) in [(0, None, None), (501, None, None), (1, Some(1), Some(2))] {
            let params = LogsParams {
                limit,
                after,
                before,
                ..everything()
            };
            assert!(super::Query::try_from(params).is_err());
        }
    }

    #[tokio::test]
    async fn logs_survive_a_restart_until_they_expire() {
        let directory = Directory::new();
        let path = directory.database();
        let now = RETENTION_MS + 10_000;
        let mut store = LogStore::open(&path).await.unwrap();
        store
            .append(&[record(1, 3, "old"), record(now, 3, "new")], 1)
            .await
            .unwrap();
        store.checkpoint().await.unwrap();
        drop(store);

        let mut store = LogStore::open(&path).await.unwrap();
        assert_eq!(messages(&store, everything()).await, ["old", "new"]);
        store.append(&[], now).await.unwrap();
        assert_eq!(messages(&store, everything()).await, ["new"]);

        // The row cap holds whatever the timestamps say.
        store
            .connection
            .execute("UPDATE logs SET id = id + ?", [MAX_ROWS])
            .await
            .unwrap();
        store
            .connection
            .execute("INSERT INTO logs VALUES (1,?,1,3,'t','capped','{}')", [now])
            .await
            .unwrap();
        store.last_prune_ms = None;
        store.append(&[], now).await.unwrap();
        assert_eq!(messages(&store, everything()).await, ["new"]);
    }

    #[tokio::test]
    async fn a_file_that_is_not_ours_is_refused_and_left_alone() {
        let directory = Directory::new();
        let path = directory.database();
        std::fs::create_dir_all(&directory.0).unwrap();
        std::fs::write(&path, b"somebody else's notes").unwrap();
        assert!(LogStore::open(&path).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"somebody else's notes");

        let link = directory.0.join("link.db");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(LogStore::open(&link).await.is_err());
    }
}
