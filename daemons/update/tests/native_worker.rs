mod common;
use common::Fixture;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use update_worker::job::{Job, Phase};

#[test]
fn status_schema_is_readable_atomic_and_errors_are_generic() {
    let f = Fixture::new();
    let mut status = f.status(Job::Run);
    status.phase(Phase::Building).unwrap();
    status.finish(1).unwrap();
    let path = f.root().join("status.json");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["status"], "failed");
    assert_eq!(value["phase"], "building");
    assert_eq!(value["exit_code"], 1);
    assert_eq!(value["pid"], std::process::id());
    assert!(!value["boot_id"].as_str().unwrap().is_empty());
    assert!(!value["process_start"].as_str().unwrap().is_empty());
    assert!(value["finished_at"].as_u64().is_some());
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(
        !value["error"]
            .as_str()
            .unwrap()
            .contains(f.root().to_str().unwrap())
    );
}
#[test]
fn cli_rejects_arbitrary_effects_and_has_no_caller_selected_config() {
    let binary = env!("CARGO_BIN_EXE_update-worker");
    assert!(
        Command::new(binary)
            .arg("--help")
            .status()
            .unwrap()
            .success()
    );
    assert!(
        !Command::new(binary)
            .args(["run-delayed", "evil"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        !Command::new(binary)
            .args(["--config", "/tmp/evil"])
            .status()
            .unwrap()
            .success()
    );
}
#[test]
fn ai_lanes_share_a_family_but_not_status_path() {
    assert_eq!(Job::AiUpdate.family(), Job::AiStale.family());
    assert_ne!(Job::AiUpdate.lane(), Job::AiStale.lane());
}
#[tokio::test]
async fn cancellation_before_spawn_has_no_effect() {
    let f = Fixture::new();
    let marker = f.root().join("effect");
    f.runner
        .cancelled
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(f.runner.run("touch", &[marker.as_os_str()]).await.is_err());
    assert!(!marker.exists());
}
