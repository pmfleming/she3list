//! How everything stands: what the worker finds, and the problems that no later run has solved.
//! When one of the two cannot be read, the other is there all the same.
use super::{catalog::Catalog, reader, snapshot};
use crate::{Config, worker};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Semaphore};
use update_api::{
    overview::{Overview, Report, Reported},
    reader::Report as AskReport,
    refusals::NoWorker,
};

const MAX_ISSUES: usize = 50;
/// Nested inside the time that a caller has: a slow worker yields a partial overview
/// (history, issues and why there is no report) instead of the whole request being late.
const REPORT_PATIENCE: Duration = Duration::from_millis(3500);
const OVERVIEW_PATIENCE: Duration = Duration::from_millis(4500);

/// A worker report is reused for this long within one observation generation.
/// Panels refresh the overview after every published change, so a burst of
/// refreshes shares one worker (and its root observation reads) instead of
/// starting one per request. Failures are reused for a shorter window so callers
/// queued behind a slow failing read get the partial overview at once rather
/// than each retrying past their deadline.
const REPORT_REUSE: Duration = Duration::from_secs(5);
const FAILURE_REUSE: Duration = Duration::from_secs(2);

type Found = Result<Box<Report>, String>;
struct Shared {
    worker: PathBuf,
    at: Instant,
    generation: u64,
    found: Found,
}

async fn shared_report(worker: &Path) -> Found {
    static SHARED: Mutex<Option<Shared>> = Mutex::const_new(None);
    // Single flight: concurrent callers wait for, then reuse, the same read.
    let mut shared = SHARED.lock().await;
    let generation = snapshot::generation();
    let reuse = |it: &Shared| {
        if it.found.is_ok() {
            REPORT_REUSE
        } else {
            FAILURE_REUSE
        }
    };
    if let Some(last) = shared.as_ref()
        && last.worker == worker
        && last.generation == generation
        && last.at.elapsed() < reuse(last)
    {
        return last.found.clone();
    }
    let found = read_report(worker, REPORT_PATIENCE).await;
    *shared = Some(Shared {
        worker: worker.to_owned(),
        at: Instant::now(),
        generation,
        found: found.clone(),
    });
    found
}

async fn read_report(worker: &Path, patience: Duration) -> Found {
    let report = worker::ask::<AskReport>(worker, (), patience).await;
    report.map(Box::new).map_err(|why| {
        let why = match why {
            worker::Unanswered::Worker(NoWorker::NotReached) => "does not start".to_owned(),
            worker::Unanswered::Worker(NoWorker::OtherBuild) => "is from another build".to_owned(),
            worker::Unanswered::Worker(NoWorker::Silent) => "says nothing in time".to_owned(),
            worker::Unanswered::Refused(refused) => format!("failed: {refused:?}"),
        };
        format!("The update worker {why}")
    })
}

pub async fn get(config: &Config) -> Result<Overview> {
    static READERS: Semaphore = Semaphore::const_new(2);
    let read = async {
        // Bound worker processes independently; blocking catalog work keeps its
        // own shared permit even if this request is cancelled.
        let _permit = READERS.acquire().await?;
        let (root, rebuilds) = (config.state_dir.clone(), config.rebuild_dir.clone());
        let catalog = reader::run(move || Ok(snapshot::catalog(&root, rebuilds.as_deref())));
        let (report, catalog) = tokio::join!(shared_report(&config.worker), catalog);
        Ok(overview(report, &catalog.context("Read the history")?))
    };
    tokio::time::timeout(OVERVIEW_PATIENCE, read)
        .await
        .context("Update overview read timed out")?
}

fn overview(report: Found, catalog: &Arc<Catalog>) -> Overview {
    let issues = &catalog.open_issues;
    Overview {
        report: match report {
            Ok(report) => Reported::Known(report),
            Err(why) => Reported::Unknown { why },
        },
        history_available: catalog.available,
        history_error: catalog.error(),
        issues: issues.iter().take(MAX_ISSUES).cloned().collect(),
        issue_total: u32::try_from(issues.len()).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::catalog::{annotate, test_entry};

    #[test]
    fn the_latest_fifty_problems_are_shown_with_how_many_there_are() {
        let failed = |at: u64| test_entry(&format!("run-{at}"), at, &format!("t{at}"), Some("no"));
        let mut catalog = Catalog {
            entries: (1..=60).map(failed).collect(),
            errors: vec!["one".into(), "two".into()],
            ..Catalog::default()
        };
        catalog.open_issues = annotate(&mut catalog.entries);
        let overview = overview(Err("nobody".into()), &Arc::new(catalog));
        assert_eq!((overview.issues.len(), overview.issue_total), (50, 60));
        assert_eq!(overview.issues[0].run_id, "run-60");
        assert_eq!(overview.history_error.as_deref(), Some("one\ntwo"));
        let why = "nobody".into();
        assert_eq!(overview.report, Reported::Unknown { why });
    }

    #[tokio::test]
    async fn a_worker_that_cannot_be_started_is_said() {
        for worker in ["relative", "/nonexistent/update-worker"] {
            let found = read_report(Path::new(worker), REPORT_PATIENCE).await;
            assert_eq!(found.unwrap_err(), "The update worker does not start");
        }
    }
}
