//! Where log events go. The daemon stores its own in its log database; one-shot
//! commands and an explicitly requested file use plain text.
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use futures::executor::block_on;
use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::EnvFilter;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use nm_api::params::{LogLevel, LogsParams};
use nm_api::refusals::NoLogs;
use nm_api::replies::{LogField, LogPage, LogRecord, LogValue};
use shelllist_daemon_tokio::frames::say;

use crate::log_store::{LogStore, Query, Reading, Record};

/// Records waiting for the writer. Logging never blocks the daemon: beyond this
/// they are counted and dropped.
const QUEUE: usize = 4096;
const BATCH: usize = 512;
const BATCH_WAIT: Duration = Duration::from_secs(1);
/// For a page of the log. A busy disk can take a while.
const READ_WAIT: Duration = Duration::from_secs(20);
/// Between two looks whether a full queue has room.
const ROOM_WAIT: Duration = Duration::from_millis(10);

enum Message {
    Record(Record),
    Read(Ask),
    Stop,
}

/// One step of a reading. The writer does it only while somebody waits for it.
struct Ask {
    reading: Reading,
    until: Instant,
    reply: SyncSender<Result<Reading>>,
}

/// Writes out what is still queued when dropped.
pub struct LogGuard {
    sender: SyncSender<Message>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Stop);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl LogGuard {
    /// To read what is written.
    pub fn logs(&self) -> Logs {
        Logs(self.sender.clone())
    }
}

/// Reads the log through the one thread that owns its database.
#[derive(Clone, Debug)]
pub struct Logs(SyncSender<Message>);

impl Logs {
    /// Waits for the page, which also has what was logged just before.
    pub(crate) fn read(&self, params: LogsParams) -> Result<LogPage> {
        self.read_until(params, Instant::now() + READ_WAIT)
    }

    /// The writer has the records of between two steps in its queue first, so a long
    /// reading does not make it drop any.
    fn read_until(&self, params: LogsParams, until: Instant) -> Result<LogPage> {
        let mut reading = Reading::new(Query::try_from(params)?);
        while !reading.is_done() {
            let (reply, answer) = sync_channel(1);
            self.ask(Ask {
                reading,
                until,
                reply,
            })?;
            reading = answer
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .context("wait for the log database")??;
        }
        Ok(reading.into_page())
    }

    fn ask(&self, ask: Ask) -> Result<()> {
        let until = ask.until;
        let mut message = Message::Read(ask);
        loop {
            match self.0.try_send(message) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => return Err(anyhow!("the log has ended")),
                Err(TrySendError::Full(_)) if Instant::now() >= until => {
                    return Err(anyhow!("the log database is too busy"));
                }
                Err(TrySendError::Full(back)) => message = back,
            }
            std::thread::sleep(ROOM_WAIT);
        }
    }
}

/// Why there is no log to read: it goes into a text file, or nobody keeps one.
pub(crate) fn no_logs(file: Option<&Path>) -> anyhow::Error {
    let message = match file {
        Some(file) => format!("This daemon writes its log to {}", file.display()),
        None => "This daemon keeps no log".to_owned(),
    };
    let why = match file {
        Some(file) => NoLogs::InFile(file.display().to_string()),
        None => NoLogs::NotKept,
    };
    say(why, message)
}

pub(crate) struct StoreLayer {
    sender: SyncSender<Message>,
    dropped: Arc<AtomicU64>,
    run_ms: i64,
    /// The database engine logs too. Storing that would never end.
    writer: ThreadId,
}

impl<S: Subscriber> Layer<S> for StoreLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if std::thread::current().id() == self.writer {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let record = Record {
            timestamp_ms: now_ms(),
            run_ms: self.run_ms,
            level: level_number(*event.metadata().level()),
            target: event.metadata().target().to_owned(),
            message: fields.message,
            fields: Value::Object(fields.values).to_string(),
        };
        if self.sender.try_send(Message::Record(record)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct Fields {
    message: String,
    values: Map<String, Value>,
}

impl Fields {
    fn insert(&mut self, field: &Field, value: impl Into<Value>) {
        self.values.insert(field.name().to_owned(), value.into());
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.insert(field, format!("{value:?}"));
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_owned();
        } else {
            self.insert(field, value);
        }
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.insert(field, value);
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.insert(field, value);
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.insert(field, value);
    }
    fn record_u128(&mut self, field: &Field, value: u128) {
        self.insert(field, u64::try_from(value).unwrap_or(u64::MAX));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.insert(field, value);
    }
}

/// The database, or the text file once the database cannot be used.
enum Sink {
    Store(LogStore),
    File(Option<File>),
}

impl Sink {
    fn open(database: &Path, fallback: &Path) -> Self {
        match block_on(LogStore::open(database)) {
            Ok(store) => Self::Store(store),
            Err(error) => Self::fall_back(&error, database, fallback),
        }
    }

    fn fall_back(error: &anyhow::Error, database: &Path, fallback: &Path) -> Self {
        tracing::warn!(
            error = %format!("{error:#}"),
            database = %database.display(),
            file = %fallback.display(),
            "log database unavailable; logging to a file until the next start"
        );
        Self::File(open_default_log_file(fallback).ok())
    }

    fn read_on(&self, mut reading: Reading, fallback: &Path) -> Result<Reading> {
        match self {
            Self::Store(store) => block_on(store.read_on(&mut reading)).map(|()| reading),
            Self::File(_) => Err(no_logs(Some(fallback))),
        }
    }

    fn write(&mut self, records: &[Record], database: &Path, fallback: &Path) {
        if let Self::Store(store) = self {
            match block_on(store.append(records, now_ms())) {
                Ok(()) => return,
                Err(error) => *self = Self::fall_back(&error, database, fallback),
            }
        }
        if let Self::File(Some(file)) = self {
            for record in records {
                let _ = writeln!(file, "{}", format_record(record));
            }
        }
    }
}

fn write_records(
    receiver: &Receiver<Message>,
    dropped: &AtomicU64,
    run_ms: i64,
    database: &Path,
    fallback: &Path,
) {
    let mut sink = Sink::open(database, fallback);
    let mut stopping = false;
    while !stopping {
        let mut batch = Vec::new();
        let mut asked = None;
        let mut deadline = None;
        loop {
            // Sleep until something happens, then briefly collect what follows.
            let message = match deadline {
                None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(deadline) => receiver.recv_timeout(Instant::saturating_duration_since(
                    &deadline,
                    Instant::now(),
                )),
            };
            match message {
                Ok(Message::Record(record)) => batch.push(record),
                Ok(Message::Read(ask)) => {
                    asked = Some(ask);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    stopping = true;
                    break;
                }
            }
            if batch.len() >= BATCH {
                break;
            }
            deadline.get_or_insert_with(|| Instant::now() + BATCH_WAIT);
        }
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            batch.push(Record {
                timestamp_ms: now_ms(),
                run_ms,
                level: level_number(Level::WARN),
                target: module_path!().to_owned(),
                message: "log queue was full; records were dropped".to_owned(),
                fields: Value::from(Map::from_iter([("count".to_owned(), lost.into())]))
                    .to_string(),
            });
        }
        if !batch.is_empty() {
            sink.write(&batch, database, fallback);
        }
        if let Some(ask) = asked.filter(|ask| Instant::now() < ask.until) {
            let _ = ask.reply.send(sink.read_on(ask.reading, fallback));
        }
    }
    if let Sink::Store(store) = sink
        && let Err(error) = block_on(store.checkpoint())
    {
        tracing::warn!(error = %format!("{error:#}"), "log database checkpoint failed");
    }
}

/// The database is opened by the writer, which reads for others too.
pub(crate) fn store_layer(database: PathBuf, fallback: PathBuf) -> Result<(StoreLayer, LogGuard)> {
    let (sender, receiver) = sync_channel(QUEUE);
    let dropped = Arc::new(AtomicU64::new(0));
    let run_ms = now_ms();
    let writer = std::thread::Builder::new()
        .name("log-writer".into())
        .spawn({
            let dropped = Arc::clone(&dropped);
            move || write_records(&receiver, &dropped, run_ms, &database, &fallback)
        })
        .context("start log writer")?;
    let layer = StoreLayer {
        sender: sender.clone(),
        dropped,
        run_ms,
        writer: writer.thread().id(),
    };
    let guard = LogGuard {
        sender,
        writer: Some(writer),
    };
    Ok((layer, guard))
}

/// Keep the returned guard until the process is done logging.
///
/// `NM_DAEMON_LOG` and `NM_DAEMON_STDERR_LOG` choose what is logged.
pub fn init(verbose: u8, config: &crate::Config, daemon: bool) -> Result<Option<LogGuard>> {
    let requested = config.log_file.clone();
    let filter = |variable, directive: &str| {
        EnvFilter::try_from_env(variable).unwrap_or_else(|_| EnvFilter::new(directive))
    };
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_ansi(false)
        .with_filter(filter("NM_DAEMON_STDERR_LOG", stderr_directive(verbose)));
    let detailed = filter("NM_DAEMON_LOG", detailed_directive(verbose));
    let registry = tracing_subscriber::registry().with(stderr_layer);

    let (path, guard) = if daemon && requested.is_none() {
        let path = config.log_database();
        let (layer, guard) = store_layer(path.clone(), config.default_log_file())?;
        registry.with(layer.with_filter(detailed)).try_init()?;
        (path, Some(guard))
    } else {
        let (path, file) = match requested {
            Some(path) => {
                if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
                    crate::cache::create_private_dir_all(parent)?;
                }
                let file = open_log_file(&path)?;
                (path, file)
            }
            None => {
                let path = config.default_log_file();
                let file = open_default_log_file(&path)?;
                (path, file)
            }
        };
        let layer = tracing_subscriber::fmt::layer()
            .with_writer(Arc::new(file))
            .with_ansi(false);
        registry.with(layer.with_filter(detailed)).try_init()?;
        (path, None)
    };
    tracing::info!(path = %path.display(), version = env!("CARGO_PKG_VERSION"), pid = std::process::id(), "logging initialized");
    Ok(guard)
}

fn open_default_log_file(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        crate::cache::create_private_dir_all(parent)?;
    }
    open_log_file(path)
}

fn open_log_file(path: &Path) -> Result<File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    crate::cache::reject_symlink_file(path, "log file")?;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("open log file {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("chmod 0600 {}", path.display()))?;
    Ok(file)
}

fn stderr_directive(verbose: u8) -> &'static str {
    match verbose {
        0 => "warn",
        1 => "info",
        _ => "debug,turso=warn",
    }
}

fn detailed_directive(verbose: u8) -> &'static str {
    match verbose {
        0 | 1 => "nm_daemon=debug,warn",
        _ => "debug,turso=warn",
    }
}

fn now_ms() -> i64 {
    i64::try_from(crate::cache::now_ms()).unwrap_or(i64::MAX)
}

fn level_number(level: Level) -> i64 {
    match level {
        Level::ERROR => 1,
        Level::WARN => 2,
        Level::INFO => 3,
        Level::DEBUG => 4,
        Level::TRACE => 5,
    }
}

/// One text line, in the format of the plain log file.
fn format_record(record: &Record) -> String {
    format_line(
        record.timestamp_ms,
        crate::log_store::level(record.level),
        &record.target,
        &record.message,
        &crate::log_store::fields(&record.fields),
    )
}

/// One text line of a record that the daemon gave.
pub(crate) fn format_log(record: &LogRecord) -> String {
    format_line(
        record.timestamp_ms,
        record.level,
        &record.target,
        &record.message,
        &record.fields,
    )
}

fn format_line(
    timestamp_ms: i64,
    level: LogLevel,
    target: &str,
    message: &str,
    fields: &[LogField],
) -> String {
    let level = match level {
        LogLevel::Error => "ERROR",
        LogLevel::Warn => "WARN",
        LogLevel::Info => "INFO",
        LogLevel::Debug => "DEBUG",
        LogLevel::Trace => "TRACE",
    };
    let time = format_timestamp(timestamp_ms);
    let mut line = format!("{time} {level:>5} {target}: {message}");
    for LogField { name, value } in fields {
        let _ = match value {
            LogValue::Text(text) => write!(line, " {name}={text:?}"),
            LogValue::Other(value) => write!(line, " {name}={value}"),
        };
    }
    // One record, one line, whatever a network calls itself.
    line.replace(['\n', '\r'], " ")
}

/// UTC, RFC 3339. Days to a civil date as in Howard Hinnant's `civil_from_days`.
fn format_timestamp(timestamp_ms: i64) -> String {
    let (days, ms) = (
        timestamp_ms.div_euclid(86_400_000),
        timestamp_ms.rem_euclid(86_400_000),
    );
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Ask, BATCH, Logs, Message, QUEUE, Reading, format_record, format_timestamp, store_layer,
    };
    use crate::log_store::tests::{Directory, everything, fill, page};
    use crate::log_store::{LogStore, MAX_ROWS, Record};
    use futures::executor::block_on;
    use nm_api::params::{LogLevel, LogsParams};
    use nm_api::replies::{LogField, LogRecord, LogValue};
    use std::sync::mpsc::sync_channel;
    use std::time::{Duration, Instant};
    use tracing_subscriber::layer::SubscriberExt;

    fn stored(directory: &Directory) -> Vec<LogRecord> {
        let store = block_on(LogStore::open(&directory.database())).unwrap();
        let mut params = everything();
        params.after = Some(0);
        block_on(page(&store, params)).records
    }

    #[test]
    fn a_page_has_what_was_logged_just_before() {
        let directory = Directory::new();
        let fallback = directory.0.join("fallback.log");
        let (layer, guard) = store_layer(directory.database(), fallback).unwrap();
        let logs = guard.logs();
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            for expected in 1..4 {
                tracing::info!("said");
                let page = logs.read(everything()).unwrap();
                assert_eq!(page.records.len(), expected);
            }
        });
        drop(guard);
        assert!(logs.read(everything()).is_err(), "it has ended");
    }

    /// A record that is logged while somebody reads a full log does not wait for the end of
    /// the reading.
    #[test]
    fn between_two_steps_of_a_reading_the_queue_is_written() {
        let directory = Directory::new();
        block_on(async { fill(&LogStore::open(&directory.database()).await.unwrap()).await });
        let fallback = directory.0.join("fallback.log");
        let (layer, guard) = store_layer(directory.database(), fallback).unwrap();
        let step = |reading| {
            let (reply, answer) = sync_channel(1);
            let until = Instant::now() + super::READ_WAIT;
            let ask = Ask {
                reading,
                until,
                reply,
            };
            guard.sender.send(Message::Read(ask)).unwrap();
            answer
        };
        let all = LogsParams {
            contains: Some("no such text".into()),
            after: Some(0),
            ..everything()
        };
        let answer = step(Reading::new(all.try_into().unwrap()));
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            tracing::info!("new");
        });
        let mut reading = answer.recv().unwrap().unwrap();
        assert!(!reading.is_done(), "one step for the whole log");
        while !reading.is_done() {
            reading = step(reading).recv().unwrap().unwrap();
        }
        assert_eq!(reading.into_page().newest, MAX_ROWS + 1);
    }

    /// The records come no faster than the writer can take them; see the test above for why
    /// a long reading does not hold it up.
    #[test]
    fn a_full_log_is_read_in_time_while_many_records_come() {
        let directory = Directory::new();
        block_on(async { fill(&LogStore::open(&directory.database()).await.unwrap()).await });
        let fallback = directory.0.join("fallback.log");
        let (layer, guard) = store_layer(directory.database(), fallback).unwrap();
        let logs = guard.logs();
        let nothing = || LogsParams {
            contains: Some("no such text".into()),
            after: Some(0),
            ..everything()
        };
        // More than the queue holds, during as many readings as there is time for.
        let written = 2 * i64::try_from(QUEUE).unwrap();
        let reader = std::thread::spawn({
            let logs = logs.clone();
            move || {
                let mut slowest = Duration::ZERO;
                loop {
                    let start = Instant::now();
                    let page = logs.read(nothing()).unwrap();
                    slowest = slowest.max(start.elapsed());
                    if page.newest >= MAX_ROWS + written {
                        return slowest;
                    }
                }
            }
        });
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            for index in 0..written {
                tracing::info!(index, "new");
                // No faster than the writer, which is slow without optimisation: a page
                // comes after what was logged before it.
                if index % 1024 == 0 {
                    logs.read(everything()).unwrap();
                }
            }
        });
        let slowest = reader.join().unwrap();
        assert!(slowest < super::READ_WAIT, "{slowest:?}");
        let lost = LogsParams {
            contains: Some("records were dropped".into()),
            ..everything()
        };
        assert_eq!(logs.read(lost).unwrap().records, []);
    }

    #[test]
    fn nothing_is_read_for_a_caller_that_has_given_up() {
        let directory = Directory::new();
        let fallback = directory.0.join("fallback.log");
        let (_layer, guard) = store_layer(directory.database(), fallback).unwrap();
        let (reply, answer) = sync_channel(1);
        let late = Ask {
            reading: Reading::new(everything().try_into().unwrap()),
            until: Instant::now(),
            reply,
        };
        guard.sender.send(Message::Read(late)).unwrap();
        assert!(answer.recv().is_err(), "it was read all the same");
        assert!(guard.logs().read(everything()).is_ok());
    }

    #[test]
    fn a_full_queue_holds_a_caller_only_until_its_time_is_over() {
        let (sender, _receiver) = sync_channel(1);
        sender.send(Message::Stop).unwrap();
        let until = Instant::now() + Duration::from_millis(50);
        let error = Logs(sender).read_until(everything(), until).unwrap_err();
        assert_eq!(error.to_string(), "the log database is too busy");
    }

    #[test]
    fn events_are_stored_with_typed_fields_before_the_guard_is_gone() {
        let directory = Directory::new();
        let (layer, guard) =
            store_layer(directory.database(), directory.0.join("fallback.log")).unwrap();
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(ssid = %"Cafe", elapsed_ms = 12_u128, full = false, missing = None::<&str>, "slow {}", "link");
            for index in 0..BATCH {
                tracing::debug!(index, "filler");
            }
        });
        drop(guard);

        let records = stored(&directory);
        // A page has fewer than were written.
        assert_eq!(records.len(), 500);
        const { assert!(BATCH > 500) };
        let first = &records[0];
        assert_eq!(first.message, "slow link");
        assert_eq!(first.level, LogLevel::Warn);
        assert_eq!(first.target, module_path!());
        let field = |name: &str, value| LogField {
            name: name.into(),
            value,
        };
        let fields = [
            field("elapsed_ms", LogValue::Other("12".into())),
            field("full", LogValue::Other("false".into())),
            field("ssid", LogValue::Text("Cafe".into())),
        ];
        assert_eq!(first.fields, fields);
        assert!(!directory.0.join("fallback.log").exists());
    }

    #[test]
    fn a_database_that_cannot_be_used_leaves_the_records_in_the_file() {
        let directory = Directory::new();
        std::fs::create_dir_all(&directory.0).unwrap();
        std::fs::write(directory.database(), b"not a database").unwrap();
        let fallback = directory.0.join("run").join("fallback.log");
        let (layer, guard) = store_layer(directory.database(), fallback.clone()).unwrap();
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || tracing::info!(count = 3, "kept"));
        let refused = guard.logs().read(everything()).unwrap_err().to_string();
        assert!(refused.ends_with("fallback.log"), "{refused}");
        drop(guard);
        let text = std::fs::read_to_string(fallback).unwrap();
        assert!(text.trim_end().ends_with("kept count=3"), "{text}");
    }

    #[test]
    fn a_record_is_one_readable_utc_line() {
        for (timestamp, expected) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_399_999, "2000-02-28T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_798_474_135_236, "2026-12-28T16:08:55.236Z"),
        ] {
            assert_eq!(format_timestamp(timestamp), expected);
        }
        let record = Record {
            timestamp_ms: 0,
            run_ms: 0,
            level: 2,
            target: "nm_daemon".into(),
            message: "two\nlines".into(),
            fields: r#"{"ssid":"a\nb"}"#.into(),
        };
        assert_eq!(
            format_record(&record),
            r#"1970-01-01T00:00:00.000Z  WARN nm_daemon: two lines ssid="a\nb""#
        );
    }
}
