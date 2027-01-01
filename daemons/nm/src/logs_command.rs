//! `debug logs`: asks the running daemon for its log, page by page. The database is the
//! daemon's alone, so without a daemon there is no log to show.
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use nm_api::NmDaemon;
use nm_api::operations::Logs;
use nm_api::params::{LogsParams, MAX_LOG_RECORDS};
use nm_api::replies::{LogPage, LogRecord};
use rustix::event::{PollFd, PollFlags, poll};
use shelllist_daemon_core::BlockingCaller;
use shelllist_daemon_core::blocking_caller::{CannotConnect, NoAnswer};
use shelllist_daemon_core::socket::Refused;

use crate::Config;
use crate::cli::LogsOptions;
use crate::text::Why as _;

/// Between two looks for new records, or for a daemon that has stopped.
const FOLLOW_INTERVAL: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(30);

const NOT_RUNNING: &str = "nm-daemon is not running. It alone can read its log, so there is \
    nothing to show until it is started.";
const OTHER_BUILD: &str = "The nm-daemon that is running is from another build than this \
    command. Restart it.";
const STOPPED: &str = "nm-daemon has stopped.";
const WAITING: &str = "nm-daemon has stopped. Waiting for it to start again.";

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
        bail!(NOT_RUNNING);
    }
    let mut ask = |params: &LogsParams, output: &mut _| {
        if options.follow {
            daemon.wait_for_page(params, output, notes)
        } else {
            daemon
                .page(params)?
                .map(Some)
                .map_err(|why| anyhow!(why.text()))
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
        if !write(page, output)? {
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
        if !write(&page.records, output)? {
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
    /// It is ending, too busy or too slow.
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
    caller: Option<BlockingCaller<NmDaemon>>,
}

impl Daemon {
    fn of(config: &Config) -> Result<Self> {
        let socket = crate::command_line::socket(config).context(NOT_RUNNING)?;
        Ok(Self {
            socket,
            caller: None,
        })
    }

    /// False when none is running.
    fn connect(&mut self) -> Result<bool> {
        match BlockingCaller::connect(NmDaemon, &self.socket, ANSWER_WAIT) {
            Ok(caller) => self.caller = Some(caller),
            // The second is one that is ending.
            Err(CannotConnect::NotRunning | CannotConnect::Closed) => return Ok(false),
            Err(CannotConnect::Mismatch(_) | CannotConnect::Silent) => bail!(OTHER_BUILD),
            Err(why) => {
                return Err(why).with_context(|| format!("connect to {}", self.socket.display()));
            }
        }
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
                Err(NoPage::Refused(why)) => Some(format!("{why} Trying again.")),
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
        if self.caller.is_none() && !self.connect()? {
            return Ok(Err(NoPage::Stopped));
        }
        let caller = self.caller.as_mut().context("not connected")?;
        let why = match caller.call::<Logs>(params, ANSWER_WAIT) {
            Ok(page) => return Ok(Ok(page)),
            // It keeps no log that it could give, or the question is wrong.
            Err(NoAnswer::Refused(why @ (Refused::Said(_) | Refused::Invalid { .. }))) => {
                bail!(why.why())
            }
            Err(NoAnswer::Refused(why)) => NoPage::Refused(why.why()),
            Err(NoAnswer::Closed) => NoPage::Stopped,
            Err(NoAnswer::Late) => NoPage::Refused("nm-daemon does not answer.".to_owned()),
            Err(why) => return Err(why).context("ask nm-daemon for its log"),
        };
        // It is gone, or may still answer the old question.
        self.caller = None;
        Ok(Err(why))
    }
}

/// False when nobody reads any more.
fn write(records: &[LogRecord], output: &mut impl io::Write) -> io::Result<bool> {
    let written = records
        .iter()
        .try_for_each(|record| writeln!(output, "{}", line(record)))
        .and_then(|()| output.flush());
    match written {
        // The other end of the pipe, such as `head`, has seen enough.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        written => written.map(|()| true),
    }
}

fn line(record: &LogRecord) -> String {
    let mut line = crate::logging::format_log(record);
    if record.cut {
        line.push_str(" […]");
    }
    line
}
