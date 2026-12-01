//! Producer-owned run ledger. Publication failure is not deployment failure.
use crate::{fs, job::now};
use anyhow::Result;
use shelllist_update_status::{HISTORY_LIMIT, HISTORY_MAX_BYTES, JobState, RunRecord, retain};
use std::path::{Path, PathBuf};

pub fn publish(directory: &Path, record: &RunRecord) -> Result<()> {
    fs::private_directory(directory)?;
    let state = directory
        .parent()
        .ok_or_else(|| anyhow::anyhow!("History has no state directory"))?;
    let store = shelllist_update_store::Store::open(
        &state.join(shelllist_update_store::FILE_NAME),
        true,
        true,
    )?;
    store.import_history(directory)?;
    store.publish(record)?;
    if record.job.status != JobState::Running {
        store.prune(now(), process_alive)?;
    }
    drop(store);
    fs::atomic_write(
        &directory.join(format!("{}.json", record.job.id)),
        &record.encode()?,
        0o644,
    )?;
    if record.job.status == JobState::Running {
        return Ok(());
    }
    // A separate nonblocking lock serializes pruning across system/tool lanes.
    let Some(_lock) = fs::lock(&directory.join("retention.lock"), true)? else {
        return Ok(());
    };
    let mut terminal = terminal_records(directory)?;
    terminal.sort_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
    let plan = retain(&terminal.iter().map(|t| &t.3).collect::<Vec<_>>(), now());
    for ((_, _, path, _), keep) in terminal.iter().zip(plan) {
        if !keep {
            fs::remove(path)?;
        }
    }
    Ok(())
}

/// Readable records other than genuinely running ones, keyed by end time and id.
fn terminal_records(directory: &Path) -> Result<Vec<(u64, String, PathBuf, RunRecord)>> {
    let mut terminal = Vec::new();
    for entry in std::fs::read_dir(directory)?.take(HISTORY_LIMIT + 128) {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(run) =
            fs::read_bounded(&path, HISTORY_MAX_BYTES as u64, "History record too large")
                .ok()
                .and_then(|bytes| RunRecord::decode(&bytes).ok())
        else {
            continue;
        };
        // Retire abandoned records, but preserve genuine running processes.
        if run.job.status == JobState::Running && process_alive(&run.job) {
            continue;
        }
        let ended = run.job.finished_at.unwrap_or(run.job.started_at);
        terminal.push((ended, run.job.id.clone(), path, run));
    }
    Ok(terminal)
}

pub fn process_alive(record: &shelllist_update_status::JobStatus) -> bool {
    crate::job::alive(
        u64::from(record.pid),
        &record.boot_id,
        &record.process_start,
    )
}

#[cfg(test)]
mod tests {
    use crate::job::{Job, Outcome, Phase, Status};
    use shelllist_update_status::{JobState, RunRecord};

    #[test]
    fn new_runs_do_not_overwrite_history_and_staging_is_not_activation() {
        let dir = tempfile::tempdir().unwrap();
        for phase in [Phase::Staged, Phase::Current] {
            let (_held, mut status) = Status::start(dir.path(), &Job::CheckOnly).unwrap().unwrap();
            status.notification_owner = shelllist_update_status::NotificationOwner::Desktop;
            status.phase(phase).unwrap();
            status.finish_report(Outcome::code(0)).unwrap();
        }
        let runs: Vec<_> = std::fs::read_dir(dir.path().join("history"))
            .unwrap()
            .filter_map(|e| {
                let path = e.unwrap().path();
                (path.extension().is_some_and(|s| s == "json"))
                    .then(|| RunRecord::decode(&std::fs::read(path).unwrap()).unwrap())
            })
            .collect();
        assert_eq!(runs.len(), 2);
        assert_ne!(runs[0].job.id, runs[1].job.id);
        assert!(runs.iter().any(|r| r.outcome() == "staged"));
        assert!(runs.iter().any(|r| r.outcome() == "current"));
        assert!(
            runs.iter().all(
                |r| r.notification_owner == shelllist_update_status::NotificationOwner::Desktop
            )
        );
    }

    #[test]
    fn history_failure_does_not_turn_verified_execution_into_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("history"), "not a directory").unwrap();
        let (_held, mut status) = Status::start(dir.path(), &Job::CheckOnly).unwrap().unwrap();
        status.phase(Phase::Staged).unwrap();
        status.finish_report(Outcome::code(0)).unwrap();
        let status = shelllist_update_status::JobStatus::decode(
            &std::fs::read(dir.path().join("jobs/system.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(status.status, JobState::Completed);
    }
}
