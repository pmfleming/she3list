//! `debug logs`: asks the running daemon for its log, page by page, over its socket. The
//! database is the daemon's alone, so without a daemon there is no log to show. The socket
//! and not the bus, because a call on the bus would start the daemon.
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{Context as _, Result};
use nm_api::{
    API, ClientMessage, SOCKET, ServerMessage, WireError,
    methods::DaemonLogs,
    params::{LogsParams, MAX_LOG_RECORDS},
    read_result,
    replies::{LogPage, LogRecord},
};

use crate::Config;
use crate::cli::LogsOptions;
use crate::log_store::{Record, number};

const FOLLOW_INTERVAL: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(30);

const NOT_RUNNING: &str = "nm-daemon is not running. It alone can read its log, so there is \
    nothing to show until it is started.";
const TOO_OLD: &str = "The nm-daemon that is running is from before this command and cannot \
    give its log. Restart it.";

/// Says why there is nothing to show. Not as JSON: this command is for people.
fn end(why: &str) -> anyhow::Error {
    eprintln!("{why}");
    crate::output::reported_error()
}

pub(crate) fn print(
    config: &Config,
    options: &LogsOptions,
    output: &mut impl io::Write,
) -> Result<()> {
    let mut daemon = Daemon::connect(config)?;
    let mut params = LogsParams {
        since_ms: options.since.map(|minutes| {
            let now = i64::try_from(crate::cache::now_ms()).unwrap_or(i64::MAX);
            now - i64::from(minutes) * 60_000
        }),
        level: options.level,
        contains: options.grep.clone(),
        ..Default::default()
    };

    let mut pages = Vec::new();
    let mut left = options.limit;
    let mut newest = None;
    while left > 0 {
        params.limit = left.min(MAX_LOG_RECORDS);
        let page = daemon.page(&params)?;
        // Of the first page: the others are older.
        newest = newest.or(Some(page.newest));
        left -= u32::try_from(page.records.len())?.min(left);
        params.before = page.records.first().map(|record| record.id);
        let last = !page.more || page.records.is_empty();
        pages.push(page.records);
        if last {
            break;
        }
    }
    for page in pages.iter().rev() {
        if !write(page, options.json, output)? {
            return Ok(());
        }
    }
    if !options.follow {
        return Ok(());
    }

    (params.before, params.limit) = (None, MAX_LOG_RECORDS);
    loop {
        // Also what did not match has been looked at.
        params.after = Some(newest.unwrap_or(0));
        let page = daemon.page(&params)?;
        newest = Some(page.newest);
        if !write(&page.records, options.json, output)? {
            return Ok(());
        }
        if !page.more {
            std::thread::sleep(FOLLOW_INTERVAL);
        }
    }
}

struct Daemon(BufReader<UnixStream>);

impl Daemon {
    fn connect(config: &Config) -> Result<Self> {
        let Some(folder) = &config.runtime_dir else {
            return Err(end(NOT_RUNNING));
        };
        let path = folder.join(format!("{SOCKET}.sock"));
        let stream = match UnixStream::connect(&path) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Err(end(NOT_RUNNING));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("connect to {}", path.display()));
            }
        };
        stream.set_read_timeout(Some(ANSWER_WAIT))?;
        Ok(Self(BufReader::new(stream)))
    }

    fn page(&mut self, params: &LogsParams) -> Result<LogPage> {
        let request = ClientMessage::call::<DaemonLogs>("1", params, None)?;
        let line = serde_json::to_string(&request)? + "\n";
        let mut answer = String::new();
        let heard = self
            .0
            .get_mut()
            .write_all(line.as_bytes())
            .and_then(|()| self.0.read_line(&mut answer));
        match heard {
            Ok(1..) => {}
            Ok(0) => return Err(end("nm-daemon has stopped.")),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) =>
            {
                return Err(end("nm-daemon has stopped."));
            }
            Err(error) => return Err(error).context("ask nm-daemon for its log"),
        }
        match ServerMessage::parse(&answer)? {
            ServerMessage::Response {
                result: Ok(reply), ..
            } => match read_result::<DaemonLogs>(API, reply.get()) {
                Err(WireError::Refused(error))
                    if error.message.starts_with("unsupported D-Bus method") =>
                {
                    Err(end(TOO_OLD))
                }
                Err(WireError::Refused(error)) => Err(end(&error.message)),
                page => Ok(page?),
            },
            other => anyhow::bail!("nm-daemon answered something else: {other:?}"),
        }
    }
}

/// False when nobody reads any more.
fn write(records: &[LogRecord], json: bool, output: &mut impl io::Write) -> io::Result<bool> {
    let written = records
        .iter()
        .try_for_each(|record| writeln!(output, "{}", line(record, json)))
        .and_then(|()| output.flush());
    match written {
        // The other end of the pipe, such as `head`, has seen enough.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        written => written.map(|()| true),
    }
}

fn line(record: &LogRecord, json: bool) -> String {
    let level = number(record.level);
    if json {
        let mut value = serde_json::json!({
            "timestamp_ms": record.timestamp_ms,
            "run_ms": record.run_ms,
            "level": level,
            "target": record.target,
            "message": record.message,
            "fields": record.fields,
        });
        if record.cut {
            value["cut"] = true.into();
        }
        return value.to_string();
    }
    let mut line = crate::logging::format_record(&Record {
        timestamp_ms: record.timestamp_ms,
        run_ms: record.run_ms,
        level,
        target: record.target.clone(),
        message: record.message.clone(),
        fields: record.fields.to_string(),
    });
    if record.cut {
        line.push_str(" […]");
    }
    line
}
