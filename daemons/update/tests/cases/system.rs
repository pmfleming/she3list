use crate::common::Fixture;
use std::fs;
use update_worker::{
    job::{Job, now},
    transaction::{self, Transaction},
};

#[tokio::test]
async fn quarantine_freezes_delayed_inputs_then_stages_only_for_next_boot() {
    let mut f = Fixture::system().await;
    f.system_job(Job::Check(true)).await.unwrap();
    let frozen = f.read("state/delayed/queue.json");
    fs::write(f.root().join("stable-revision"), "too-new").unwrap();
    fs::write(f.root().join("fast-revision"), "late-fast").unwrap();
    f.system_job(Job::Run).await.unwrap();
    assert_eq!(f.read("state/delayed/queue.json"), frozen);
    assert_eq!(f.json("status.json")["phase"], "queued");
    assert!(!f.root().join("switch-mode").exists());
    f.config.delay_seconds = 0;
    f.system_job(Job::Run).await.unwrap();
    assert_eq!(
        f.json("flake/flake.lock")["nodes"]["stable"]["locked"]["rev"],
        "new-stable"
    );
    assert_eq!(
        f.json("flake/flake.lock")["nodes"]["fast"]["locked"]["rev"],
        "late-fast"
    );
    let builds: Vec<_> = f
        .calls()
        .into_iter()
        .filter(|args| args[0] == "build")
        .collect();
    assert_eq!(builds.len(), 2);
    let target = format!(
        "#nixosConfigurations.{}.config.system.build.toplevel",
        f.config.host_name
    );
    for args in builds {
        assert!(args.iter().any(|arg| arg == "--no-update-lock-file"));
        assert_eq!(args.iter().filter(|arg| arg.ends_with(&target)).count(), 1);
    }
    assert_eq!(f.read("switch-mode"), b"boot\n");
    assert_eq!(f.json("status.json")["phase"], "staged");
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert_eq!(f.profile("profile"), f.root().join("candidate"));
    assert!(!Transaction::path(&f.config).exists());
    assert!(!f.root().join("state/delayed/ready.json").exists());
}

#[tokio::test]
async fn delayed_update_preserves_committed_symlinks() {
    let mut f = Fixture::system().await;
    // Package checks execute the actual native helper, with Nix intercepted by
    // the fixture. No interpreter or alternate snapshot implementation.
    if let Some(helper) = std::env::var_os("UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER") {
        f.config.local_build_helper = helper.into();
    }
    fs::create_dir(f.config.flake_directory.join("dir")).unwrap();
    fs::write(f.config.flake_directory.join("dir/file"), "nested").unwrap();
    let links = [
        ("source-link", "source"),
        ("dir-link", "dir"),
        ("dir/relative", "../source-link"),
    ];
    for (name, target) in links {
        std::os::unix::fs::symlink(target, f.config.flake_directory.join(name)).unwrap();
    }
    f.commit("valid internal symlinks");
    f.approve().await;
    let mut stage = f.source().stage().await.unwrap();
    let source_hash = stage.identity().unwrap();
    for _ in 0..2 {
        f.source().prepare(&mut stage).await.unwrap();
        assert_eq!(stage.identity().unwrap(), source_hash);
        for (name, target) in links {
            assert_eq!(
                fs::read_link(stage.path.join(name)).unwrap(),
                std::path::Path::new(target)
            );
        }
        assert_eq!(
            fs::read(stage.path.join("dir/relative")).unwrap(),
            b"committed"
        );
        assert_eq!(
            fs::read(stage.path.join("dir-link/file")).unwrap(),
            b"nested"
        );
    }
    let workspaces: Vec<_> = stage
        .workspaces
        .iter()
        .map(|w| w.path().to_owned())
        .collect();
    f.ready().await;
    f.system_job(Job::Apply).await.unwrap();
    assert_eq!(f.read("switch-mode"), b"boot\n");
    assert_eq!(
        transaction::read_approval(&f.config)
            .unwrap()
            .unwrap()
            .source_hash,
        source_hash
    );
    for (name, target) in links {
        assert_eq!(
            fs::read_link(f.config.flake_directory.join(name)).unwrap(),
            std::path::Path::new(target)
        );
    }
    // Local-source roots must survive subsequent preparation and the build.
    assert!(workspaces.iter().all(|w| w.exists()));
    drop(stage);
    assert!(workspaces.iter().all(|w| !w.exists()));
}

#[tokio::test]
async fn saved_candidate_must_equal_independently_verified_system() {
    let mut f = Fixture::system().await;
    f.ready().await;
    f.mark("wrong-candidate");
    assert!(f.system_job(Job::Apply).await.is_err());
    assert!(!f.root().join("switch-mode").exists());
    assert!(!Transaction::path(&f.config).exists());
    assert!(!f.root().join("state/delayed/ready.json").exists());
}

#[tokio::test]
async fn failed_boot_restores_profile_lock_and_complete_approval() {
    let mut f = Fixture::system().await;
    f.ready().await;
    let lock = f.read("flake/flake.lock");
    let approval = transaction::read_approval(&f.config).unwrap();
    f.mark("fail-switch");
    assert!(f.system_job(Job::Apply).await.is_err());
    assert_eq!(f.read("flake/flake.lock"), lock);
    assert_eq!(transaction::read_approval(&f.config).unwrap(), approval);
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert_eq!(f.read("switch-original-mode"), b"boot");
    assert!(!Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn only_an_approved_unchanged_baseline_may_discover_updates() {
    for scenario in [
        "no-approval",
        "dirty",
        "hidden",
        "skip-worktree",
        "unapproved-commit",
        "lock",
        "active-system",
    ] {
        let f = Fixture::system().await;
        match scenario {
            "no-approval" => fs::remove_file(f.root().join("state/approval.json")).unwrap(),
            "lock" => fs::write(f.config.flake_directory.join("flake.lock"), "unapproved").unwrap(),
            "active-system" => f.point_at_candidate(&f.config.active_system),
            _ => {
                if scenario == "hidden" {
                    f.git(&["update-index", "--assume-unchanged", "source"]);
                }
                if scenario == "skip-worktree" {
                    f.git(&["update-index", "--skip-worktree", "source"]);
                }
                fs::write(f.config.flake_directory.join("source"), "unapproved").unwrap();
                if scenario == "unapproved-commit" {
                    f.commit("unapproved");
                }
            }
        }
        f.system_job(Job::Run).await.unwrap();
        assert_eq!(f.json("status.json")["phase"], "blocked", "{scenario}");
        assert!(f.calls().is_empty(), "{scenario}");
        assert!(!f.root().join("state/delayed/last-check").exists());
    }
}

#[tokio::test]
async fn catchup_checks_missing_expired_or_future_timestamps_but_skips_recent_checks() {
    for stamp in [
        None,
        Some(0),
        Some(now() - 86400),
        Some(now() + 86400),
        Some(now()),
    ] {
        let f = Fixture::system().await;
        fs::create_dir(f.root().join("state/delayed")).unwrap();
        if let Some(stamp) = stamp {
            fs::write(f.root().join("state/delayed/last-check"), stamp.to_string()).unwrap();
        }
        f.system_job(Job::CatchUp).await.unwrap();
        let recent = stamp.is_some_and(|s| s > 0 && s <= now() && now() - s < 86400);
        assert_eq!(f.calls().is_empty(), recent);
        assert_eq!(
            f.json("status.json")["phase"],
            if recent { "skipped" } else { "queued" }
        );
    }
}

#[tokio::test]
async fn approval_requires_verified_manifest_revision_lock_and_source_identity() {
    let f = Fixture::system().await;
    let identity = f.manifest().await;
    f.write_json("manifest.json", &identity);
    f.system_job(Job::Approve(f.root().join("manifest.json")))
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
            f.system_job(Job::Approve(f.root().join("manifest.json")))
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
        f.system_job(Job::Approve(f.root().join("manifest.json")))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn helper_source_mutation_is_rejected_before_building() {
    let f = Fixture::system().await;
    f.mark("change-helper-source");
    assert!(f.system_job(Job::Check(true)).await.is_err());
    assert!(f.calls().is_empty());
}

#[tokio::test]
async fn check_or_build_failure_never_publishes_a_ready_candidate() {
    for step in ["check", "build"] {
        let mut f = Fixture::system().await;
        f.system_job(Job::Check(true)).await.unwrap();
        f.config.delay_seconds = 0;
        f.mark(&format!("fail-{step}"));
        assert!(f.system_job(Job::Run).await.is_err());
        assert!(!f.root().join("state/delayed/ready.json").exists());
        assert!(!f.root().join("switch-mode").exists());
    }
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
    f.system_job(Job::Apply).await.unwrap();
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
async fn baseline_is_rechecked_after_independent_verification() {
    let mut f = Fixture::system().await;
    f.ready().await;
    let lock = f.read("flake/flake.lock");
    f.mark("edit-during-verify");
    f.system_job(Job::Apply).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "blocked");
    assert_eq!(f.read("flake/flake.lock"), lock);
    assert!(!Transaction::path(&f.config).exists());
    assert!(!f.root().join("switch-mode").exists());
}

#[tokio::test]
async fn manual_checks_leave_ready_updates_pending_until_explicit_apply() {
    let mut f = Fixture::system().await;
    f.ready().await;
    assert_eq!(f.json("state/delayed/ready.json")["auto_apply"], false);
    assert!(!f.root().join("switch-mode").exists());
    let calls = f.calls();
    f.system_job(Job::Check(false)).await.unwrap();
    assert_eq!(f.calls(), calls);
    assert!(!f.root().join("switch-mode").exists());
    f.system_job(Job::Apply).await.unwrap();
    assert_eq!(f.read("switch-mode"), b"boot\n");
}

#[tokio::test]
async fn committing_the_already_approved_lock_can_advance_baseline_revision() {
    let f = Fixture::system().await;
    let mut lock = f.json("flake/flake.lock");
    lock["nodes"]["fast"]["locked"]["rev"] = "installed".into();
    f.write_json("flake/flake.lock", &lock);
    f.approve().await;
    let before = transaction::read_approval(&f.config).unwrap().unwrap();
    f.commit("record installed lock");
    f.system_job(Job::Check(false)).await.unwrap();
    let after = transaction::read_approval(&f.config).unwrap().unwrap();
    assert_ne!(before.revision, after.revision);
    assert_eq!(after.revision, f.git(&["rev-parse", "HEAD"]));
    assert_eq!(before.source_hash, after.source_hash);
    assert_eq!(before.lock_hash, after.lock_hash);
}

#[tokio::test]
async fn changed_approved_baseline_discards_the_old_quarantine_candidate() {
    let f = Fixture::system().await;
    f.system_job(Job::Check(true)).await.unwrap();
    let before = f.json("state/delayed/queue.json");
    let mut lock = f.json("flake/flake.lock");
    lock["nodes"]["stable"]["locked"]["rev"] = "manual-baseline".into();
    f.write_json("flake/flake.lock", &lock);
    f.approve().await;
    fs::write(f.root().join("stable-revision"), "new-candidate").unwrap();
    f.system_job(Job::Check(true)).await.unwrap();
    let after = f.json("state/delayed/queue.json");
    assert_ne!(before["base"], after["base"]);
    assert_ne!(before["lock"], after["lock"]);
    assert_eq!(f.json("status.json")["phase"], "queued");
    assert!(!f.root().join("switch-mode").exists());
}

#[tokio::test]
async fn verification_requires_one_absolute_existing_switchable_output() {
    for mode in ["relative", "multiple", "missing", "not-switchable"] {
        let mut f = Fixture::system().await;
        f.ready().await;
        let output = match mode {
            "relative" => "relative\n".into(),
            "multiple" => format!(
                "{}\n{}\n",
                f.root().join("candidate").display(),
                f.root().join("original").display()
            ),
            "missing" => format!("{}\n", f.root().join("missing").display()),
            _ => {
                fs::remove_file(f.root().join("candidate/bin/switch-to-configuration")).unwrap();
                format!("{}\n", f.root().join("candidate").display())
            }
        };
        fs::write(f.root().join("verification-output"), output).unwrap();
        assert!(f.system_job(Job::Apply).await.is_err(), "{mode}");
        assert!(!Transaction::path(&f.config).exists());
        assert!(!f.root().join("switch-mode").exists());
    }
}

#[tokio::test]
async fn committed_recovery_only_repeats_queue_cleanup_not_deployment() {
    let mut f = Fixture::system().await;
    f.ready().await;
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
    let calls = f.calls();
    for _ in 0..2 {
        f.system_job(Job::Apply).await.unwrap();
    }
    assert_eq!(f.calls(), calls);
    assert_eq!(f.read("flake/flake.lock"), b"candidate-lock");
    assert!(!f.root().join("switch-mode").exists());
    assert!(!f.root().join("state/delayed/ready.json").exists());
    assert!(!f.root().join("state/delayed/queue.json").exists());
    assert!(!Transaction::path(&f.config).exists());
}
