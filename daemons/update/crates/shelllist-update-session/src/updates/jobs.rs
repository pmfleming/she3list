//! Read-only status from the privileged update worker. Never start privileged
//! work or treat stale PID files as proof of an active update.
use std::{fs, io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use shelllist_update_status::{JOB_MAX_BYTES, JobState, JobStatus};

use crate::model::UpdateJob;

/// Last successfully decoded store rows per state directory. Raw records, so
/// liveness is re-projected on every read rather than frozen as "running".
type Rows = Vec<(String, JobStatus)>;
static LAST_KNOWN: std::sync::Mutex<Vec<(std::path::PathBuf, Rows)>> =
    std::sync::Mutex::new(Vec::new());

fn last_known(directory: &Path, rows: Option<&Rows>) -> Option<Rows> {
    let mut known = LAST_KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(rows) = rows {
        known.retain(|(path, _)| path != directory);
        known.truncate(3);
        known.push((directory.to_owned(), rows.clone()));
        return None;
    }
    known
        .iter()
        .find(|(path, _)| path == directory)
        .map(|(_, rows)| rows.clone())
}

/// Jobs plus a read error. A transient store/socket failure keeps the last
/// successfully observed jobs and reports the error separately; it used to
/// replace them all with an invented failed "system" job.
pub(super) fn read(directory: &Path) -> (Vec<UpdateJob>, Option<String>) {
    let database = directory.join(shelllist_update_store::FILE_NAME);
    let cached = shelllist_update_store::public::namespace(
        &database,
        shelllist_update_store::public::Namespace::Jobs,
    )
    .and_then(|rows| {
        rows.map(|rows| {
            rows.into_iter()
                .map(|(lane, payload)| Ok((lane, JobStatus::decode(payload.as_bytes())?)))
                .collect::<Result<Rows>>()
        })
        .transpose()
    });
    let project_all = |rows: Rows| -> Vec<UpdateJob> {
        rows.into_iter()
            .map(|(lane, record)| project(record, &lane))
            .collect()
    };
    let (mut jobs, error) = match cached {
        Ok(Some(rows)) => {
            last_known(directory, Some(&rows));
            (project_all(rows), None)
        }
        Ok(None) => (legacy(directory), None),
        Err(failure) => match last_known(directory, None) {
            Some(rows) => (
                project_all(rows),
                Some(format!(
                    "Update status unavailable; showing last known jobs: {failure:#}"
                )),
            ),
            None => (
                Vec::new(),
                Some(format!("Update status unavailable: {failure:#}")),
            ),
        },
    };
    reconcile_stale(&mut jobs);
    (jobs, error)
}

/// Per-lane status files from a worker that predates the store.
fn legacy(directory: &Path) -> Vec<UpdateJob> {
    ["system", "ai-tools", "ai-tools-stale"]
        .into_iter()
        .filter_map(|name| {
            let path = directory.join("jobs").join(format!("{name}.json"));
            match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                _ => Some(read_one(&path, name).unwrap_or_else(|error| UpdateJob {
                    name: name.into(),
                    status: "failed".into(),
                    error: Some(format!("Update status is unavailable: {error:#}")),
                    ..Default::default()
                })),
            }
        })
        .collect()
}

/// Clear a stale warning a later successful update superseded, immediately
/// rather than at the next stale-check timer.
fn reconcile_stale(jobs: &mut [UpdateJob]) {
    let superseded = jobs
        .iter()
        .find(|j| j.name == "ai-tools")
        .zip(jobs.iter().find(|j| j.name == "ai-tools-stale"))
        .and_then(|(update, stale)| {
            shelllist_update_status::stale_superseded_at(
                &update.status,
                &update.phase,
                update.finished_at,
                &stale.phase,
                stale.finished_at,
            )
        });
    if superseded.is_none() {
        return;
    }
    for job in jobs.iter_mut().filter(|job| job.name == "ai-tools-stale") {
        job.phase = "current".into();
        job.error = None;
    }
}

fn read_one(path: &Path, name: &str) -> Result<UpdateJob> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "Worker status is not a regular file"
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(JOB_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let record = JobStatus::decode(&bytes).context("Decode worker status")?;
    Ok(project(record, name))
}
fn project(record: JobStatus, name: &str) -> UpdateJob {
    let interrupted = record.status == JobState::Running && !is_running(&record);
    UpdateJob {
        name: name.into(),
        operation: record.operation,
        status: if interrupted {
            "interrupted".into()
        } else {
            record.status.as_str().into()
        },
        phase: record.phase.as_str().into(),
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
mod tests {
    use super::read;
    use serde_json::json;
    use std::fs;

    #[test]
    fn transient_store_failures_keep_last_known_jobs_instead_of_inventing_a_failure() {
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join(shelllist_update_store::FILE_NAME);
        let mut completed = record();
        completed["status"] = json!("completed");
        completed["phase"] = json!("current");
        completed["finished_at"] = json!(20);
        shelllist_update_store::Store::open(&database, true, true)
            .unwrap()
            .replace("jobs", &[("ai-tools".into(), completed.to_string())])
            .unwrap();
        let (jobs, error) = read(root.path());
        assert_eq!((jobs.len(), jobs[0].status.as_str()), (1, "completed"));
        assert!(error.is_none());
        // The store becomes unreadable (e.g. the observation reader fails).
        for side in ["-wal", "-shm", "-tshm"] {
            let _ = fs::remove_file(format!("{}{side}", database.display()));
        }
        fs::write(&database, b"not a database").unwrap();
        let (jobs, error) = read(root.path());
        assert_eq!(jobs.len(), 1, "last known jobs retained");
        assert_eq!(jobs[0].name, "ai-tools");
        assert_eq!(jobs[0].status, "completed", "not an invented failure");
        assert!(error.unwrap().contains("last known"));
        // Without any prior observation there is nothing to show, only the error.
        let fresh = tempfile::tempdir().unwrap();
        fs::write(
            fresh.path().join(shelllist_update_store::FILE_NAME),
            b"junk",
        )
        .unwrap();
        let (jobs, error) = read(fresh.path());
        assert!(jobs.is_empty());
        assert!(error.unwrap().starts_with("Update status unavailable"));
    }

    fn record() -> serde_json::Value {
        json!({ "schema_version": 1, "id": "test-job", "updated_at": 1, "operation": "run-delayed", "status": "running", "phase": "building",
            "started_at": 1, "finished_at": null, "exit_code": null, "pid": std::process::id(),
            "boot_id": fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap().trim(),
            "process_start": fs::read_to_string("/proc/self/stat").unwrap().rsplit_once(')').unwrap().1.split_whitespace().nth(19).unwrap(), "error": null })
    }
    #[test]
    fn successful_update_clears_superseded_stale_phase_and_error() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("jobs")).unwrap();
        let mut update = record();
        update["status"] = json!("completed");
        update["phase"] = json!("current");
        update["finished_at"] = json!(20);
        let mut stale = update.clone();
        stale["phase"] = json!("stale");
        stale["finished_at"] = json!(10);
        stale["error"] = json!("old warning");
        fs::write(root.path().join("jobs/ai-tools.json"), update.to_string()).unwrap();
        let path = root.path().join("jobs/ai-tools-stale.json");
        fs::write(&path, stale.to_string()).unwrap();
        let (jobs, _) = read(root.path());
        let projected = jobs.iter().find(|j| j.name == "ai-tools-stale").unwrap();
        assert_eq!(projected.phase, "current");
        assert!(projected.error.is_none());
        assert_eq!(projected.finished_at, Some(10));
        assert_eq!(fs::read_to_string(path).unwrap(), stale.to_string());
    }
    #[test]
    fn crash_reboot_and_pid_reuse_cannot_appear_as_running() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("jobs")).unwrap();
        let path = root.path().join("jobs/system.json");
        let mut value = record();
        fs::write(&path, value.to_string()).unwrap();
        assert_eq!(read(root.path()).0[0].status, "running");
        value["process_start"] = json!("not-this-process");
        fs::write(&path, value.to_string()).unwrap();
        assert_eq!(read(root.path()).0[0].status, "interrupted");
        value = record();
        value["boot_id"] = json!("old-boot");
        fs::write(&path, value.to_string()).unwrap();
        assert_eq!(read(root.path()).0[0].status, "interrupted");
        value["status"] = json!("completed");
        fs::write(&path, value.to_string()).unwrap();
        assert_eq!(read(root.path()).0[0].status, "completed");
    }
    #[test]
    fn rejects_malformed_oversized_and_symlinked_status_without_losing_other_jobs() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("jobs")).unwrap();
        let path = root.path().join("jobs/system.json");
        for data in ["broken".to_string(), " ".repeat(16_385)] {
            fs::write(&path, data).unwrap();
            assert_eq!(read(root.path()).0[0].status, "failed");
        }
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/missing", &path).unwrap();
        assert_eq!(read(root.path()).0[0].status, "failed");
    }
}
