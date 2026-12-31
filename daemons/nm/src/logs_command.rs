//! `debug logs`: asks the running daemon for its log, page by page, over its socket. The
//! database is the daemon's alone, so without a daemon there is no log to show. The socket
//! and not the bus, because a call on the bus would start the daemon.
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use nm_api::{
    API, ClientMessage, SOCKET, ServerMessage, WireError,
    methods::DaemonLogs,
    params::{LogsParams, MAX_LOG_RECORDS},
    read_result,
    replies::{LogPage, LogRecord},
};
use rustix::event::{PollFd, PollFlags, poll};

use crate::Config;
use crate::cli::LogsOptions;
use crate::log_store::{Record, number};

/// Between two looks for new records, or for a daemon that has stopped.
const FOLLOW_INTERVAL: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(30);

const NOT_RUNNING: &str = "nm-daemon is not running. It alone can read its log, so there is \
    nothing to show until it is started.";
const TOO_OLD: &str = "The nm-daemon that is running is from before this command and cannot \
    give its log. Restart it.";
const STOPPED: &str = "nm-daemon has stopped.";
const WAITING: &str = "nm-daemon has stopped. Waiting for it to start again.";

/// Says why there is nothing to show. Not as JSON: this command is for people.
fn end(why: &str) -> anyhow::Error {
    eprintln!("{why}");
    crate::output::reported_error()
}

/// Prints the records to `output`. With `follow` it ends when nobody reads that any more,
/// and what happens to the daemon meanwhile goes to `notes`.
pub(crate) fn print(
    config: &Config,
    options: &LogsOptions,
    output: &mut (impl io::Write + AsFd),
    notes: &mut impl io::Write,
) -> Result<()> {
    let mut daemon = Daemon::of(config)?;
    // It has to be there at the start, also to be followed.
    if !daemon.connect()? {
        return Err(end(NOT_RUNNING));
    }
    let mut ask = |params: &LogsParams, output: &mut _| {
        if options.follow {
            daemon.wait_for_page(params, output, notes)
        } else {
            daemon
                .page(params)?
                .map(Some)
                .map_err(|why| end(&why.text()))
        }
    };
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
    loop {
        // Without any to show, still up to where the log goes.
        params.limit = left.clamp(1, MAX_LOG_RECORDS);
        let Some(page) = ask(&params, output)? else {
            return Ok(());
        };
        // Of the first page: the others are older.
        newest = newest.or(Some(page.newest));
        if left == 0 {
            break;
        }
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

    let mut seen = newest.unwrap_or(0);
    (params.before, params.limit) = (None, MAX_LOG_RECORDS);
    loop {
        params.after = Some(seen);
        let Some(page) = ask(&params, output)? else {
            return Ok(());
        };
        if page.newest < seen {
            // Another log, whose ids began again.
            seen = 0;
            continue;
        }
        seen = page.newest;
        if !write(&page.records, options.json, output)? {
            return Ok(());
        }
        if !page.more && closed_within(output, FOLLOW_INTERVAL)? {
            return Ok(());
        }
    }
}

/// Whether nobody reads `output` any more; waits up to `time` for that to happen.
fn closed_within(output: &impl AsFd, time: Duration) -> Result<bool> {
    // The end of the reader is told also to those who ask for nothing.
    let mut output = [PollFd::new(output, PollFlags::empty())];
    match poll(&mut output, Some(&time.try_into()?)) {
        Ok(count) => Ok(count > 0),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(error) => Err(error).context("wait for new records"),
    }
}

/// Why there is no page now, although there can be one later.
enum NoPage {
    /// No daemon, or it went away.
    Stopped,
    /// It is ending or too busy, in its own words.
    Refused(String),
}

impl NoPage {
    fn text(self) -> String {
        match self {
            Self::Stopped => STOPPED.to_owned(),
            Self::Refused(why) => why,
        }
    }
}

struct Daemon {
    socket: PathBuf,
    stream: Option<BufReader<UnixStream>>,
}

impl Daemon {
    fn of(config: &Config) -> Result<Self> {
        let folder = config.runtime_dir.as_ref();
        let folder = folder.ok_or_else(|| end(NOT_RUNNING))?;
        Ok(Self {
            socket: folder.join(format!("{SOCKET}.sock")),
            stream: None,
        })
    }

    /// False when none is running.
    fn connect(&mut self) -> Result<bool> {
        let stream = match UnixStream::connect(&self.socket) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(false);
            }
            Err(error) => {
                return Err(error).with_context(|| format!("connect to {}", self.socket.display()));
            }
        };
        stream.set_read_timeout(Some(ANSWER_WAIT))?;
        self.stream = Some(BufReader::new(stream));
        Ok(true)
    }

    /// Asks until there is a page, and connects again if need be. A page only reads, so to
    /// ask twice does no harm. None when nobody reads `output` any more.
    fn wait_for_page(
        &mut self,
        params: &LogsParams,
        output: &impl AsFd,
        notes: &mut impl io::Write,
    ) -> Result<Option<LogPage>> {
        let mut said = false;
        let mut asked = false;
        loop {
            let note = match self.page(params)? {
                Ok(page) => return Ok(Some(page)),
                Err(NoPage::Stopped) => Some(WAITING.to_owned()),
                // The last words of a daemon that is ending say less than that it ended.
                Err(NoPage::Refused(_)) if !asked => None,
                Err(NoPage::Refused(why)) => Some(format!("{why}. Trying again.")),
            };
            if let Some(note) = note.filter(|_| !said) {
                let _ = writeln!(notes, "{note}");
                said = true;
            }
            asked = true;
            if closed_within(output, FOLLOW_INTERVAL)? {
                return Ok(None);
            }
        }
    }

    fn page(&mut self, params: &LogsParams) -> Result<std::result::Result<LogPage, NoPage>> {
        if self.stream.is_none() && !self.connect()? {
            return Ok(Err(NoPage::Stopped));
        }
        let answer = self.ask(params);
        if !matches!(answer, Ok(Ok(_))) {
            // It may still answer the old question, or it is gone.
            self.stream = None;
        }
        answer
    }

    fn ask(&mut self, params: &LogsParams) -> Result<std::result::Result<LogPage, NoPage>> {
        let stream = self.stream.as_mut().context("not connected")?;
        let request = ClientMessage::call::<DaemonLogs>("1", params, None)?;
        let line = serde_json::to_string(&request)? + "\n";
        let mut answer = String::new();
        let heard = stream
            .get_mut()
            .write_all(line.as_bytes())
            .and_then(|()| stream.read_line(&mut answer));
        match heard {
            Ok(_) if answer.ends_with('\n') => {}
            Ok(_) => return Ok(Err(NoPage::Stopped)),
            Err(error) => {
                return match error.kind() {
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => {
                        Ok(Err(NoPage::Stopped))
                    }
                    io::ErrorKind::WouldBlock => {
                        let why = "nm-daemon does not answer".to_owned();
                        Ok(Err(NoPage::Refused(why)))
                    }
                    _ => Err(error).context("ask nm-daemon for its log"),
                };
            }
        }
        let reply = match ServerMessage::parse(&answer)? {
            ServerMessage::Response { result, .. } => result.map_err(|refused| refused.error),
            ServerMessage::TransportError(why) => Err(why),
            other => anyhow::bail!("nm-daemon answered something else: {other:?}"),
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(why) => return Ok(Err(NoPage::Refused(why))),
        };
        match read_result::<DaemonLogs>(API, reply.get()) {
            Err(WireError::Refused(error)) => {
                if error.message.starts_with("unsupported D-Bus method") {
                    Err(end(TOO_OLD))
                } else if matches!(error.code.as_str(), "not-found" | "validation-error") {
                    // It keeps no log that it could give, or the question is wrong.
                    Err(end(&error.message))
                } else {
                    Ok(Err(NoPage::Refused(error.message)))
                }
            }
            page => Ok(Ok(page?)),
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
        value.sort_all_objects();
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
