//! The runs that everybody reads, and which later run put a problem right. It reads nothing by
//! itself, and nobody can say that a problem is settled.
use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash as _, Hasher as _},
    path::PathBuf,
};

use shelllist_daemon_core::socket::{Body, CannotWrite};
use shelllist_update_status::{HISTORY_DAYS, JobStatus, Lane, Outcome};
use update_api::{
    history::{HistoryEntry, RunIssue},
    overview::OpenIssue,
};

pub(crate) struct Entry {
    pub run: HistoryEntry,
    /// What a rebuild by hand said. The path is for nobody else.
    pub manual_log: Option<PathBuf>,
}

/// Oldest finish time (Unix seconds) the history retention window keeps.
pub(super) fn retention_cutoff() -> u64 {
    (crate::time::unix_ms() / 1000).saturating_sub(HISTORY_DAYS * 86400)
}

impl Entry {
    pub(super) fn job(&self) -> &JobStatus {
        &self.run.record.job
    }

    pub(super) fn is_manual(&self) -> bool {
        self.job().operation == "manual-rebuild"
    }

    pub(super) fn retained_since(&self, cutoff: u64) -> bool {
        let job = self.job();
        self.run.outcome == Outcome::Running || job.finished_at.unwrap_or(job.updated_at) >= cutoff
    }

    fn finished_at(&self) -> u64 {
        let job = self.job();
        job.finished_at.unwrap_or(job.started_at)
    }

    /// As it goes to a caller.
    pub(super) fn written(&self) -> Result<Body, CannotWrite> {
        Body::write(&self.run, u32::MAX)
    }
}

#[derive(Default)]
pub(crate) struct Catalog {
    pub entries: Vec<Entry>,
    pub available: bool,
    pub errors: Vec<String>,
    /// Root is from another build: its runs are not here, and that is no error.
    pub awaits_restart: bool,
    pub open_issues: Vec<OpenIssue>,
}

impl Catalog {
    /// Another number when anything in it is another one.
    pub(super) fn revision(&self) -> Result<u64, CannotWrite> {
        let mut hash = DefaultHasher::new();
        self.fingerprint()?.hash(&mut hash);
        (&self.errors, self.available, self.awaits_restart).hash(&mut hash);
        Ok(hash.finish())
    }

    /// The same of its runs only.
    pub(super) fn fingerprint(&self) -> Result<u64, CannotWrite> {
        let mut hash = DefaultHasher::new();
        for entry in &self.entries {
            entry.written()?.bytes().hash(&mut hash);
        }
        Ok(hash.finish())
    }

    pub(super) fn record_error(&mut self, source: impl std::fmt::Display, error: anyhow::Error) {
        if self.errors.len() < 8 {
            self.errors.push(format!("{source}: {error:#}"));
        }
    }

    /// All of them in one text, when there are any.
    pub(super) fn error(&self) -> Option<String> {
        (!self.errors.is_empty()).then(|| self.errors.join("\n"))
    }
}

/// Whether the problem is over with this run.
fn recover(issue: &mut RunIssue, at: u64, run_id: &str) -> bool {
    // Equal timestamps do not establish ordering between distinct runs.
    if at <= issue.failed_at {
        return false;
    }
    issue.recovered_at = Some(at);
    issue.recovered_run_id = Some(run_id.into());
    true
}

/// What a problem belongs to, and only a later run of the same can put right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum IssueKey<'a> {
    Component(Lane, &'a str),
    Operation(Lane, &'a str),
}

impl<'a> IssueKey<'a> {
    fn component(entry: &'a Entry, name: &'a str) -> Self {
        // AI updates and freshness checks observe the same tools; unrelated system
        // components and run-level follow-up failures must not clear them.
        let lane = match entry.run.record.lane {
            Lane::AiToolsStale => Lane::AiTools,
            lane => lane,
        };
        Self::Component(lane, name)
    }

    fn operation(entry: &'a Entry) -> Self {
        Self::Operation(entry.run.record.lane, &entry.job().operation)
    }
}

pub(super) fn annotate(entries: &mut [Entry]) -> Vec<OpenIssue> {
    // Keep identity immutable while indexing borrowed keys; publish annotations together.
    let mut issues: Vec<Vec<RunIssue>> = entries.iter().map(|_| Vec::new()).collect();
    let mut order: Vec<_> = (0..entries.len()).collect();
    order.sort_by_key(|&index| {
        let entry = &entries[index];
        (entry.finished_at(), entry.job().started_at, &entry.job().id)
    });
    let mut pending: BTreeMap<IssueKey<'_>, Vec<(usize, usize)>> = BTreeMap::new();
    for index in order {
        let entry = &entries[index];
        if entry.run.outcome == Outcome::Running || entry.job().exit_code == Some(130) {
            continue;
        }
        let at = entry.finished_at();
        let changes = Changes::for_entry(entry);
        for key in changes.recoveries {
            if let Some(previous) = pending.get_mut(&key) {
                previous
                    .retain(|&(run, issue)| !recover(&mut issues[run][issue], at, &entry.job().id));
            }
        }
        for (key, component) in changes.failures {
            let place = issues[index].len();
            issues[index].push(RunIssue {
                component: component.and_then(|it| u32::try_from(it).ok()),
                failed_at: at,
                recovered_at: None,
                recovered_run_id: None,
            });
            pending.entry(key).or_default().push((index, place));
        }
    }
    let latest = pending.values().filter_map(|runs| runs.last());
    let mut open: Vec<_> = latest
        .map(|&(index, issue)| open_issue(&entries[index], &issues[index][issue]))
        .collect();
    open.sort_by(|a, b| {
        (b.failed_at, &b.run_id, &b.component).cmp(&(a.failed_at, &a.run_id, &a.component))
    });
    for (entry, issues) in entries.iter_mut().zip(issues) {
        entry.run.issues = issues;
    }
    open
}

fn open_issue(entry: &Entry, issue: &RunIssue) -> OpenIssue {
    let components = &entry.run.record.components;
    let part = issue
        .component
        .and_then(|index| components.get(index as usize));
    let job = entry.job();
    OpenIssue {
        run_id: job.id.clone(),
        lane: entry.run.record.lane,
        component: part.map_or_else(
            || job.operation.chars().take(128).collect(),
            |part| part.name.clone(),
        ),
        incident: part.and_then(|part| part.incident.clone()),
        error: part
            .and_then(|part| part.error.as_deref())
            .or(job.error.as_deref())
            .unwrap_or(&entry.run.title)
            .chars()
            .take(256)
            .collect(),
        failed_at: issue.failed_at,
    }
}

#[derive(Default)]
struct Changes<'a> {
    failures: Vec<(IssueKey<'a>, Option<usize>)>,
    recoveries: Vec<IssueKey<'a>>,
}

impl<'a> Changes<'a> {
    fn for_entry(entry: &'a Entry) -> Self {
        let mut changes = Self::default();
        let parts = entry.run.record.components.iter().enumerate();
        for (index, part) in parts.filter(|(_, part)| part.phase != "held") {
            let key = IssueKey::component(entry, &part.name);
            if part.error.as_ref().is_some_and(|error| !error.is_empty()) || part.phase == "failed"
            {
                changes.failures.push((key, Some(index)));
            } else if entry.run.outcome != Outcome::Interrupted
                && part.incident.is_none()
                && matches!(part.phase.as_str(), "current" | "activated")
            {
                changes.recoveries.push(key);
            }
        }
        if changes.failures.is_empty() && entry.run.outcome.is_problem() {
            changes.failures.push((IssueKey::operation(entry), None));
        }
        if Self::job_recovered(entry) {
            changes.recoveries.push(IssueKey::operation(entry));
        }
        changes
    }

    /// A clean, successful run with nothing held or still incident-bearing.
    fn job_recovered(entry: &Entry) -> bool {
        let mut parts = entry.run.record.components.iter();
        entry.job().error.is_none()
            && !parts.any(|part| part.phase == "held" || part.incident.is_some())
            && matches!(
                entry.run.outcome,
                Outcome::Current
                    | Outcome::Activated
                    | Outcome::Staged
                    | Outcome::Ready
                    | Outcome::Approved
                    | Outcome::Completed
            )
    }
}

#[cfg(test)]
pub(super) fn test_entry(id: &str, at: u64, name: &str, error: Option<&str>) -> Entry {
    use shelllist_update_status::{
        ComponentResult, JobState, NotificationOwner, Phase, RunRecord, title,
    };
    let record = RunRecord {
        schema_version: 1,
        lane: Lane::AiTools,
        notification_owner: NotificationOwner::Desktop,
        job: JobStatus {
            schema_version: 1,
            id: id.into(),
            operation: "ai-update".into(),
            status: if error.is_some() {
                JobState::Failed
            } else {
                JobState::Completed
            },
            phase: Phase::Current,
            started_at: at,
            updated_at: at,
            finished_at: Some(at),
            exit_code: Some(0),
            pid: 1,
            boot_id: "boot".into(),
            process_start: "1".into(),
            error: None,
        },
        components: vec![ComponentResult {
            name: name.into(),
            before: Some("1".into()),
            after: Some("1".into()),
            changed: false,
            phase: if error.is_some() { "failed" } else { "current" }.into(),
            error: error.map(Into::into),
            incident: error.map(Into::into),
        }],
    };
    Entry {
        run: HistoryEntry {
            outcome: record.outcome(),
            title: title(&record).into(),
            record,
            failed_stage: None,
            deployed: None,
            issues: vec![],
        },
        manual_log: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, Entry, annotate, test_entry as run};
    use shelllist_update_status::{Lane, Outcome};
    use update_api::history::HistoryEntry;

    #[test]
    fn revision_tracks_records_errors_and_availability_but_is_repeatable() {
        let mut catalog = Catalog::default();
        let mut previous = catalog.revision().unwrap();
        assert_eq!(catalog.revision().unwrap(), previous);
        catalog.available = true;
        let next = catalog.revision().unwrap();
        assert_ne!(next, previous);
        previous = next;
        catalog.errors.push("unreadable record".into());
        let next = catalog.revision().unwrap();
        assert_ne!(next, previous);
        previous = next;
        catalog.entries.push(run("run", 10, "pi", None));
        assert_ne!(catalog.revision().unwrap(), previous);
    }

    #[test]
    fn retention_preserves_live_runs_and_the_cutoff_boundary() {
        let mut entry = run("run", 10, "pi", None);
        assert!(entry.retained_since(10));
        assert!(!entry.retained_since(11));
        entry.run.outcome = Outcome::Running;
        assert!(entry.retained_since(11));
        entry.run.outcome = Outcome::Interrupted;
        entry.run.record.job.finished_at = None;
        entry.run.record.job.updated_at = 12;
        assert!(entry.retained_since(12));
        assert!(!entry.retained_since(13));
    }

    #[test]
    fn latest_failures_recover_independently_and_recurrences_remain_open() {
        let mut entries = vec![
            run("first", 1, "pi", Some("build-a")),
            run("other", 2, "codex", None),
            run("repeat", 3, "pi", Some("build-a")),
            run("recovered", 4, "pi", None),
            run("again", 5, "pi", Some("build-b")),
        ];
        let open = annotate(&mut entries);
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].run_id, "again");
        assert_eq!(entries[0].run.issues[0].recovered_at, Some(4));
        assert_eq!(
            entries[2].run.issues[0].recovered_run_id.as_deref(),
            Some("recovered")
        );
        assert!(entries[4].run.issues[0].recovered_at.is_none());
        entries.reverse();
        assert_eq!(
            annotate(&mut entries)[0].run_id,
            "again",
            "input/search order is irrelevant"
        );
    }
    #[test]
    fn holds_do_not_clear_job_failures_or_hide_unrelated_job_errors() {
        let mut failed = run("failed", 1, "pi", Some("job failure"));
        failed.run.record.components.clear();
        let mut held = run("held", 2, "pi", None);
        held.run.record.components[0].phase = "held".into();
        let mut entries = vec![failed, held];
        assert_eq!(annotate(&mut entries)[0].run_id, "failed");
        entries[1].run.outcome = Outcome::Failed;
        entries[1].run.record.job.error = Some("Unrelated job failure".into());
        assert_eq!(annotate(&mut entries)[0].run_id, "held");
        assert!(entries[0].run.issues[0].recovered_at.is_none());
    }
    #[test]
    fn recovery_keys_separate_scope_and_lane_and_annotations_are_repeatable() {
        for (lane, job_only, recovered) in [
            (Lane::AiTools, true, false),
            (Lane::System, false, false),
            (Lane::AiToolsStale, false, true),
        ] {
            let mut next = run("next", 2, "pi", None);
            next.run.record.lane = lane;
            if job_only {
                next.run.record.components.clear();
            }
            let mut entries = vec![run("failed", 1, "pi", Some("build")), next];
            let open = annotate(&mut entries);
            assert_eq!(open.is_empty(), recovered, "{lane}/{job_only}");
            assert_eq!(entries[0].run.issues[0].recovered_at.is_some(), recovered);
            let all = |entries: &[Entry]| -> Vec<HistoryEntry> {
                entries.iter().map(|it| it.run.clone()).collect()
            };
            let first = all(&entries);
            annotate(&mut entries);
            assert_eq!(all(&entries), first);
        }
    }

    #[test]
    fn running_held_cancelled_and_equal_time_results_do_not_invent_recovery() {
        for variant in ["running", "interrupted", "held", "cancelled", "same-time"] {
            let mut newer = run("newer", 2, "pi", None);
            match variant {
                "running" => newer.run.outcome = Outcome::Running,
                "interrupted" => newer.run.outcome = Outcome::Interrupted,
                "held" => newer.run.record.components[0].phase = "held".into(),
                "cancelled" => newer.run.record.job.exit_code = Some(130),
                _ => newer.run.record.job.finished_at = Some(1),
            }
            let mut entries = vec![run("failed", 1, "pi", Some("build")), newer];
            let open = annotate(&mut entries);
            assert_eq!(
                open.len(),
                if variant == "interrupted" { 2 } else { 1 },
                "{variant}"
            );
            assert!(open.iter().any(|issue| issue.run_id == "failed"));
            assert!(entries[0].run.issues[0].recovered_at.is_none());
        }
    }
}
