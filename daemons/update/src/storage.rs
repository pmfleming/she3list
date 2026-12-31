//! Explicit offline downgrade export; never executes an update or clears approval.
use crate::{config::Config, fs};
use anyhow::{Context, Result, ensure};

pub fn export(config: &Config) -> Result<()> {
    let state = &config.state_directory;
    fs::private_directory(state)?;
    fs::private_directory(&state.join("jobs"))?;
    let mut locks = Vec::new();
    for name in [
        "jobs/system.lock",
        "jobs/ai-tools.lock",
        "application-releases.lock",
        "update.lock",
    ] {
        locks.push(
            fs::lock(&state.join(name), true)?.context("Stop update writers before exporting")?,
        );
    }
    ensure!(
        fs::optional_metadata(&state.join("transaction.json"))?.is_none(),
        "Recover pending deployment transaction before downgrade"
    );
    let store = shelllist_update_store::Store::open(
        &state.join(shelllist_update_store::FILE_NAME),
        true,
        true,
    )?;
    store.import_history(&state.join("history"))?;
    let target = state.join("rollback-export");
    std::fs::create_dir(&target)
        .context("Export destination must be new; retain or move the previous export")?;
    for name in ["history", "jobs"] {
        std::fs::create_dir(target.join(name))?;
    }
    for run in store.runs()? {
        fs::atomic_write(
            &target.join("history").join(format!("{}.json", run.job.id)),
            &run.encode()?,
            0o644,
        )?;
    }
    for (lane, payload) in store.observations("jobs")? {
        ensure!(
            ["system", "ai-tools", "ai-tools-stale"].contains(&lane.as_str()),
            "Invalid job lane"
        );
        shelllist_update_status::JobStatus::decode(payload.as_bytes())?;
        fs::atomic_write(
            &target.join("jobs").join(format!("{lane}.json")),
            payload.as_bytes(),
            0o644,
        )?;
    }
    crate::application_releases::export(state, &target)?;
    fs::write_json(
        &target.join("complete.json"),
        &serde_json::json!({"schema_version":1,"complete":true}),
        0o644,
    )?;
    fs::sync_dir(state)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn export_preserves_observations_before_and_during_namespace_migration() {
        use crate::job::{Job, Outcome, Status};
        use serde_json::json;
        use shelllist_update_store::{FILE_NAME, Store};
        for migrated in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let config = crate::test_config::config(root.path());
            let state = &config.state_directory;
            let (held, mut status) = Status::start(state, &Job::CheckOnly).unwrap().unwrap();
            status.finish_report(Outcome::code(0)).unwrap();
            drop(held);
            let source = json!({"provider":"kernel-stable"});
            let mut entry = json!({"source":source,"version":"6.18.9","checked_at":1,"attempted_at":1,"error":null});
            if migrated {
                Store::open(&state.join(FILE_NAME), true, true)
                    .unwrap()
                    .replace("releases", &[(source.to_string(), entry.to_string())])
                    .unwrap();
                // An old JSON projection must not override committed observations.
                entry["version"] = json!("old");
            } else {
                for suffix in ["", "-wal", "-shm", "-tshm"] {
                    let path = state.join(format!("{FILE_NAME}{suffix}"));
                    if path.exists() {
                        std::fs::remove_file(path).unwrap();
                    }
                }
            }
            crate::fs::write_json(
                &state.join("application-releases.json"),
                &json!({"schema_version":1,"entries":[entry]}),
                0o644,
            )
            .unwrap();
            super::export(&config).unwrap();
            let target = state.join("rollback-export");
            let releases: serde_json::Value =
                crate::fs::read_json(&target.join("application-releases.json"))
                    .unwrap()
                    .unwrap();
            assert_eq!(releases["entries"][0]["version"], "6.18.9");
            assert_eq!(
                std::fs::read_dir(target.join("history")).unwrap().count(),
                1
            );
            assert!(target.join("jobs/system.json").is_file());
            assert!(target.join("complete.json").is_file());
        }
    }

    #[test]
    fn export_refuses_active_jobs_and_pending_recovery() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        let (held, mut status) =
            crate::job::Status::start(&config.state_directory, &crate::job::Job::CheckOnly)
                .unwrap()
                .unwrap();
        assert!(
            super::export(&config)
                .unwrap_err()
                .to_string()
                .contains("Stop update writers")
        );
        status.finish_report(crate::job::Outcome::code(0)).unwrap();
        drop(held);
        let pending = config.state_directory.join("transaction.json");
        std::fs::write(&pending, b"recovery evidence").unwrap();
        assert!(
            super::export(&config)
                .unwrap_err()
                .to_string()
                .contains("Recover pending")
        );
        assert_eq!(std::fs::read(&pending).unwrap(), b"recovery evidence");
        std::fs::remove_file(pending).unwrap();
        super::export(&config).unwrap();
        let export = config.state_directory.join("rollback-export");
        assert!(export.join("complete.json").is_file());
        let files: Vec<_> = std::fs::read_dir(export.join("history")).unwrap().collect();
        assert_eq!(files.len(), 1);
        assert!(super::export(&config).is_err());
    }
}
