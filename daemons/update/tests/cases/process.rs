use crate::common::{Fixture, terminate, wait_for};
use std::{fs, sync::atomic::Ordering, time::Duration};

/// A released descendant would have marked `escaped` within its delay.
async fn assert_no_escape(f: &Fixture) {
    f.mark("allow-effect");
    tokio::time::sleep(Duration::from_millis(850)).await;
    assert!(!f.root().join("escaped").exists());
}

#[tokio::test]
async fn subprocess_output_is_complete_bounded_and_not_success_on_error() {
    let f = Fixture::new();
    let output = f.effect("output", "output");
    assert_eq!(
        f.runner.run(output, &[] as &[&str]).await.unwrap(),
        b"complete output"
    );
    for role in ["exit-error", "huge-output"] {
        assert!(
            f.runner
                .run(f.effect(role, role), &[] as &[&str])
                .await
                .is_err(),
            "{role}"
        );
    }
}

#[tokio::test]
async fn subprocess_environment_is_allowlisted() {
    let f = Fixture::new();
    let bytes = f
        .runner
        .run(f.effect("environment", "environment"), &[] as &[&str])
        .await
        .unwrap();
    let env: std::collections::BTreeMap<String, String> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(env["PATH"], f.config.runtime_path);
    assert_eq!(
        env["HOME"],
        nix::unistd::User::from_uid(nix::unistd::geteuid())
            .unwrap()
            .unwrap()
            .dir
            .to_str()
            .unwrap()
    );
    assert_eq!(env["GIT_CONFIG_GLOBAL"], "/dev/null");
    assert_eq!(env["GIT_NO_REPLACE_OBJECTS"], "1");
    for key in env.keys() {
        assert!(
            [
                "PATH",
                "HOME",
                "LANG",
                "NIX_CONFIG",
                "GIT_CONFIG_NOSYSTEM",
                "GIT_CONFIG_GLOBAL",
                "GIT_NO_REPLACE_OBJECTS",
                "GIT_OPTIONAL_LOCKS"
            ]
            .contains(&key.as_str()),
            "leaked {key}"
        );
    }
}

#[tokio::test]
async fn normal_completion_kills_surviving_descendants() {
    let f = Fixture::new();
    f.runner
        .run(f.effect("orphan", "orphan"), &[] as &[&str])
        .await
        .unwrap();
    assert!(f.root().join("child-ready").exists());
    assert_no_escape(&f).await;
}

#[tokio::test]
async fn cancellation_or_abandoned_future_kills_all_descendants() {
    for mode in ["before-spawn", "running", "abandoned"] {
        let mut f = Fixture::new();
        if mode == "before-spawn" {
            f.runner.cancelled.store(true, Ordering::SeqCst);
            assert!(
                f.runner
                    .run(f.effect("touch", "touch"), &[] as &[&str])
                    .await
                    .is_err()
            );
            assert!(!f.root().join("effect").exists());
            continue;
        }
        f.runner.grace = Duration::from_millis(100);
        let r = f.runner.clone();
        let exe = f.effect("descendants", "descendants");
        let task = tokio::spawn(async move { r.run(exe, &[] as &[&str]).await });
        wait_for(&f.root().join("started")).await;
        if mode == "abandoned" {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        } else {
            f.runner.cancelled.store(true, Ordering::SeqCst);
            assert!(task.await.unwrap().is_err());
        }
        assert_no_escape(&f).await;
    }
}

#[tokio::test]
async fn source_command_cancellation_drains_nested_process_groups() {
    let f = Fixture::new();
    f.effect_at(&f.config.local_build_helper, "descendants");
    let mut command = f.worker("source");
    command.args(["preflight", f.config.flake_directory.to_str().unwrap()]);
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_for(&f.root().join("started")).await;
    assert!(!terminate(&mut child, 2).await.success());
    assert_no_escape(&f).await;
}

#[tokio::test]
async fn deadline_grants_term_cleanup_before_returning_failure() {
    let mut f = Fixture::new();
    f.runner.timeout = Duration::from_millis(500);
    f.runner.grace = Duration::from_millis(500);
    let error = f
        .runner
        .run(f.effect("graceful", "graceful"), &[] as &[&str])
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<update_worker::process::Interruption>(),
        Some(&update_worker::process::Interruption::TimedOut)
    );
    assert!(f.root().join("started").exists());
    assert!(f.root().join("cleaned").exists());
}

/// A fake system whose activation waits for the test's `release` marker and
/// dies on TERM (default disposition) without marking `activated`.
fn held_activation(f: &Fixture) -> std::path::PathBuf {
    let system = f.root().join("held-system");
    f.effect_at(&system.join("bin/switch-to-configuration"), "activation");
    system
}

#[tokio::test]
async fn an_interrupted_activation_is_not_signalled_and_reports_its_real_result() {
    for reason in ["cancelled", "deadline"] {
        let mut f = Fixture::new();
        f.runner.grace = Duration::from_millis(100);
        f.runner.activation_grace = Duration::from_secs(8);
        if reason == "deadline" {
            f.runner.timeout = Duration::from_millis(100);
        }
        let system = held_activation(&f);
        let r = f.runner.clone();
        let task = tokio::spawn(async move { r.activate(&system, "switch").await });
        wait_for(&f.root().join("started")).await;
        if reason == "cancelled" {
            f.runner.cancelled.store(true, Ordering::SeqCst);
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            !task.is_finished(),
            "{reason}: activation still owns the step"
        );
        f.mark("release");
        assert_eq!(task.await.unwrap().unwrap(), b"activated", "{reason}");
        assert!(f.root().join("activated").exists());
    }
}

#[tokio::test]
async fn activation_grace_is_bounded_and_ordinary_commands_keep_the_short_grace() {
    let mut f = Fixture::new();
    f.runner.grace = Duration::from_millis(100);
    f.runner.activation_grace = Duration::from_millis(600);
    let system = held_activation(&f);
    // An ordinary command running the same program is signalled at once.
    let r = f.runner.clone();
    let program = system.join("bin/switch-to-configuration");
    let task = tokio::spawn(async move { r.run(program, &["switch"]).await });
    wait_for(&f.root().join("started")).await;
    let cancelled = std::time::Instant::now();
    f.runner.cancelled.store(true, Ordering::SeqCst);
    let error = task.await.unwrap().unwrap_err();
    assert!(cancelled.elapsed() < Duration::from_millis(500));
    assert_eq!(
        error.downcast_ref::<update_worker::process::Interruption>(),
        Some(&update_worker::process::Interruption::Cancelled)
    );
    // An activation that outlives its grace is terminated like any group.
    fs::remove_file(f.root().join("started")).unwrap();
    f.runner.cancelled.store(false, Ordering::SeqCst);
    let r = f.runner.clone();
    let task = tokio::spawn(async move { r.activate(&system, "switch").await });
    wait_for(&f.root().join("started")).await;
    let cancelled = std::time::Instant::now();
    f.runner.cancelled.store(true, Ordering::SeqCst);
    assert!(task.await.unwrap().is_err());
    assert!(cancelled.elapsed() >= Duration::from_millis(600));
    f.mark("release");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !f.root().join("activated").exists(),
        "terminated, not completed"
    );
    // Production grants a real switch minutes, not the 2 s TERM grace.
    let production = update_worker::process::Runner::new("/unused");
    assert_eq!(
        production.activation_grace,
        update_worker::process::ACTIVATION_GRACE
    );
    assert!(production.activation_grace >= Duration::from_secs(5 * 60));
    assert_eq!(production.grace, Duration::from_secs(2));
}

#[test]
fn deployment_units_outlast_the_workers_activation_and_rollback() {
    let module = include_str!("../../nix/system-updates.nix");
    let unit = |name: &str| {
        module
            .split(&format!("{name} = deploymentUnit // {{"))
            .nth(1)
            .and_then(|unit| unit.split("\n      };").next())
            .unwrap()
            .to_owned()
    };
    assert!(module.contains("deploymentStop = \"30min\";"));
    // The units' start limits sit above these worker deadlines.
    use update_worker::job::Job;
    assert_eq!(
        Job::Update("0".repeat(16)).timeout(),
        Duration::from_secs(6 * 3600)
    );
    assert_eq!(Job::Recover.timeout(), Duration::from_secs(3600));
    // Activation (10 min) + restore (2 min profile + 2 min and 10 min switch).
    assert!(update_worker::process::ACTIVATION_GRACE <= Duration::from_secs(10 * 60));
    for (name, start) in [
        ("\"nixos-update-apply@\"", "\"6h 35min\""),
        ("nixos-update-recover", "\"1h 35min\""),
    ] {
        let unit = unit(name);
        assert!(unit.contains("TimeoutStopSec = deploymentStop;"), "{name}");
        assert!(
            unit.contains(&format!("TimeoutStartSec = {start};")),
            "{name}"
        );
        // systemd's TERM reaches the worker only; its children keep running.
        assert!(unit.contains("KillMode = \"mixed\";"), "{name}");
    }
    assert!(module.contains("restartIfChanged = false;"));
}
