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
use nm_api::replies::{LogField, LogPage, LogRecord, LogValue};
use turso::{Connection, Value, params_from_iter};

use crate::error::{ErrorOperation, Rule, field_name};

/// "nmlg"
const APPLICATION_ID: i64 = 0x6e6d_6c67;
const SCHEMA_VERSION: i64 = 1;
const RETENTION_MS: i64 = 14 * 24 * 60 * 60 * 1000;
pub(crate) const MAX_ROWS: i64 = 200_000;
const PRUNE_INTERVAL_MS: i64 = 60 * 60 * 1000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// A page is one answer on the socket.
const MAX_PAGE_BYTES: usize = 900 * 1024;
const MAX_RECORD_BYTES: usize = 64 * 1024;
/// How many ids one step of a reading covers. In between, new records are written.
const STEP: i64 = 10_000;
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

impl Query {
    fn matches(&self, record: &Record) -> bool {
        if self.contains.is_empty() {
            return true;
        }
        let Record {
            target,
            message,
            fields,
            ..
        } = record;
        fold(&format!("{target} {message} {fields}")).contains(&self.contains)
    }
}

#[derive(Clone, Copy, Debug)]
enum From {
    /// The newest before this row.
    Before(i64),
    /// The oldest after this row.
    After(i64),
}

/// A page in the making: see [`LogStore::read_on`].
#[derive(Debug)]
pub(crate) struct Reading {
    query: Query,
    page: LogPage,
    bytes: usize,
    started: bool,
    done: bool,
}

impl Reading {
    pub(crate) fn new(query: Query) -> Self {
        Self {
            query,
            page: LogPage {
                records: Vec::new(),
                more: false,
                newest: 0,
            },
            bytes: 0,
            started: false,
            done: false,
        }
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    /// Oldest record first.
    pub(crate) fn into_page(mut self) -> LogPage {
        if matches!(self.query.from, From::Before(_)) {
            self.page.records.reverse();
        }
        self.page
    }

    /// False when the page is full, and the record is one of the next page.
    fn add(&mut self, record: LogRecord, bytes: usize) -> bool {
        self.bytes += bytes;
        self.page.more =
            self.page.records.len() == self.query.limit as usize || self.bytes > MAX_PAGE_BYTES;
        if !self.page.more {
            self.page.records.push(record);
        }
        !self.page.more
    }
}

impl TryFrom<LogsParams> for Query {
    type Error = crate::error::DomainError;

    fn try_from(params: LogsParams) -> std::result::Result<Self, Self::Error> {
        let refuse = |field, rule, message: String| {
            Self::Error::validation(ErrorOperation::Logs, field, rule, message)
        };
        if !(1..=MAX_LOG_RECORDS).contains(&params.limit) {
            let most = MAX_LOG_RECORDS.into();
            return Err(refuse(
                field_name!("limit"),
                Rule::Range { least: 1, most },
                format!("limit must be between 1 and {MAX_LOG_RECORDS}"),
            ));
        }
        let from = match (params.after, params.before) {
            (None, before) => From::Before(before.unwrap_or(i64::MAX)),
            (Some(after), None) => From::After(after),
            (Some(_), Some(_)) => {
                let other = field_name!("after");
                return Err(refuse(
                    field_name!("before"),
                    Rule::Against { other },
                    "after and before exclude each other".to_owned(),
                ));
            }
        };
        Ok(Self {
            since_ms: params.since_ms.unwrap_or(0),
            max_level: number(params.level),
            contains: fold(&params.contains.unwrap_or_default()),
            from,
            limit: params.limit,
        })
    }
}

/// For a comparison that ignores case, in every alphabet: `lower()` of the engine knows
/// ASCII only. Character by character, so that a text folds the same inside a longer one.
fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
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

pub(crate) fn level(number: i64) -> LogLevel {
    match number {
        ..=1 => LogLevel::Error,
        2 => LogLevel::Warn,
        3 => LogLevel::Info,
        4 => LogLevel::Debug,
        5.. => LogLevel::Trace,
    }
}

/// The record for a page, and its size there.
fn for_page(id: i64, record: Record) -> (LogRecord, usize) {
    let mut record = LogRecord {
        id,
        timestamp_ms: record.timestamp_ms,
        run_ms: record.run_ms,
        level: level(record.level),
        target: record.target,
        message: record.message,
        fields: fields(&record.fields),
        cut: false,
    };
    if size(&record) > MAX_RECORD_BYTES {
        record.cut = true;
        record.fields = Vec::new();
        let end = record.message.floor_char_boundary(CUT_MESSAGE_BYTES);
        record.message.truncate(end);
    }
    let bytes = size(&record);
    (record, bytes)
}

/// Not less than what it takes in an answer.
fn size(record: &LogRecord) -> usize {
    let fields = record.fields.iter().map(|field| {
        let (LogValue::Text(value) | LogValue::Other(value)) = &field.value;
        field.name.len() + value.len() + 24
    });
    128 + record.target.len() + record.message.len() + fields.sum::<usize>()
}

/// Out of the column, where they are the text of a JSON object.
pub(crate) fn fields(column: &str) -> Vec<LogField> {
    let fields: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(column).unwrap_or_default();
    fields
        .into_iter()
        .map(|(name, value)| LogField {
            name,
            value: match value {
                serde_json::Value::String(text) => LogValue::Text(text),
                other => LogValue::Other(other.to_string()),
            },
        })
        .collect()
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

    /// The first id in this order, found by the key and not by a look at every row; 0 for
    /// an empty log.
    async fn end(&self, order: &str) -> Result<i64> {
        let sql = format!("SELECT id FROM logs ORDER BY id {order} LIMIT 1");
        let mut rows = self.connection.query(sql, ()).await?;
        Ok(match rows.next().await? {
            Some(row) => row.get(0)?,
            None => 0,
        })
    }

    /// Looks at the next [`STEP`] ids for the page, matching or not, so that a filter
    /// without a match does not keep the writer from its work.
    pub(crate) async fn read_on(&self, reading: &mut Reading) -> Result<()> {
        let (first, last) = (self.end("ASC").await?, self.end("DESC").await?);
        let query = &reading.query;
        let (lowest, highest, order) = match query.from {
            From::After(row) => {
                let row = row.max(first - 1);
                let highest = last.min(row.saturating_add(STEP));
                (row.saturating_add(1), highest, "ASC")
            }
            From::Before(row) => {
                let row = row.min(last + 1);
                let lowest = first.max(row.saturating_sub(STEP));
                (lowest, row.saturating_sub(1), "DESC")
            }
        };
        let mut rows = self
            .connection
            .query(
                format!(
                    "SELECT id,{COLUMNS} FROM logs \
                     WHERE id BETWEEN ?1 AND ?2 AND timestamp_ms >= ?3 AND level <= ?4 \
                     ORDER BY id {order}"
                ),
                params_from_iter([
                    Value::Integer(lowest),
                    Value::Integer(highest),
                    Value::Integer(query.since_ms),
                    Value::Integer(query.max_level),
                ]),
            )
            .await?;
        let mut full = false;
        while let Some(row) = rows.next().await? {
            let record = Record {
                timestamp_ms: row.get(1)?,
                run_ms: row.get(2)?,
                level: row.get(3)?,
                target: row.get(4)?,
                message: row.get(5)?,
                fields: row.get(6)?,
            };
            if !reading.query.matches(&record) {
                continue;
            }
            let (record, bytes) = for_page(row.get(0)?, record);
            if !reading.add(record, bytes) {
                full = true;
                break;
            }
        }
        match &mut reading.query.from {
            From::After(row) => {
                *row = highest;
                reading.done = full || highest >= last;
                // The rest of a full page is looked at with the next one.
                let shown = reading.page.records.last().filter(|_| full);
                reading.page.newest = shown.map_or(highest, |it| it.id);
            }
            From::Before(row) => {
                *row = lowest;
                reading.done = full || lowest <= first;
                if !reading.started && lowest <= highest {
                    reading.page.newest = highest;
                }
            }
        }
        reading.started = true;
        Ok(())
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
    use super::{LogStore, MAX_ROWS, RETENTION_MS, Reading, Record, STEP, integer, sidecar};
    use nm_api::operations::Logs;
    use nm_api::params::{LogLevel, LogsParams};
    use nm_api::replies::{LogField, LogPage, LogValue};
    use shelllist_daemon_core::api::Call as _;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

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

    pub(crate) async fn page(store: &LogStore, params: LogsParams) -> LogPage {
        steps(store, params).await.0
    }

    /// The page, and in how many steps it was read.
    async fn steps(store: &LogStore, params: LogsParams) -> (LogPage, i64) {
        let mut reading = Reading::new(params.try_into().unwrap());
        let mut steps = 0;
        while !reading.is_done() {
            store.read_on(&mut reading).await.unwrap();
            steps += 1;
        }
        (reading.into_page(), steps)
    }

    /// The unoptimised engine needs minutes for all rows. The ids go as far with fewer, and a
    /// reading goes by the ids. These are enough to tell a look at every row from one at the
    /// key. The package is tested optimised, with every row.
    const ROWS: i64 = if cfg!(debug_assertions) {
        MAX_ROWS / 20
    } else {
        MAX_ROWS
    };

    /// Fills an empty log with ids up to the most rows it keeps.
    pub(crate) async fn fill(store: &LogStore) {
        const GAP: i64 = MAX_ROWS / ROWS;
        let columns = super::COLUMNS;
        let first = format!("INSERT INTO logs(id,{columns}) VALUES (?,1,1,3,'t','filler','{{}}')");
        store.connection.execute(first, [GAP]).await.unwrap();
        let copy = format!(
            "INSERT INTO logs(id,{columns}) SELECT id + ?,{columns} FROM logs WHERE id <= ?"
        );
        let mut rows = 1;
        while rows < ROWS {
            let more = rows.min(ROWS - rows);
            let range = [rows * GAP, more * GAP];
            store
                .connection
                .execute(copy.as_str(), range)
                .await
                .unwrap();
            rows += more;
        }
    }

    /// Follows a full log with a filter that nothing matches, as `debug logs --follow` does.
    #[tokio::test]
    async fn what_was_looked_at_without_a_match_is_not_looked_at_again() {
        let directory = Directory::new();
        let mut store = LogStore::open(&directory.database()).await.unwrap();
        fill(&store).await;
        let rare = |after| LogsParams {
            contains: Some("rare".into()),
            after,
            ..everything()
        };
        for from in [None, Some(0)] {
            let (page, steps) = steps(&store, rare(from)).await;
            assert_eq!((page.records.len(), page.more), (0, false));
            assert_eq!(
                (page.newest, steps),
                (MAX_ROWS, MAX_ROWS / STEP),
                "{from:?}"
            );
        }

        // The best of a few, because a busy machine can hold up any one of them. And no fixed
        // time, which would say something about one machine and one build only: a look for what
        // is new is compared with one look at every row, which cannot do without them.
        let mut every = Duration::MAX;
        for _ in 0..10 {
            let start = Instant::now();
            integer(&store.connection, "SELECT SUM(id) FROM logs")
                .await
                .unwrap();
            every = every.min(start.elapsed());
        }
        let mut again = Duration::MAX;
        for _ in 0..10 {
            let start = Instant::now();
            let (page, steps) = steps(&store, rare(Some(MAX_ROWS))).await;
            again = again.min(start.elapsed());
            assert_eq!((page.newest, steps), (MAX_ROWS, 1));
        }
        println!("a look for what is new: {again:?}, at every row: {every:?}");
        assert!(again < every, "{again:?}, and {every:?} for every row");

        store
            .append(&[record(2, 3, "a rare one"), record(3, 3, "filler")], 3)
            .await
            .unwrap();
        for from in [Some(MAX_ROWS), Some(0), None] {
            // A match on the other side of many steps is found all the same.
            let page = page(&store, rare(from)).await;
            assert_eq!(page.records.len(), 1, "{from:?}");
            assert_eq!(page.records[0].id, MAX_ROWS + 1);
            assert_eq!((page.newest, page.more), (MAX_ROWS + 2, false));
        }
    }

    #[tokio::test]
    async fn a_page_says_up_to_where_it_looked() {
        let directory = Directory::new();
        let mut store = LogStore::open(&directory.database()).await.unwrap();
        for (after, before) in [
            (None, None),
            (Some(0), None),
            (Some(7), None),
            (None, Some(7)),
        ] {
            let params = LogsParams {
                after,
                before,
                ..everything()
            };
            assert_eq!(page(&store, params).await.newest, 0, "nothing is there");
        }
        let written = [3, 5, 3, 5].map(|level| record(1, level, "it"));
        store.append(&written, 1).await.unwrap();
        type Case = (Option<i64>, Option<i64>, u32, i64);
        let cases: [Case; 11] = [
            (None, None, 500, 4),
            (None, None, 1, 4),
            (None, Some(4), 1, 3),
            (None, Some(1), 1, 0),
            (Some(0), None, 1, 1),
            (Some(0), None, 2, 4),
            (Some(3), None, 1, 4),
            (Some(4), None, 1, 4),
            // Of a log that is gone: these ids are not given yet.
            (Some(9), None, 1, 4),
            (Some(i64::MAX), None, 1, 4),
            (None, Some(i64::MIN), 1, 0),
        ];
        for (after, before, limit, newest) in cases {
            let params = LogsParams {
                level: LogLevel::Info,
                after,
                before,
                limit,
                ..everything()
            };
            let page = page(&store, params).await;
            assert_eq!(page.newest, newest, "{after:?} {before:?} {limit}");
        }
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
        let reason = LogField {
            name: "reason".into(),
            value: LogValue::Text("Manual".into()),
        };
        assert_eq!(first.fields, [reason]);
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
    async fn case_is_ignored_in_every_alphabet() {
        let directory = Directory::new();
        let mut store = LogStore::open(&directory.database()).await.unwrap();
        let written = [
            record(1, 3, "CAFÉ"),
            record(2, 3, "café"),
            Record {
                fields: r#"{"ssid":"Straße ΟΔΟΣ"}"#.into(),
                ..record(3, 3, "in a field")
            },
        ];
        store.append(&written, 1).await.unwrap();
        for (text, expected) in [
            ("CAFÉ", &["CAFÉ", "café"][..]),
            ("café", &["CAFÉ", "café"]),
            ("É", &["CAFÉ", "café"]),
            ("STRAßE", &["in a field"]),
            ("ΟΔΟΣ", &["in a field"]),
            ("οδο", &["in a field"]),
            // Another letter, not another case.
            ("cafe", &[]),
        ] {
            let mut params = everything();
            params.contains = Some(text.into());
            assert_eq!(messages(&store, params).await, expected, "{text}");
        }
    }

    #[tokio::test]
    async fn a_page_is_never_larger_than_an_answer_may_be() {
        let directory = Directory::new();
        let mut store = LogStore::open(&directory.database()).await.unwrap();
        let long = "x".repeat(200 * 1024);
        let mut written = vec![record(1, 3, &long); 60];
        written.push(Record {
            fields: format!(r#"{{"it":"{long}"}}"#),
            ..record(2, 3, "with fields")
        });
        store.append(&written, 1).await.unwrap();

        let mut params = everything();
        let mut seen = 0;
        loop {
            let page = page(&store, params.clone()).await;
            let bytes = Logs::write_answer(&Ok(page.clone())).unwrap().length();
            assert!(bytes < Logs::MOST_ANSWER, "{bytes}");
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
