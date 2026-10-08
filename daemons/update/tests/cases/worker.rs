use crate::common::{Fixture, cli};
use std::{fs, process::Command};
use update_worker::{
    config::Config,
    fs::lock,
    job::Job,
    vendor::{Operation, Tool},
    worker,
};

fn job(name: &str) -> Job {
    Job::parse(&[name.into()]).unwrap()
}

#[test]
fn cli_accepts_only_finite_operations_and_has_no_configuration_override() {
    let binary = env!("CARGO_BIN_EXE_update-worker");
    for args in [vec!["--help"], vec!["--version"], vec![]] {
        assert!(cli(binary, &args).status.success());
    }
    for args in [
        vec!["exec"],
        vec!["run-delayed; reboot"],
        vec!["run-delayed", "evil"],
        vec!["approve-current"],
        vec!["approve-current", "relative"],
        vec!["check-delayed", "now"],
        vec!["--config", "/tmp/evil"],
    ] {
        assert!(Job::parse(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()).is_err());
        assert!(!cli(binary, &args).status.success());
    }
    assert_eq!(
        job("ai-update"),
        Job::Vendor(Operation::Update(Tool::ALL.to_vec(), false))
    );
    assert_eq!(job("ai-stale"), Job::Vendor(Operation::Stale));
    assert_eq!(
        Job::parse(&["check-delayed".into()]).unwrap(),
        Job::Check(false)
    );
    assert_eq!(
        Job::parse(&["check-delayed".into(), "auto".into()]).unwrap(),
        Job::Check(true)
    );
    assert_eq!(
        Job::parse(&["approve-current".into(), "/manifest".into()]).unwrap(),
        Job::Approve("/manifest".into())
    );
}

#[test]
fn runtime_configuration_rejects_relative_paths_and_ambiguous_search_paths() {
    let f = Fixture::new();
    f.config.validate().unwrap();
    let base = serde_json::to_value(&f.config).unwrap();
    for field in [
        "flake_directory",
        "state_directory",
        "ai_state_directory",
        "local_build_helper",
        "deployment_lock",
        "active_system",
        "system_profile",
    ] {
        let mut value = base.clone();
        value[field] = "relative".into();
        assert!(
            serde_json::from_value::<Config>(value)
                .unwrap()
                .validate()
                .is_err(),
            "{field}"
        );
    }
    for (field, values) in [
        ("username", vec!["", "-root"]),
        ("runtime_path", vec!["", ".:/bin", "/bin:", ":/bin"]),
    ] {
        for value in values {
            let mut config = base.clone();
            config[field] = value.into();
            assert!(
                serde_json::from_value::<Config>(config)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
}

#[test]
fn runtime_probe_is_read_only_and_requires_all_packaged_tools() {
    let mut f = Fixture::new();
    for tool in ["git", "nix-store", "runuser"] {
        f.effect(tool, "touch");
    }
    f.config.runtime_path = f.root().join("bin").to_str().unwrap().into();
    worker::check_runtime(&f.config).unwrap();
    assert!(f.calls().is_empty());
    assert!(!f.root().join("effect").exists());
    assert!(!f.root().join("state/jobs").exists());
    fs::remove_file(f.root().join("bin/nix-store")).unwrap();
    assert!(worker::check_runtime(&f.config).is_err());
    // In package builds, also probe the actual immutable embedded configuration.
    let output = Command::new(env!("CARGO_BIN_EXE_update-worker"))
        .env_clear()
        .env("PATH", "/missing")
        .arg("check-runtime")
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        option_env!("UPDATE_WORKER_CONFIG_FILE").is_some()
    );
    if option_env!("UPDATE_WORKER_CONFIG_FILE").is_some() && !nix::unistd::geteuid().is_root() {
        let denied = Command::new(env!("CARGO_BIN_EXE_ai-tools"))
            .args(["update", "claude"])
            .env_clear()
            .output()
            .unwrap();
        assert_eq!(denied.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&denied.stderr).contains("updates require root"));
    }
}

#[tokio::test]
async fn family_contention_preserves_active_status_and_approval_returns_75() {
    let f = Fixture::new();
    fs::create_dir(f.root().join("state/jobs")).unwrap();
    fs::write(f.root().join("state/jobs/system.json"), "active").unwrap();
    let held = lock(&f.root().join("state/jobs/system.lock"), true)
        .unwrap()
        .unwrap();
    assert_eq!(worker::execute(&f.config, Job::Run).await.unwrap(), 0);
    assert_eq!(
        worker::execute(&f.config, Job::Approve("/manifest".into()))
            .await
            .unwrap(),
        75
    );
    assert_eq!(f.read("state/jobs/system.json"), b"active");
    assert!(f.calls().is_empty());
    drop(held);
    assert!(
        lock(&f.root().join("state/jobs/system.lock"), false)
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn deployment_and_state_locks_block_effects_without_deadlocking_approval() {
    let f = Fixture::new();
    let held = lock(&f.config.deployment_lock, false).unwrap().unwrap();
    assert_eq!(worker::execute(&f.config, Job::Run).await.unwrap(), 0);
    assert_eq!(f.json("state/jobs/system.json")["phase"], "skipped");
    let state = lock(&f.root().join("state/update.lock"), true)
        .unwrap()
        .unwrap();
    // An interactive rebuild already holds the deployment lock. Approval must
    // reach the state lock and report contention, rather than taking it again.
    assert_eq!(
        worker::execute(&f.config, Job::Approve("/manifest".into()))
            .await
            .unwrap(),
        75
    );
    drop(held);
    assert_eq!(worker::execute(&f.config, Job::Run).await.unwrap(), 0);
    assert_eq!(f.json("state/jobs/system.json")["phase"], "skipped");
    assert!(f.calls().is_empty());
    drop(state);
}

#[tokio::test]
async fn failed_status_publication_stops_before_effects_and_releases_family_lock() {
    let f = Fixture::new();
    fs::create_dir_all(f.root().join("state/jobs/ai-tools.json")).unwrap();
    assert!(worker::execute(&f.config, job("ai-update")).await.is_err());
    assert!(f.calls().is_empty());
    assert!(
        lock(&f.root().join("state/jobs/ai-tools.lock"), false)
            .unwrap()
            .is_some()
    );
    // A later phase publication failure must stop before building as well.
    fs::create_dir(f.root().join("status.json")).unwrap();
    let mut status =
        update_worker::job::Status::new(f.root().join("status.json"), &job("ai-stale")).unwrap();
    assert!(
        update_worker::vendor::batch(
            &f.config,
            &f.runner,
            &mut status,
            &update_worker::vendor::Operation::Stale,
            None::<&update_worker::vendor::discovery::Http>
        )
        .await
        .is_err()
    );
    assert!(f.calls().is_empty());
}

#[test]
fn job_failure_is_reported_without_publishing_or_using_caller_overrides() {
    let f = Fixture::new();
    // Missing immutable CA configuration fails before any network/build effect.
    let status = f
        .worker("ai-update")
        .env("NIXOS_UPDATE_STATE_DIR", f.root().join("evil-state"))
        .env("AI_TOOLS_STATE_DIR", f.root().join("evil-state"))
        .env("PYTHONPATH", "/evil")
        .env("BASH_ENV", "/evil")
        .env("UPDATE_WORKER_CONFIG_FILE", "/evil")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    let status = f.json("state/jobs/ai-tools.json");
    assert_eq!(status["status"], "failed");
    assert_eq!(status["phase"], "starting");
    assert_eq!(status["exit_code"], 1);
    assert!(status["finished_at"].is_number());
    assert_eq!(f.profile("ai/current"), f.root().join("old-profile"));
    assert!(!f.root().join("evil-state").exists());
    assert!(!f.root().join("ai/last-success").exists());
}

#[tokio::test]
async fn ai_lanes_share_a_family_but_publish_separate_status() {
    let f = Fixture::new();
    assert_eq!(job("ai-update").family(), job("ai-stale").family());
    assert_ne!(job("ai-update").lane(), job("ai-stale").lane());
    worker::execute(&f.config, job("ai-stale")).await.unwrap();
    assert_eq!(f.json("state/jobs/ai-tools-stale.json")["phase"], "stale");
    let before = f.read("state/jobs/ai-tools-stale.json");
    let held = lock(&f.root().join("state/jobs/ai-tools.lock"), false)
        .unwrap()
        .unwrap();
    assert_eq!(
        worker::execute(&f.config, job("ai-update")).await.unwrap(),
        75
    );
    assert!(!f.root().join("state/jobs/ai-tools.json").exists());
    assert_eq!(f.read("state/jobs/ai-tools-stale.json"), before);
    drop(held);
    assert!(
        lock(&f.root().join("state/jobs/ai-tools.lock"), false)
            .unwrap()
            .is_some()
    );
    assert!(f.calls().is_empty());
}
