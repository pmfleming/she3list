//! The last run of each lane, and when an old warning is over.
use crate::{InvalidRecord, JobState, JobStatus, Phase, Stored};

pub const JOB_SCHEMA_VERSION: u32 = 1;
pub const JOB_MAX_BYTES: usize = 16 * 1024;

/// When the update ended that made an old warning pointless: it did what it should, and it
/// ended no earlier than the check that warned. The records stay as they are.
#[must_use]
pub fn stale_superseded_at(update: &JobStatus, stale: &JobStatus) -> Option<u64> {
    let (fresh, warned) = (update.finished_at?, stale.finished_at?);
    (update.status == JobState::Completed
        && matches!(update.phase, Phase::Activated | Phase::Current)
        && stale.phase == Phase::Stale
        && fresh >= warned)
        .then_some(fresh)
}

impl Stored for JobStatus {
    const WHAT: &'static str = "worker status";
    const MAX_BYTES: usize = JOB_MAX_BYTES;

    fn validate(&self) -> Result<(), InvalidRecord> {
        if self.schema_version != JOB_SCHEMA_VERSION {
            return Err(InvalidRecord(
                "Unsupported update-worker status version".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::stale_superseded_at;
    use crate::{JobState::*, Phase::*};
    use update_api::examples;

    #[test]
    fn only_a_known_success_at_least_as_recent_supersedes_stale() {
        let job = |status, phase, finished_at| {
            let mut job = examples::job();
            (job.status, job.phase, job.finished_at) = (status, phase, finished_at);
            job
        };
        let warned = job(Completed, Stale, Some(10));
        for phase in [Current, Activated] {
            for (ended, over) in [(10, Some(10)), (11, Some(11)), (9, None)] {
                let update = job(Completed, phase, Some(ended));
                assert_eq!(stale_superseded_at(&update, &warned), over);
            }
        }
        for (status, phase, fresh, stale_phase, stale) in [
            (Running, Current, Some(11), Stale, Some(10)),
            (Failed, Current, Some(11), Stale, Some(10)),
            (Interrupted, Current, Some(11), Stale, Some(10)),
            (Completed, Available, Some(11), Stale, Some(10)),
            (Completed, Current, None, Stale, Some(10)),
            (Completed, Current, Some(11), Stale, None),
            (Completed, Current, Some(11), Blocked, Some(10)),
        ] {
            let update = job(status, phase, fresh);
            let warned = job(Completed, stale_phase, stale);
            assert_eq!(stale_superseded_at(&update, &warned), None);
        }
    }
}
