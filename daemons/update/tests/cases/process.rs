use crate::common::{Fixture, wait_for};
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test]
async fn subprocess_output_is_complete_bounded_and_not_success_on_error() {
    let f = Fixture::new();
    let output = f.effect("output", "output");
    assert_eq!(
        f.runner.run(output, &[] as &[&str]).await.unwrap(),
        b"complete output"
    );
    assert!(
        f.runner
            .run(f.effect("failure", "exit-error"), &[] as &[&str])
            .await
            .is_err()
    );
    assert!(
        f.runner
            .run(f.effect("huge", "huge-output"), &[] as &[&str])
            .await
            .is_err()
    );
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
    f.mark("allow-effect");
    tokio::time::sleep(Duration::from_millis(850)).await;
    assert!(!f.root().join("escaped").exists());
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
        f.mark("allow-effect");
        tokio::time::sleep(Duration::from_millis(850)).await;
        assert!(!f.root().join("escaped").exists());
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
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child.id().unwrap() as i32),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    assert!(
        !tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    f.mark("allow-effect");
    tokio::time::sleep(Duration::from_millis(850)).await;
    assert!(!f.root().join("escaped").exists());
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
