//! The runs as somebody asks for them: a page at a time, and what one of them said. Nothing
//! here changes the system.
use super::{
    catalog::{Catalog, Entry},
    manual, reader, snapshot,
};
use crate::{Config, time};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{refuse, say};
use shelllist_update_status::{
    HISTORY_LIMIT, JobState, JobStatus, Outcome, RunRecord, title, valid_run_id,
};
use shelllist_update_store::public::{self, Ledger};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
    sync::Arc,
    time::Duration,
};
use update_api::{
    history::{HistoryEntry, HistoryPage, RunLog},
    params::{HistoryParams, LogParams, OutcomeFilter},
    refusals::{NoHistory, NoLog},
};

mod search;
#[cfg(test)]
pub(super) mod tests;

/// The most bytes of a page, if it has more than one run.
const PAGE_BYTES: u32 = 128 * 1024;
const LOG_BYTES: usize = 32 * 1024;
const LOG_PATIENCE: Duration = Duration::from_secs(3);

fn worker_runs(ledger: &Ledger) -> Result<Catalog> {
    let runs = match public::history(ledger) {
        Err(error) if public::is_other_build(&error) => {
            return Ok(Catalog {
                awaits_restart: true,
                ..Catalog::default()
            });
        }
        runs => runs?,
    };
    let Some(runs) = runs else {
        return Ok(Catalog::default());
    };
    let cutoff = super::catalog::retention_cutoff();
    let entries = runs.into_iter().map(from_record);
    Ok(Catalog {
        available: true,
        entries: entries.filter(|it| it.retained_since(cutoff)).collect(),
        ..Default::default()
    })
}

fn from_record(record: RunRecord) -> Entry {
    let interrupted =
        record.job.status == JobState::Running && !super::jobs::is_running(&record.job);
    let (outcome, title) = if interrupted {
        (
            Outcome::Interrupted,
            "Update interrupted — completion unknown",
        )
    } else {
        (record.outcome(), title(&record))
    };
    Entry {
        run: HistoryEntry {
            outcome,
            title: title.into(),
            record,
            failed_stage: None,
            deployed: None,
            issues: Vec::new(),
        },
        manual_log: None,
    }
}

pub(super) fn load_catalog(ledger: &Ledger, rebuilds: Option<&Path>) -> Catalog {
    let mut catalog = Catalog::default();
    let sources = [
        worker_runs(ledger),
        rebuilds.map_or_else(|| Ok(Catalog::default()), manual::load),
    ];
    for source in sources {
        match source {
            Ok(mut source) => {
                catalog.available |= source.available;
                catalog.awaits_restart |= source.awaits_restart;
                catalog.entries.append(&mut source.entries);
                catalog.errors.append(&mut source.errors);
            }
            Err(error) => catalog.errors.push(format!("Update history: {error:#}")),
        }
    }
    // Sort once, after merging both sources.
    catalog
        .entries
        .sort_by(|a, b| (b.job().started_at, &b.job().id).cmp(&(a.job().started_at, &a.job().id)));
    // The producer's retention policy, so both sides agree on which runs exist.
    let over = catalog
        .entries
        .iter()
        .filter(|entry| entry.run.outcome != Outcome::Running);
    let over: Vec<_> = over.map(|entry| &entry.run.record).collect();
    let mut plan = shelllist_update_status::retain(&over, time::unix_ms() / 1000).into_iter();
    // Vec::retain visits in order, matching the plan built from the same order.
    catalog
        .entries
        .retain(|entry| entry.run.outcome == Outcome::Running || plan.next().unwrap_or(false));
    catalog.open_issues = super::catalog::annotate(&mut catalog.entries);
    catalog
}

pub async fn query(config: &Config, params: HistoryParams) -> Result<HistoryPage> {
    let (ledger, rebuilds) = (config.ledger(), config.rebuild_dir.clone());
    query_with(params, move || {
        snapshot::catalog(&ledger, rebuilds.as_deref())
    })
    .await
}

async fn query_with(
    params: HistoryParams,
    load: impl FnOnce() -> Arc<Catalog> + Send + 'static,
) -> Result<HistoryPage> {
    let question = Question::new(params, Local::now())?;
    reader::bounded("Update history read timed out", move || {
        question.page_pinned(load())
    })
    .await
}

fn invalid(field: FieldName, rule: Rule) -> anyhow::Error {
    refuse(
        Refused::<NoHistory>::Invalid { field, rule },
        "the question about the history breaks a rule",
    )
}

fn changed() -> anyhow::Error {
    say(
        NoHistory::Changed,
        "Update history changed; refresh before continuing",
    )
}

/// What somebody asks, after it was looked through.
struct Question {
    params: HistoryParams,
    search: search::Search,
    limit: usize,
    now: DateTime<Local>,
}

impl Question {
    fn new(params: HistoryParams, now: DateTime<Local>) -> Result<Self> {
        let limit = params.limit.unwrap_or(50);
        if params.query.len() > 512 {
            let rule = Rule::Length {
                least: 0,
                most: 512,
            };
            return Err(invalid(field_name!("query"), rule));
        }
        if !(1..=100).contains(&limit) {
            let rule = Rule::Range {
                least: 1,
                most: 100,
            };
            return Err(invalid(field_name!("limit"), rule));
        }
        if params.run_id.as_ref().is_some_and(|id| !valid_run_id(id)) {
            return Err(invalid(field_name!("run_id"), Rule::Form));
        }
        if params.anchor_ids.len() > 2 {
            let rule = Rule::Length { least: 0, most: 2 };
            return Err(invalid(field_name!("anchor_ids"), rule));
        }
        if params.anchor_ids.iter().any(|id| !valid_run_id(id)) {
            return Err(invalid(field_name!("anchor_ids"), Rule::Form));
        }
        let search = search::Search::parse(&params.query, &now)
            .map_err(|_| invalid(field_name!("query"), Rule::Form))?;
        Ok(Self {
            limit: limit as usize,
            params,
            search,
            now,
        })
    }

    /// The catalog version a continuation cursor was issued against, if any.
    fn cursor_catalog(&self) -> Option<u64> {
        let cursor = self.params.cursor.as_deref()?;
        u64::from_str_radix(cursor.get(..16)?, 16).ok()
    }

    fn offset(&self, revision: &str, total: usize) -> Result<usize> {
        let Some(cursor) = &self.params.cursor else {
            return Ok(0);
        };
        let wrong = || invalid(field_name!("cursor"), Rule::Form);
        let parts = cursor.split_once(':').filter(|_| cursor.len() < 100);
        let (asked, offset) = parts.ok_or_else(wrong)?;
        if asked != revision {
            return Err(changed());
        }
        let offset = offset.parse().ok().filter(|it| *it <= total);
        offset.ok_or_else(wrong)
    }

    fn matches(&self, entry: &Entry) -> bool {
        let job = entry.job();
        // A selected run intentionally overrides the otherwise-valid filters.
        if let Some(id) = &self.params.run_id {
            return &job.id == id;
        }
        let outcome = self.params.outcome.as_ref().is_none_or(|it| match it {
            OutcomeFilter::Problems => entry.run.outcome.is_problem(),
            OutcomeFilter::Is(outcome) => *outcome == entry.run.outcome,
        });
        let lane = self.params.lane;
        lane.is_none_or(|lane| lane == entry.run.record.lane)
            && outcome
            && self
                .search
                .matches_with(job.started_at, &self.now.timezone(), || words(&entry.run))
    }

    /// Continuation pages are served from the catalog version their cursor was
    /// issued against. Clients require a stable revision and total across a
    /// window, so before this every new or progressing run (an AI check every
    /// 15 minutes) invalidated "Load older". The cursor's leading 16 hex digits
    /// name that version; unknown or expired versions fall back to the current
    /// catalog, whose different revision still reports a stale cursor.
    fn page_pinned(self, current: Arc<Catalog>) -> Result<HistoryPage> {
        let now = current.fingerprint()?;
        let older = self.cursor_catalog().filter(|it| *it != now);
        let older = older.and_then(|it| Some((snapshot::pinned(it)?, it)));
        let (catalog, hash) = older.unwrap_or((current, now));
        snapshot::pin(hash, Arc::clone(&catalog));
        self.page(&catalog, hash)
    }

    fn page(&self, catalog: &Catalog, catalog_hash: u64) -> Result<HistoryPage> {
        let mut hasher = DefaultHasher::new();
        catalog_hash.hash(&mut hasher);
        self.params.query.hash(&mut hasher);
        self.params.run_id.hash(&mut hasher);
        self.params.lane.hash(&mut hasher);
        self.params.outcome.hash(&mut hasher);
        self.params.anchor_ids.hash(&mut hasher);
        self.search.hash(&mut hasher); // Relative dates fence cursors across local midnight.
        let revision = format!("{catalog_hash:016x}{:016x}", hasher.finish());
        let matching = catalog.entries.iter().filter(|it| self.matches(it));
        let matching: Vec<&Entry> = matching.collect();
        let offset = self.offset(&revision, matching.len())?;
        let anchors = &self.params.anchor_ids;
        let last_anchor = matching
            .iter()
            .rposition(|it| anchors.contains(&it.job().id));
        let end = page_end(&matching, offset, self.limit)?;
        let shown = matching[offset..end].iter().map(|it| it.run.clone());
        Ok(HistoryPage {
            available: catalog.available,
            total: number(matching.len()),
            retain_through: last_anchor.map_or(0, |it| number(it + 1)),
            entries: shown.collect(),
            cursor: (end < matching.len()).then(|| format!("{revision}:{end}")),
            revision,
            error: catalog.error(),
            awaits_restart: catalog.awaits_restart,
        })
    }
}

/// The catalog is never larger than that.
fn number(count: usize) -> u32 {
    const { assert!(HISTORY_LIMIT < u32::MAX as usize) };
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Everything about a run that somebody may look for.
fn words(run: &HistoryEntry) -> String {
    let record = &run.record;
    let job = &record.job;
    let mut text = format!(
        "{} {} {} {} {} {}",
        run.outcome,
        run.title,
        record.lane,
        job.operation,
        job.id,
        job.error.as_deref().unwrap_or_default(),
    );
    for part in &record.components {
        let known = [&part.before, &part.after, &part.error, &part.incident];
        let known = known.into_iter().flatten();
        for word in [&part.name, &part.phase].into_iter().chain(known) {
            text.push(' ');
            text.push_str(word);
        }
    }
    text.to_lowercase()
}

/// Always admit the first row, even if it exceeds the byte budget: cursors must advance.
fn page_end(entries: &[&Entry], offset: usize, limit: usize) -> Result<usize> {
    let mut end = offset;
    let mut bytes = 0_u32;
    for entry in entries.iter().skip(offset).take(limit) {
        bytes = bytes.saturating_add(entry.written()?.length());
        if end > offset && bytes > PAGE_BYTES {
            break;
        }
        end += 1;
    }
    Ok(end)
}

pub async fn read_log(config: &Config, params: LogParams) -> Result<RunLog> {
    let run_id = params.run_id;
    if !valid_run_id(&run_id) {
        return Err(refuse(
            Refused::<NoLog>::Invalid {
                field: field_name!("run_id"),
                rule: Rule::Form,
            },
            "this is no name of a run",
        ));
    }
    let (ledger, rebuilds) = (config.ledger(), config.rebuild_dir.clone());
    let wanted = run_id.clone();
    let (job, manual_log) = reader::bounded("Update log lookup timed out", move || {
        let catalog = snapshot::catalog(&ledger, rebuilds.as_deref());
        let entry = catalog.entries.iter().find(|it| it.job().id == wanted);
        let entry = entry.ok_or_else(|| {
            if catalog.awaits_restart {
                return say(NoLog::AwaitsRestart, "Root is from another build");
            }
            say(NoLog::NotKept, "Run is no longer retained")
        })?;
        Ok((entry.job().clone(), entry.manual_log.clone()))
    })
    .await?;
    let (text, truncated) = match manual_log {
        Some(path) => {
            reader::bounded("Manual rebuild log read timed out", move || {
                manual::read_log(&path)
                    .map_err(|error| say(NoLog::Unreadable, format!("{error:#}")))
            })
            .await?
        }
        None => tokio::time::timeout(LOG_PATIENCE, journal(&job))
            .await
            .context("Worker journal read timed out")??,
    };
    Ok(RunLog {
        run_id,
        text,
        truncated,
    })
}

/// The last lines that the journal has of the process of this run.
async fn journal(job: &JobStatus) -> Result<(String, bool)> {
    use tokio::io::AsyncReadExt as _;
    let boot_id = journal_boot_id(&job.boot_id)?;
    let mut command = tokio::process::Command::new("journalctl");
    command
        .args(["--no-pager", "--quiet", "-n", "100", "--output=short-iso"])
        .arg(format!("_PID={}", job.pid))
        .arg(format!("_BOOT_ID={boot_id}"))
        .arg(format!("--since=@{}", job.started_at))
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    if let Some(finished) = job.finished_at {
        command.arg(format!("--until=@{}", finished.saturating_add(1)));
    }
    let mut child = command.spawn().context("Open worker journal")?;
    let mut bytes = Vec::new();
    let output = child.stdout.take().context("Journal output missing")?;
    output
        .take(LOG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    let truncated = bytes.len() > LOG_BYTES;
    if truncated {
        child.kill().await?;
        bytes.truncate(LOG_BYTES);
    }
    let status = child.wait().await?;
    if !status.success() && !truncated {
        return Err(say(
            NoLog::Unreadable,
            "Worker journal unavailable or not permitted",
        ));
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

/// Workers record `/proc/sys/kernel/random/boot_id` (dashed UUID), but journald
/// stores `_BOOT_ID` as 32 bare hex digits. A dashed match silently returns no
/// entries, which made every worker run log appear empty.
fn journal_boot_id(recorded: &str) -> Result<String> {
    let bare: String = recorded.chars().filter(|c| *c != '-').collect();
    ensure!(
        recorded.len() <= 40 && bare.len() == 32 && bare.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid boot identity"
    );
    Ok(bare.to_ascii_lowercase())
}
