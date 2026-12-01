use crate::common::Fixture;
use std::fs;
use update_worker::{
    job::Job,
    transaction::{self, Transaction},
};

/// A plan no pending set has: the job runs recovery and retirement, then refuses.
fn stale_update() -> Job {
    Job::Update("0123456789abcdef".into())
}

#[tokio::test]
async fn approval_requires_verified_manifest_revision_lock_and_source_identity() {
    let f = Fixture::system().await;
    let identity = f.manifest().await;
    f.write_json("manifest.json", &identity);
    f.system_job(Job::Approve(f.root().join("manifest.json"), None))
        .await
        .unwrap();
    let approved = transaction::read_approval(&f.config).unwrap().unwrap();
    // Durable approval identity must remain compatible with the pre-refactor
    // sorted JSON encoding of the committed source (excluding flake.lock).
    assert_eq!(
        approved.source_hash,
        "9bb7e8ff19d5014898f888e64eb7328ccb0d57659cac30ff59a27cee1877161f"
    );
    for field in ["revision", "configuration", "lock"] {
        let mut wrong = identity.clone();
        if field == "lock" {
            wrong[field][2] = "wrong".into();
        } else {
            wrong[field] = "wrong".into();
        }
        f.write_json("manifest.json", &wrong);
        assert!(
            f.system_job(Job::Approve(f.root().join("manifest.json"), None))
                .await
                .is_err()
        );
        assert_eq!(
            transaction::read_approval(&f.config).unwrap(),
            Some(approved.clone())
        );
    }
    let mut rejected = identity;
    rejected["eligible"] = false.into();
    f.write_json("manifest.json", &rejected);
    assert!(
        f.system_job(Job::Approve(f.root().join("manifest.json"), None))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn post_boot_recovery_approves_the_captured_revision_not_current_head() {
    let f = Fixture::system().await;
    let revision = f.git(&["rev-parse", "HEAD"]);
    let mut tx = Transaction::begin(
        &f.config,
        transaction::approval(
            revision.clone(),
            f.root().join("candidate"),
            b"candidate-lock",
            "source-identity".into(),
        ),
    )
    .unwrap();
    transaction::install_lock(&f.config, b"candidate-lock").unwrap();
    tx.phase(&f.config, transaction::Phase::BootStaged).unwrap();
    f.point_at_candidate(&f.config.active_system);
    fs::write(f.config.flake_directory.join("source"), "concurrent").unwrap();
    f.commit("concurrent");
    // Any system job recovers first; this one then refuses its stale plan.
    assert!(f.system_job(stale_update()).await.is_err());
    assert_eq!(
        transaction::read_approval(&f.config)
            .unwrap()
            .unwrap()
            .revision,
        revision
    );
    assert!(!Transaction::path(&f.config).exists());
    assert!(f.calls().is_empty());
}

#[tokio::test]
async fn committed_recovery_finishes_without_deploying_again() {
    let f = Fixture::system().await;
    let mut tx = Transaction::begin(
        &f.config,
        transaction::approval(
            "verified".into(),
            f.root().join("candidate"),
            b"candidate-lock",
            "identity".into(),
        ),
    )
    .unwrap();
    transaction::install_lock(&f.config, b"candidate-lock").unwrap();
    tx.publish(&f.config).unwrap();
    for _ in 0..2 {
        assert!(f.system_job(stale_update()).await.is_err());
    }
    assert!(f.calls().is_empty());
    assert_eq!(f.read("flake/flake.lock"), b"candidate-lock");
    assert!(!f.root().join("switch-mode").exists());
    assert!(!Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn the_retired_scheduled_lane_leaves_nothing_actionable() {
    let f = Fixture::system().await;
    let delayed = f.root().join("state/delayed");
    fs::create_dir_all(&delayed).unwrap();
    for name in [
        "queue.json",
        "first-seen",
        "ready.json",
        "auto-apply",
        "ready-revision",
    ] {
        fs::write(delayed.join(name), "legacy").unwrap();
    }
    std::os::unix::fs::symlink(f.root().join("candidate"), delayed.join("system")).unwrap();
    let candidate = shelllist_update_status::Candidate {
        revision: "legacy".into(),
        source_hash: "a".repeat(64),
        lock_hash: "b".repeat(64),
        base_hash: "c".repeat(64),
        created_at: 1,
        auto_apply: true,
        system: f.root().join("candidate"),
    };
    update_worker::readiness::publish(&delayed, Some(candidate)).unwrap();
    assert!(f.system_job(stale_update()).await.is_err());
    for name in [
        "queue.json",
        "first-seen",
        "ready.json",
        "auto-apply",
        "ready-revision",
        "system",
    ] {
        assert!(
            update_worker::fs::optional_metadata(&delayed.join(name))
                .unwrap()
                .is_none(),
            "{name}"
        );
    }
    let public =
        shelllist_update_status::Readiness::decode(&f.read("state/delayed/readiness.json"))
            .unwrap();
    assert!(!public.ready && public.candidate.is_none());
    // Nothing was discovered, built or staged.
    assert!(f.calls().is_empty());
    assert_eq!(f.profile("profile"), f.root().join("original"));
    for retired in [
        "check-delayed",
        "run-delayed",
        "catch-up-delayed",
        "apply-delayed",
    ] {
        assert!(Job::parse(&[retired.into()]).is_err(), "{retired}");
    }
}

#[tokio::test]
async fn explicit_retained_rollback_records_exact_target_and_recovers_failed_activation() {
    for failed in [false, true] {
        let f = Fixture::system().await;
        f.mark("rollback-mode");
        std::os::unix::fs::symlink(f.root().join("original"), f.root().join("profile-4-link"))
            .unwrap();
        std::os::unix::fs::symlink(f.root().join("candidate"), f.root().join("profile-19-link"))
            .unwrap();
        let selected = f.root().join("candidate");
        let held = update_worker::fs::lock(&f.config.deployment_lock, false)
            .unwrap()
            .unwrap();
        assert!(
            update_worker::rollback::activate(&f.config, &f.runner, &selected)
                .await
                .is_err()
        );
        drop(held);
        if failed {
            f.mark("fail-switch");
        }
        let result = update_worker::rollback::activate(&f.config, &f.runner, &selected).await;
        assert_eq!(result.is_err(), failed);
        let expected = f.root().join(if failed { "original" } else { "candidate" });
        assert_eq!(f.profile("active"), expected);
        assert_eq!(f.profile("profile"), expected);
        assert_eq!(
            f.profile("state/previous-system"),
            f.root().join("original")
        );
        assert!(!f.root().join("state/rollback.json").exists());
        let history = f.json("state/generations/transitions.json");
        assert_eq!(history[0]["system_after"], selected.to_str().unwrap());
        assert_eq!(history[0]["deployed"], !failed);
        assert!(
            update_worker::rollback::activate(&f.config, &f.runner, &f.root().join("unretained"))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn interrupted_rollback_command_finishes_its_activation_before_releasing_the_lock() {
    use crate::common::wait_for;
    use std::time::Duration;
    let f = Fixture::system().await;
    f.mark("rollback-mode");
    std::os::unix::fs::symlink(f.root().join("original"), f.root().join("profile-4-link")).unwrap();
    std::os::unix::fs::symlink(f.root().join("candidate"), f.root().join("profile-19-link"))
        .unwrap();
    let selected = f.root().join("candidate");
    // The candidate activation runs until released; TERM would kill it.
    f.mark("hold-switch");
    let mut command = f.worker("admin");
    command.args(["rollback-generation", selected.to_str().unwrap()]);
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_for(&f.root().join("started")).await;
    let pid = nix::unistd::Pid::from_raw(child.id().unwrap() as i32);
    // Ctrl-C at the terminal running `sudo update-worker rollback-generation`.
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGINT).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(child.try_wait().unwrap().is_none(), "cleanup still running");
    assert!(
        update_worker::fs::lock(&f.config.deployment_lock, false)
            .unwrap()
            .is_none(),
        "the deployment lock outlives the activation"
    );
    assert!(f.root().join("state/rollback.json").exists());
    f.mark("release-switch");
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(143), "reported as interrupted");
    // The activation completed and was recorded; nothing is left to recover.
    assert_eq!(f.profile("active"), selected);
    assert_eq!(f.profile("profile"), selected);
    assert!(!f.root().join("state/rollback.json").exists());
    assert_eq!(
        f.json("state/generations/transitions.json")[0]["deployed"],
        true
    );
    assert!(
        update_worker::fs::lock(&f.config.deployment_lock, false)
            .unwrap()
            .is_some()
    );
}
