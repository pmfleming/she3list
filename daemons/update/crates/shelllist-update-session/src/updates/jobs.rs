//! The last run of each lane. It only reads: it starts nothing, and a number of a process that
//! was written down proves nothing about one that runs.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use shelllist_update_status::{JobState, JobStatus, Lane, stale_superseded_at};
use shelllist_update_store::public::{self, Ledger};
use update_api::{generations::JobSeen, observations::LaneJob, overview::UpdateJob};

/// What was read last from each folder. The records themselves, so that a job that ends
/// without saying so does not stay under way.
/// The newest is first.
static LAST_KNOWN: Mutex<Vec<(PathBuf, Vec<LaneJob>)>> = Mutex::new(Vec::new());

/// The daemon has one, and its tests have as many as run side by side.
const MOST_FOLDERS: usize = 32;

fn remember(directory: &Path, lanes: &[LaneJob]) {
    let mut known = LAST_KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    known.retain(|(path, _)| path != directory);
    known.insert(0, (directory.to_owned(), lanes.to_vec()));
    known.truncate(MOST_FOLDERS);
}

fn last_known(directory: &Path) -> Option<Vec<LaneJob>> {
    let known = LAST_KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.iter().find(|(path, _)| path == directory);
    known.map(|(_, lanes)| lanes.clone())
}

/// Root is from another build, so nobody can say what it did. The last known job would be the
/// update itself, and it would look as if it had been cut short.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct OtherBuild;

/// The jobs, and why they are not the ones of now. What fails for a moment leaves the last
/// ones, and never makes up a job that failed.
pub(super) fn read(ledger: &Ledger) -> Result<(Vec<UpdateJob>, Option<String>), OtherBuild> {
    let directory = ledger.directory();
    Ok(match public::jobs(ledger) {
        Ok(lanes) => {
            let lanes = lanes.unwrap_or_default();
            remember(directory, &lanes);
            (shown(lanes), None)
        }
        Err(error) if public::is_other_build(&error) => return Err(OtherBuild),
        Err(error) => match last_known(directory) {
            Some(lanes) => (
                shown(lanes),
                Some(format!(
                    "Update status unavailable; showing last known jobs: {error:#}"
                )),
            ),
            None => (
                Vec::new(),
                Some(format!("Update status unavailable: {error:#}")),
            ),
        },
    })
}

fn shown(lanes: Vec<LaneJob>) -> Vec<UpdateJob> {
    let recorded = |lane| {
        lanes.iter().find_map(|it| match &it.job {
            JobSeen::Recorded(job) if it.lane == lane => Some(&**job),
            _ => None,
        })
    };
    // An update that worked ends the warning before it, and not only at the next check.
    let warning_over = recorded(Lane::AiTools)
        .zip(recorded(Lane::AiToolsStale))
        .is_some_and(|(update, stale)| stale_superseded_at(update, stale).is_some());
    let mut jobs: Vec<_> = lanes.into_iter().filter_map(job).collect();
    for job in &mut jobs {
        if warning_over && job.lane == Lane::AiToolsStale {
            job.phase = Some(shelllist_update_status::Phase::Current);
            job.error = None;
        }
    }
    jobs
}

fn job(LaneJob { lane, job }: LaneJob) -> Option<UpdateJob> {
    match job {
        JobSeen::NotRecorded => None,
        JobSeen::Unreadable { why } => Some(UpdateJob {
            lane,
            operation: String::new(),
            status: JobState::Failed,
            phase: None,
            started_at: 0,
            finished_at: None,
            exit_code: None,
            error: Some(format!("Update status is unavailable: {why}")),
        }),
        JobSeen::Recorded(job) => Some(recorded(lane, *job)),
    }
}

fn recorded(lane: Lane, record: JobStatus) -> UpdateJob {
    let interrupted = record.status == JobState::Running && !is_running(&record);
    UpdateJob {
        lane,
        operation: record.operation,
        status: if interrupted {
            JobState::Interrupted
        } else {
            record.status
        },
        phase: Some(record.phase),
        started_at: record.started_at,
        finished_at: record.finished_at,
        exit_code: record.exit_code,
        error: if interrupted {
            Some("Update worker stopped without a terminal status; inspect the service journal. Pending transactions recover on the next run.".into())
        } else {
            record.error
        },
    }
}

/// The process that wrote it is still the same one: its number can belong to another by now,
/// and after a restart of the computer it does.
pub(super) fn is_running(record: &JobStatus) -> bool {
    if fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .is_none_or(|boot| boot.trim() != record.boot_id)
    {
        return false;
    }
    fs::read_to_string(format!("/proc/{}/stat", record.pid))
        .ok()
        .is_some_and(|stat| {
            let Some((_, fields)) = stat.rsplit_once(')') else {
                return false;
            };
            let fields: Vec<_> = fields.split_whitespace().collect();
            fields
                .first()
                .is_some_and(|state| !matches!(*state, "Z" | "X"))
                && fields
                    .get(19)
                    .is_some_and(|start| *start == record.process_start)
        })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use shelllist_update_status::{Phase, Stored as _};
    use shelllist_update_store::{FILE_NAME, Store};
    use update_api::examples;

    /// As a worker that is this process would write it.
    pub(crate) fn running() -> JobStatus {
        let stat = fs::read_to_string("/proc/self/stat").unwrap();
        let (_, fields) = stat.rsplit_once(')').unwrap();
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        JobStatus {
            operation: "check".into(),
            status: JobState::Running,
            phase: Phase::Building,
            started_at: 1,
            updated_at: 1,
            finished_at: None,
            exit_code: None,
            pid: std::process::id(),
            boot_id: boot.trim().into(),
            process_start: fields.split_whitespace().nth(19).unwrap().into(),
            error: None,
            ..examples::job()
        }
    }
    fn ended(phase: Phase, at: u64) -> JobStatus {
        JobStatus {
            status: JobState::Completed,
            phase,
            finished_at: Some(at),
            ..running()
        }
    }
    fn store(root: &Path, rows: &[(Lane, String)]) {
        let rows = rows
            .iter()
            .map(|(lane, row)| (lane.to_string(), row.clone()));
        let store = Store::open(&root.join(FILE_NAME), true, true).unwrap();
        store.replace("jobs", &rows.collect::<Vec<_>>()).unwrap();
    }
    fn written(job: &JobStatus) -> String {
        String::from_utf8(job.encode().unwrap()).unwrap()
    }

    #[test]
    fn transient_store_failures_keep_last_known_jobs_instead_of_inventing_a_failure() {
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join(FILE_NAME);
        let completed = ended(Phase::Current, 20);
        store(root.path(), &[(Lane::AiTools, written(&completed))]);
        let (jobs, error) = read(&Ledger::of(root.path())).unwrap();
        assert_eq!((jobs.len(), jobs[0].status), (1, JobState::Completed));
        assert!(error.is_none());
        // The store becomes unreadable, as when the reader of root fails.
        for side in ["-wal", "-shm", "-tshm"] {
            let _ = fs::remove_file(format!("{}{side}", database.display()));
        }
        fs::write(&database, b"not a database").unwrap();
        let (jobs, error) = read(&Ledger::of(root.path())).unwrap();
        assert_eq!(jobs.len(), 1, "last known jobs retained");
        assert_eq!(jobs[0].lane, Lane::AiTools);
        assert_eq!(jobs[0].status, JobState::Completed, "no made-up failure");
        assert!(error.unwrap().contains("last known"));
        // Without any earlier look there is nothing to show, only the error.
        let fresh = tempfile::tempdir().unwrap();
        fs::write(fresh.path().join(FILE_NAME), b"junk").unwrap();
        let (jobs, error) = read(&Ledger::of(fresh.path())).unwrap();
        assert!(jobs.is_empty());
        assert!(error.unwrap().starts_with("Update status unavailable"));
    }
    /// The tests of one process look at many folders side by side.
    #[test]
    fn the_folder_that_was_read_last_is_not_the_one_forgotten() {
        let folders = ["/a", "/b", "/c", "/d", "/e"].map(Path::new);
        for folder in folders {
            remember(folder, &[]);
        }
        remember(Path::new("/f"), &[]);
        assert!(last_known(folders[4]).is_some());
    }
    #[test]
    fn successful_update_clears_superseded_stale_phase_and_error() {
        let root = tempfile::tempdir().unwrap();
        let stale = JobStatus {
            error: Some("old warning".into()),
            ..ended(Phase::Stale, 10)
        };
        let rows = [
            (Lane::AiTools, written(&ended(Phase::Current, 20))),
            (Lane::AiToolsStale, written(&stale)),
        ];
        store(root.path(), &rows);
        let (jobs, _) = read(&Ledger::of(root.path())).unwrap();
        let shown = jobs.iter().find(|it| it.lane == Lane::AiToolsStale);
        let shown = shown.unwrap();
        assert_eq!(shown.phase, Some(Phase::Current));
        assert!(shown.error.is_none());
        assert_eq!(shown.finished_at, Some(10));
        // An update before the warning does not.
        let rows = [
            (Lane::AiTools, written(&ended(Phase::Current, 9))),
            (Lane::AiToolsStale, written(&stale)),
        ];
        store(root.path(), &rows);
        let (jobs, _) = read(&Ledger::of(root.path())).unwrap();
        assert!(jobs.iter().any(|it| it.phase == Some(Phase::Stale)));
    }
    #[test]
    fn crash_reboot_and_pid_reuse_cannot_appear_as_running() {
        let root = tempfile::tempdir().unwrap();
        let status = |job: &JobStatus| {
            store(root.path(), &[(Lane::System, written(job))]);
            read(&Ledger::of(root.path())).unwrap().0.remove(0).status
        };
        assert_eq!(status(&running()), JobState::Running);
        let another = JobStatus {
            process_start: "not-this-process".into(),
            ..running()
        };
        assert_eq!(status(&another), JobState::Interrupted);
        let before = JobStatus {
            boot_id: "old-boot".into(),
            ..running()
        };
        assert_eq!(status(&before), JobState::Interrupted);
        let over = JobStatus {
            status: JobState::Completed,
            ..before
        };
        assert_eq!(status(&over), JobState::Completed);
    }
    #[test]
    fn a_record_that_cannot_be_read_does_not_hide_the_other_lanes() {
        let root = tempfile::tempdir().unwrap();
        let rows = [
            (Lane::System, "broken".to_owned()),
            (Lane::AiTools, written(&ended(Phase::Current, 20))),
        ];
        store(root.path(), &rows);
        let (jobs, error) = read(&Ledger::of(root.path())).unwrap();
        assert!(error.is_none());
        assert_eq!(jobs.len(), 2);
        let broken = jobs.iter().find(|it| it.lane == Lane::System).unwrap();
        assert_eq!((broken.status, broken.phase), (JobState::Failed, None));
        assert!(broken.error.as_ref().unwrap().contains("unavailable"));
    }
}
