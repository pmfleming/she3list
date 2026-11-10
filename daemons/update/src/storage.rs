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
    if store.has_namespace("releases")? {
        let entries = store
            .observations("releases")?
            .into_iter()
            .map(|(_, payload)| serde_json::from_str::<serde_json::Value>(&payload))
            .collect::<Result<Vec<_>, _>>()?;
        fs::write_json(
            &target.join("application-releases.json"),
            &serde_json::json!({"schema_version":1,"entries":entries}),
            0o644,
        )?;
    }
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
    fn export_refuses_active_jobs_and_pending_recovery() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        let (held, mut status) =
            crate::job::Status::start(&config.state_directory, &crate::job::Job::Run)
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
