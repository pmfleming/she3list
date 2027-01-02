//! What the worker writes down of each run, for the session. That it cannot be written is
//! no failure of the run.
use crate::job::now;
use anyhow::Result;
use shelllist_update_status::{JobState, JobStatus, RunRecord};
use std::path::Path;

pub fn publish(state: &Path, record: &RunRecord) -> Result<()> {
    let store = shelllist_update_store::Store::open(
        &state.join(shelllist_update_store::FILE_NAME),
        true,
        true,
    )?;
    store.publish(record)?;
    if record.job.status != JobState::Running {
        store.prune(now(), process_alive)?;
    }
    Ok(())
}

pub fn process_alive(record: &JobStatus) -> bool {
    crate::job::alive(
        u64::from(record.pid),
        &record.boot_id,
        &record.process_start,
    )
}

#[cfg(test)]
mod tests {
    use crate::job::{Job, Outcome, Phase, Status};
    use shelllist_update_status as records;
    use shelllist_update_status::{JobState, NotificationOwner, Stored};
    use shelllist_update_store::{FILE_NAME, public};

    #[test]
    fn new_runs_do_not_overwrite_history_and_staging_is_not_activation() {
        let dir = tempfile::tempdir().unwrap();
        for phase in [Phase::Staged, Phase::Current] {
            let (_held, mut status) = Status::start(dir.path(), &Job::CheckOnly).unwrap().unwrap();
            status.notification_owner = NotificationOwner::Desktop;
            status.phase(phase).unwrap();
            status.finish_report(Outcome::code(0)).unwrap();
        }
        let runs = public::history(&public::Ledger::of(dir.path()))
            .unwrap()
            .unwrap();
        assert_eq!(runs.len(), 2);
        assert_ne!(runs[0].job.id, runs[1].job.id);
        let outcomes: Vec<_> = runs.iter().map(|it| it.outcome()).collect();
        assert!(outcomes.contains(&records::Outcome::Staged));
        assert!(outcomes.contains(&records::Outcome::Current));
        assert!(
            runs.iter()
                .all(|it| it.notification_owner == NotificationOwner::Desktop)
        );
    }

    #[test]
    fn history_failure_does_not_turn_verified_execution_into_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(FILE_NAME)).unwrap();
        let (_held, mut status) = Status::start(dir.path(), &Job::CheckOnly).unwrap().unwrap();
        status.phase(Phase::Staged).unwrap();
        status.finish_report(Outcome::code(0)).unwrap();
        let status = records::JobStatus::decode(
            &std::fs::read(dir.path().join("jobs/system.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(status.status, JobState::Completed);
    }
}
