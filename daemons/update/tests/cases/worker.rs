use crate::common::{Fixture, cli, strings};
use std::{fs, process::Command};
use update_worker::{
    fs::lock,
    job::Job,
    vendor::{Operation, Tool},
    worker,
};

fn job(name: &str) -> Job {
    Job::parse(&[name.into()]).unwrap()
}

#[tokio::test]
async fn a_failed_daily_check_is_published_and_does_not_run_again() {
    let f = Fixture::new();
    assert_eq!(
        worker::execute(&f.config, Job::CheckAll { daily: false })
            .await
            .unwrap(),
        1
    );
    let record = f.read("state/check.json");
    let job = f.read("state/jobs/system.json");
    let pending = f.json("state/pending.json");
    assert!(
        pending["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| { error.as_str().unwrap().contains("Application releases") })
    );
    assert_eq!(
        worker::execute(&f.config, Job::CheckAll { daily: true })
            .await
            .unwrap(),
        0
    );
    assert_eq!(f.read("state/check.json"), record);
    assert_eq!(f.read("state/jobs/system.json"), job);
    assert!(f.calls().iter().all(|args| !args.contains(&"build".into())));
}

#[test]
fn cli_accepts_only_finite_operations_and_has_no_configuration_override() {
    let binary = env!("CARGO_BIN_EXE_update-worker");
    for args in [vec!["--help"], vec!["--version"], vec![]] {
        assert!(cli(binary, &args).status.success());
    }
    for args in [
        vec!["exec"],
        vec!["update; reboot"],
        vec!["update", "0123456789ABCDEF"],
        vec!["update", "0123456789abcde"],
        vec!["update", "../../etc/passwd"],
        vec!["check", "evil"],
        vec!["run-delayed"],
        vec!["check-delayed"],
        vec!["approve-current"],
        vec!["approve-current", "relative"],
        vec!["approve-current", "/manifest", "relative.lock"],
        vec!["--config", "/tmp/evil"],
    ] {
        assert!(Job::parse(&strings(&args)).is_err());
        assert!(!cli(binary, &args).status.success());
    }
    assert_eq!(
        job("ai-update"),
        Job::Vendor(Operation::Update(Tool::ALL.to_vec(), false))
    );
    assert_eq!(job("ai-stale"), Job::Vendor(Operation::Stale));
    assert_eq!(job("check"), Job::CheckOnly);
    assert_eq!(
        Job::parse(&["update".into(), "0123456789abcdef".into()]).unwrap(),
        Job::Update("0123456789abcdef".into())
    );
    assert_eq!(
        Job::parse(&strings(&[
            "approve-current",
            "/manifest",
            "/deployed.lock"
        ]))
        .unwrap(),
        Job::Approve("/manifest".into(), Some("/deployed.lock".into()))
    );
    assert_eq!(
        Job::parse(&["approve-current".into(), "/manifest".into()]).unwrap(),
        Job::Approve("/manifest".into(), None)
    );
}

#[test]
fn runtime_probe_is_read_only_and_requires_all_packaged_tools() {
    let mut f = Fixture::new();
    for tool in ["git", "nix-store", "runuser", "systemctl"] {
        f.effect(tool, "touch");
    }
    f.config.runtime_path = f.root().join("bin").to_str().unwrap().into();
    f.config.validate().unwrap();
    worker::check_runtime(&f.config).unwrap();
    // Probe configuration trust rules without fixing every private field's layout.
    let mut invalid = f.config.clone();
    invalid.flake_directory = "relative".into();
    assert!(invalid.validate().is_err());
    for (path, user) in [
        (".:/bin", "user"),
        ("/bin:", "user"),
        ("/bin", "-root"),
        ("/bin", ""),
    ] {
        let mut invalid = f.config.clone();
        invalid.runtime_path = path.into();
        invalid.username = user.into();
        assert!(invalid.validate().is_err());
    }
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
    assert_eq!(worker::execute(&f.config, Job::CheckOnly).await.unwrap(), 0);
    for job in [
        Job::Approve("/manifest".into(), None),
        Job::Update("0123456789abcdef".into()),
    ] {
        assert_eq!(worker::execute(&f.config, job).await.unwrap(), 75);
    }
    assert_eq!(f.read("state/jobs/system.json"), b"active");
    assert!(f.calls().is_empty());
    drop(held);
    assert!(
        lock(&f.root().join("state/jobs/system.lock"), false)
            .unwrap()
            .is_some()
    );
}

fn update() -> Job {
    Job::Update("0123456789abcdef".into())
}

#[tokio::test]
async fn deployment_and_state_locks_block_effects_without_deadlocking_approval() {
    let f = Fixture::new();
    let held = lock(&f.config.deployment_lock, false).unwrap().unwrap();
    // The owner asked for this update: contention is a named failure, not a skip.
    assert_eq!(worker::execute(&f.config, update()).await.unwrap(), 1);
    let status = f.json("state/jobs/system.json");
    assert!(
        status["error"]
            .as_str()
            .unwrap()
            .contains("deployment lock")
    );
    let state = lock(&f.root().join("state/update.lock"), true)
        .unwrap()
        .unwrap();
    // An interactive rebuild already holds the deployment lock. Approval must
    // reach the state lock and report contention, rather than taking it again.
    assert_eq!(
        worker::execute(&f.config, Job::Approve("/manifest".into(), None))
            .await
            .unwrap(),
        75
    );
    drop(held);
    assert_eq!(worker::execute(&f.config, update()).await.unwrap(), 75);
    assert_eq!(f.json("state/jobs/system.json")["phase"], "skipped");
    assert!(f.calls().is_empty());
    drop(state);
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
    assert!(status["error"].as_str().unwrap().contains("No such file"));
    assert_eq!(status["exit_code"], 1);
    assert!(status["finished_at"].is_number());
    assert_eq!(f.profile("ai/current"), f.root().join("old-profile"));
    assert!(!f.root().join("evil-state").exists());
    assert!(!f.root().join("ai/last-success").exists());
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
