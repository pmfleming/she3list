use super::{history, manual, watch};
use serde_json::{Value, json};
use shelllist_update_status::{Outcome, Phase};
use shelllist_update_store::public::Ledger;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use update_api::params::HistoryParams;

pub(super) fn report(directory: &Path, index: u64, code: i32, changed: bool) -> Value {
    let started = crate::time::unix_ms() / 1000 - 60 + index;
    let stem = format!("rebuild-20261021T103443Z-{index}");
    json!({"schema_version":1,"status":if code == 0 {"completed"} else {"failed"},
        "started_at":started,"finished_at":started + 1,"exit_code":code,"deployed":code == 0,
        "system_before":"/nix/store/old-system", "system_after":if changed {"/nix/store/new-system"} else {"/nix/store/old-system"},
        "log":directory.join(format!("{stem}.{}.log", if code == 0 {"success"} else {"failed"})),
        "run_id":format!("{started}:{stem}"),"failed_stage":if code == 0 {Value::Null} else {json!("Building the system")},
        "error":null,"stages":[{"name":"Building the system","seconds":1.5}]})
}
pub(super) fn publish(directory: &Path, reports: &[Value]) {
    let text = reports
        .iter()
        .map(|r| serde_json::to_string(r).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(directory.join("history.jsonl"), text + "\n").unwrap();
}
#[test]
fn imports_private_rebuild_history_without_worker_records_or_source_writes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    publish(root, &[report(root, 1, 0, true), report(root, 2, 0, false)]);
    let original = fs::read(root.join("history.jsonl")).unwrap();
    let catalog = history::load_catalog(&Ledger::of(&root.join("absent-worker")), Some(root));
    assert!(catalog.available);
    assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
    assert_eq!(catalog.entries.len(), 2);
    assert_eq!(catalog.entries[0].run.outcome, Outcome::Current);
    assert_eq!(catalog.entries[1].run.outcome, Outcome::Activated);
    assert_eq!(catalog.entries[1].run.title, "System rebuilt successfully");
    let id = catalog.entries[1].job().id.clone();
    assert!(shelllist_update_status::valid_run_id(&id));
    let page = history::tests::page(
        catalog,
        HistoryParams {
            run_id: Some(id),
            ..Default::default()
        },
    );
    assert_eq!(page.entries.len(), 1);
    assert_eq!(fs::read(root.join("history.jsonl")).unwrap(), original);
    assert!(!root.join("absent-worker").exists());
}
#[test]
fn preserves_activation_when_followup_fails_and_retains_failure_and_cancellation() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut partial = report(root, 2, 1, true);
    partial["deployed"] = json!(true);
    publish(
        root,
        &[
            report(root, 1, 1, false),
            partial,
            report(root, 3, 130, false),
        ],
    );
    let catalog = history::load_catalog(&Ledger::of(&root.join("missing")), Some(root));
    assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
    assert_eq!(
        catalog
            .entries
            .iter()
            .map(|e| e.run.outcome)
            .collect::<Vec<_>>(),
        [Outcome::Interrupted, Outcome::Partial, Outcome::Failed]
    );
    assert_eq!(catalog.entries[1].run.deployed, Some(true));
    assert_eq!(
        catalog.entries[1].run.failed_stage.as_deref(),
        Some("Building the system")
    );
    assert_eq!(catalog.entries[2].run.deployed, Some(false));
    let result = history::tests::page(
        history::load_catalog(&Ledger::of(&root.join("missing")), Some(root)),
        HistoryParams {
            query: "partial".into(),
            ..Default::default()
        },
    );
    assert_eq!(
        result.total, 1,
        "outcome codes are searchable even without the word in the title"
    );
    assert_eq!(result.entries[0].deployed, Some(true));
    assert_eq!(
        result.entries[0].failed_stage.as_deref(),
        Some("Building the system")
    );
    assert_eq!(catalog.entries[1].run.record.job.phase, Phase::Activated);
    assert!(
        catalog.entries[2]
            .run
            .record
            .job
            .error
            .as_ref()
            .unwrap()
            .contains("Building")
    );
}
#[test]
fn deployment_requires_a_recorded_after_system_and_only_known_differences_count_as_changed() {
    let directory = tempfile::tempdir().unwrap();
    for (before, after, outcome, changed) in [
        (None, None, Outcome::Completed, false),
        (Some("/nix/store/old"), None, Outcome::Completed, false),
        (None, Some("/nix/store/new"), Outcome::Activated, false),
        (
            Some("/nix/store/same"),
            Some("/nix/store/same"),
            Outcome::Current,
            false,
        ),
        (
            Some("/nix/store/old"),
            Some("/nix/store/new"),
            Outcome::Activated,
            true,
        ),
    ] {
        let mut value = report(directory.path(), 1, 0, true);
        value["system_before"] = json!(before);
        value["system_after"] = json!(after);
        publish(directory.path(), &[value]);
        let catalog = manual::load(directory.path()).unwrap();
        assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
        assert_eq!(catalog.entries[0].run.outcome, outcome);
        assert_eq!(catalog.entries[0].run.record.components[0].changed, changed);
    }
}

#[test]
fn failure_classification_keeps_deployment_evidence_separate() {
    let directory = tempfile::tempdir().unwrap();
    for (code, deployed, after, outcome, phase, changed) in [
        (
            1,
            Some(true),
            None,
            Outcome::Partial,
            Phase::Checking,
            false,
        ),
        (
            1,
            Some(true),
            Some("/nix/store/new"),
            Outcome::Partial,
            Phase::Activated,
            true,
        ),
        (
            1,
            Some(true),
            Some("/nix/store/old-system"),
            Outcome::Partial,
            Phase::Checking,
            false,
        ),
        (
            130,
            Some(true),
            Some("/nix/store/new"),
            Outcome::Interrupted,
            Phase::Activated,
            true,
        ),
        (
            0,
            None,
            Some("/nix/store/new"),
            Outcome::Completed,
            Phase::Checking,
            false,
        ),
        (
            0,
            Some(false),
            Some("/nix/store/new"),
            Outcome::Completed,
            Phase::Checking,
            false,
        ),
    ] {
        let mut value = report(directory.path(), 1, code, true);
        value["deployed"] = json!(deployed);
        value["system_after"] = json!(after);
        publish(directory.path(), &[value]);
        let catalog = manual::load(directory.path()).unwrap();
        assert!(catalog.errors.is_empty());
        let entry = &catalog.entries[0];
        assert_eq!(
            (
                entry.run.outcome,
                entry.run.record.job.phase,
                entry.run.record.components[0].changed
            ),
            (outcome, phase, changed)
        );
    }
}

#[test]
fn terminal_publication_wins_over_live_marker_and_abandoned_markers_are_unknown() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let complete = report(root, 1, 0, true);
    let running_log = complete["log"]
        .as_str()
        .unwrap()
        .replace(".success.log", ".running.log");
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<_> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    let mut running = json!({"schema_version":1,"status":"running","started_at":complete["started_at"],"log":running_log,
        "pid":std::process::id(),"boot_id":fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap().trim(),"process_start":fields[19]});
    let marker = format!("{running_log}.run.json");
    fs::write(&marker, serde_json::to_vec(&running).unwrap()).unwrap();
    let catalog = manual::load(root).unwrap();
    assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
    assert_eq!(catalog.entries[0].run.outcome, Outcome::Running);
    publish(root, std::slice::from_ref(&complete));
    assert_eq!(
        manual::load(root).unwrap().entries[0].run.outcome,
        Outcome::Activated,
        "terminal publication wins even over a live marker"
    );
    fs::remove_file(root.join("history.jsonl")).unwrap();
    running["boot_id"] = json!("another-boot");
    fs::write(&marker, serde_json::to_vec(&running).unwrap()).unwrap();
    assert_eq!(
        manual::load(root).unwrap().entries[0].run.outcome,
        Outcome::Interrupted
    );
    publish(root, &[complete]);
    let catalog = manual::load(root).unwrap();
    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.entries[0].run.outcome, Outcome::Activated);
}
#[test]
fn rejects_untrusted_sources_and_log_paths_and_bounds_reads() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for field in [
        "log",
        "run_id",
        "schema_version",
        "system_before",
        "system_after",
    ] {
        let mut invalid = report(root, 1, 0, true);
        invalid[field] = if field == "schema_version" {
            json!(2)
        } else {
            json!("../outside")
        };
        publish(root, &[invalid]);
        let catalog = manual::load(root).unwrap();
        assert!(catalog.entries.is_empty());
        assert!(!catalog.errors.is_empty());
    }
    fs::write(root.join("history.jsonl"), "{}\n".repeat(1001)).unwrap();
    assert!(
        manual::load(root).is_err(),
        "line count is bounded before collecting all lines"
    );
    fs::remove_file(root.join("history.jsonl")).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", root.join("history.jsonl")).unwrap();
    assert!(!manual::load(root).unwrap().errors.is_empty());
    assert!(manual::read_log(&root.join("history.jsonl")).is_err());
    let log = root.join("rebuild-test.success.log");
    fs::write(
        &log,
        (0..150).map(|i| format!("line {i}\n")).collect::<String>(),
    )
    .unwrap();
    let (text, truncated) = manual::read_log(&log).unwrap();
    assert!(truncated);
    assert_eq!(text.lines().count(), 100);
    assert!(text.ends_with("line 149"));
    fs::write(&log, "a".repeat(100000)).unwrap();
    let (text, truncated) = manual::read_log(&log).unwrap();
    assert!(truncated && text.len() <= 32768);
    fs::set_permissions(&log, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(manual::read_log(&log).is_err());
}
#[test]
fn malformed_ledger_records_and_markers_do_not_hide_valid_reports() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut running = report(root, 2, 0, true);
    running["status"] = json!("running");
    publish(root, &[running]);
    let catalog = manual::load(root).unwrap();
    assert!(catalog.entries.is_empty());
    assert!(catalog.errors[0].contains("Running record in completed"));
    fs::write(
        root.join("history.jsonl"),
        " ".repeat(manual::REPORT_MAX_BYTES + 1),
    )
    .unwrap();
    assert!(manual::load(root).unwrap().errors[0].contains("exceeds read limit"));
    let valid = report(root, 1, 0, true);
    fs::write(
        root.join("history.jsonl"),
        format!("{}{valid}\n", "{}\n".repeat(12)),
    )
    .unwrap();
    fs::write(
        root.join("rebuild-wrong.running.log.run.json"),
        valid.to_string(),
    )
    .unwrap();
    let catalog = manual::load(root).unwrap();
    assert_eq!(catalog.errors.len(), 8);
    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.entries[0].run.outcome, Outcome::Activated);
    fs::remove_file(root.join("history.jsonl")).unwrap();
    let catalog = manual::load(root).unwrap();
    assert!(catalog.errors[0].contains("Rebuild marker identity mismatch"));
}

#[tokio::test]
async fn rebuild_watch_ignores_log_chatter_but_observes_terminal_publication() {
    let directory = tempfile::tempdir().unwrap();
    let mut watch = watch::Watch::new_rebuilds();
    watch.refresh(directory.path());
    fs::write(
        directory.path().join("rebuild-test.running.log"),
        "build output",
    )
    .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(150), watch.wait(false))
            .await
            .is_err()
    );
    publish(directory.path(), &[report(directory.path(), 1, 0, true)]);
    tokio::time::timeout(Duration::from_secs(2), watch.wait(false))
        .await
        .unwrap();
}
#[test]
fn completed_reports_survive_turso_import_without_the_legacy_ledger() {
    let root = tempfile::tempdir().unwrap();
    let mut large = report(root.path(), 1, 0, true);
    large["store_paths_copied"] = json!(vec!["/nix/store/diagnostic-path"; 6000]);
    assert!(large.to_string().len() > shelllist_update_status::HISTORY_MAX_BYTES);
    publish(root.path(), &[large]);
    let original = fs::read(root.path().join("history.jsonl")).unwrap();
    let before = super::manual::load(root.path()).unwrap();
    assert!(before.errors.is_empty(), "{:?}", before.errors);
    assert_eq!(before.entries.len(), 1);
    super::manual::import_history(root.path()).unwrap();
    super::manual::import_history(root.path()).unwrap();
    assert_eq!(
        fs::read(root.path().join("history.jsonl")).unwrap(),
        original
    );
    let rows = shelllist_update_store::Store::read_namespace(
        &root.path().join("manual-turso-v1.db"),
        "manual",
        false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.len() < shelllist_update_status::HISTORY_MAX_BYTES);
    assert!(!rows[0].1.contains("store_paths_copied"));

    // Reject an oversized report without replacing an already-published ledger.
    fs::write(
        root.path().join("history.jsonl"),
        " ".repeat(manual::REPORT_MAX_BYTES + 1),
    )
    .unwrap();
    assert!(super::manual::import_history(root.path()).is_err());
    std::fs::remove_file(root.path().join("history.jsonl")).unwrap();
    let after = super::manual::load(root.path()).unwrap();
    assert_eq!(after.entries.len(), 1);
    assert_eq!(after.entries[0].run, before.entries[0].run);
    assert_eq!(after.entries[0].manual_log, before.entries[0].manual_log);
}
