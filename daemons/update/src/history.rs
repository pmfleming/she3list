//! Producer-owned run ledger. Publication failure is not deployment failure.
use crate::{fs, job::now};
use anyhow::Result;
use shelllist_update_status::{
    HISTORY_DAYS, HISTORY_LIMIT, HISTORY_MAX_BYTES, JobState, RunRecord,
};
use std::{io::Read, path::Path};

pub fn publish(directory: &Path, record: &RunRecord) -> Result<()> {
    fs::private_directory(directory)?;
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
    let cutoff = now().saturating_sub(HISTORY_DAYS * 86400);
    let mut terminal = Vec::new();
    for entry in std::fs::read_dir(directory)?.take(HISTORY_LIMIT + 128) {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let mut bytes = Vec::new();
        if fs::open_regular(&path)
            .and_then(|file| {
                file.take(HISTORY_MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
                Ok(())
            })
            .is_err()
        {
            continue;
        }
        if let Ok(run) = RunRecord::decode(&bytes) {
            // Retire abandoned records, but preserve genuine running processes.
            let at = run.job.finished_at.unwrap_or(run.job.started_at);
            if run.job.status != JobState::Running || !process_alive(&run.job) {
                terminal.push((at, run.job.id, path));
            }
        }
    }
    terminal.sort_by(|a, b| b.cmp(a));
    for (index, (at, _, path)) in terminal.into_iter().enumerate() {
        if index >= HISTORY_LIMIT || at < cutoff {
            fs::remove(&path)?;
        }
    }
    Ok(())
}

pub fn process_alive(record: &shelllist_update_status::JobStatus) -> bool {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .is_some_and(|boot| boot.trim() == record.boot_id)
        && std::fs::read_to_string(format!("/proc/{}/stat", record.pid))
            .ok()
            .is_some_and(|stat| {
                let Some((_, rest)) = stat.rsplit_once(')') else {
                    return false;
                };
                let fields: Vec<_> = rest.split_whitespace().collect();
                fields.first().is_some_and(|s| !matches!(*s, "Z" | "X"))
                    && fields.get(19).is_some_and(|s| *s == record.process_start)
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Job, Outcome, Phase, Status};

    #[test]
    fn new_runs_do_not_overwrite_history_and_staging_is_not_activation() {
        let dir = tempfile::tempdir().unwrap();
        for phase in [Phase::Staged, Phase::Current] {
            let (_held, mut status) = Status::start(dir.path(), &Job::Run).unwrap().unwrap();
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
        let (_held, mut status) = Status::start(dir.path(), &Job::Run).unwrap().unwrap();
        status.phase(Phase::Staged).unwrap();
        status.finish_report(Outcome::code(0)).unwrap();
        let status = shelllist_update_status::JobStatus::decode(
            &std::fs::read(dir.path().join("jobs/system.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(status.status, JobState::Completed);
    }
}
