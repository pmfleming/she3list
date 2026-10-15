use crate::common::Fixture;
use std::{fs, sync::atomic::Ordering};
use update_worker::transaction::{self, Phase, Transaction};

fn fixture() -> Fixture {
    let f = Fixture::new();
    f.profiles();
    f
}
fn candidate(f: &Fixture) -> transaction::Approval {
    transaction::approval(
        "verified-revision".into(),
        f.root().join("candidate"),
        b"new-lock",
        "verified-source".into(),
    )
}

#[test]
fn publication_uses_verified_identity_not_a_later_head() {
    let f = fixture();
    let verified = f.git(&["rev-parse", "HEAD"]);
    let mut approval = candidate(&f);
    approval.revision = verified.clone();
    let mut tx = Transaction::begin(&f.config, approval.clone()).unwrap();
    fs::write(
        f.config.flake_directory.join("source"),
        "unbuilt concurrent source",
    )
    .unwrap();
    f.commit("concurrent");
    transaction::install_lock(&f.config, b"new-lock").unwrap();
    tx.publish(&f.config).unwrap();
    assert_eq!(
        transaction::read_approval(&f.config).unwrap(),
        Some(approval)
    );
    assert_ne!(verified, f.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        Transaction::load(&f.config).unwrap().unwrap().phase,
        Phase::Committed
    );
}

#[tokio::test]
async fn staging_rejects_mismatched_locks_and_replayed_phases_before_effects() {
    for phase in [
        Phase::Prepared,
        Phase::LockInstalled,
        Phase::ProfileInstalled,
        Phase::BootStaged,
        Phase::Committed,
    ] {
        let f = fixture();
        let mut tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
        tx.phase(&f.config, phase).unwrap();
        let journal = fs::read(Transaction::path(&f.config)).unwrap();
        let original = f.read("flake/flake.lock");
        let lock: &[u8] = if phase == Phase::Prepared {
            b"wrong-lock"
        } else {
            b"new-lock"
        };
        assert!(
            tx.stage(&f.config, &f.runner, lock).await.is_err(),
            "{phase:?}"
        );
        assert_eq!(tx.phase, phase);
        assert_eq!(fs::read(Transaction::path(&f.config)).unwrap(), journal);
        assert_eq!(f.read("flake/flake.lock"), original);
        assert_eq!(f.profile("profile"), f.root().join("original"));
        assert!(transaction::read_approval(&f.config).unwrap().is_none());
        assert!(f.calls().is_empty());
        assert!(!f.root().join("switch-mode").exists());
    }
}

#[tokio::test]
async fn recovery_restores_complete_preimages_at_every_uncommitted_phase() {
    for phase in [
        Phase::Prepared,
        Phase::LockInstalled,
        Phase::ProfileInstalled,
        Phase::BootStaged,
    ] {
        for metadata_present in [false, true] {
            let f = fixture();
            let old_lock = f.read("flake/flake.lock");
            if metadata_present {
                transaction::write_approval(
                    &f.config,
                    &transaction::approval(
                        "old".into(),
                        f.root().join("original"),
                        &old_lock,
                        "old-source".into(),
                    ),
                )
                .unwrap();
                fs::remove_file(f.root().join("state/applied-lock-hash")).unwrap(); // Also preserve mixed absence.
            }
            let mut tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
            let preimage = tx.original_metadata.clone();
            transaction::install_lock(&f.config, b"new-lock").unwrap();
            if matches!(phase, Phase::ProfileInstalled | Phase::BootStaged) {
                f.point_at_candidate(&f.config.system_profile);
            }
            tx.phase(&f.config, phase).unwrap();
            transaction::write_approval(&f.config, &tx.candidate).unwrap();
            // Reload: recovery may not depend on any in-memory phase or HEAD.
            Transaction::load(&f.config)
                .unwrap()
                .unwrap()
                .rollback(&f.config, &f.runner)
                .await
                .unwrap();
            assert_eq!(f.read("flake/flake.lock"), old_lock);
            assert_eq!(f.profile("profile"), f.root().join("original"));
            for (name, bytes) in preimage {
                assert_eq!(
                    update_worker::fs::optional(&f.config.state_directory.join(name)).unwrap(),
                    bytes
                );
            }
            assert!(!Transaction::path(&f.config).exists());
        }
    }
}

#[tokio::test]
async fn failed_rollback_retains_a_recoverable_journal() {
    let f = fixture();
    let mut tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
    tx.phase(&f.config, Phase::ProfileInstalled).unwrap();
    transaction::install_lock(&f.config, b"new-lock").unwrap();
    f.mark("fail-set-profile");
    assert!(tx.rollback(&f.config, &f.runner).await.is_err());
    assert!(Transaction::path(&f.config).exists());
    fs::remove_file(f.root().join("fail-set-profile")).unwrap();
    Transaction::load(&f.config)
        .unwrap()
        .unwrap()
        .rollback(&f.config, &f.runner)
        .await
        .unwrap();
    assert!(!Transaction::path(&f.config).exists());
    assert!(transaction::read_approval(&f.config).unwrap().is_none());
}

#[test]
fn original_profile_must_be_executable_before_journaling() {
    let f = fixture();
    let switch = f.root().join("original/bin/switch-to-configuration");
    // Effects are hard-linked; replace this entry rather than chmod the shared binary.
    fs::remove_file(&switch).unwrap();
    fs::write(switch, b"not executable").unwrap();
    assert!(Transaction::begin(&f.config, candidate(&f)).is_err());
    assert!(!Transaction::path(&f.config).exists());
}

#[test]
fn journal_validation_and_publication_fail_closed() {
    let f = fixture();
    let mut tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
    assert!(tx.publish(&f.config).is_err());
    assert!(Transaction::begin(&f.config, candidate(&f)).is_err());
    assert!(transaction::read_approval(&f.config).unwrap().is_none());
    let valid = serde_json::to_value(&tx).unwrap();
    for corrupt in [
        serde_json::json!({}),
        {
            let mut value = valid.clone();
            value["schema_version"] = 99.into();
            value
        },
        {
            let mut value = valid;
            value["original_metadata"]
                .as_object_mut()
                .unwrap()
                .remove("approval.json");
            value
        },
    ] {
        fs::write(
            Transaction::path(&f.config),
            serde_json::to_vec(&corrupt).unwrap(),
        )
        .unwrap();
        assert!(Transaction::load(&f.config).is_err());
    }
}

#[tokio::test]
async fn recovery_never_overwrites_unrelated_live_lock_edits() {
    let f = fixture();
    let tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
    fs::write(
        f.config.flake_directory.join("flake.lock"),
        b"user edited after interruption",
    )
    .unwrap();
    assert!(tx.rollback(&f.config, &f.runner).await.is_err());
    assert_eq!(
        f.read("flake/flake.lock"),
        b"user edited after interruption"
    );
    assert!(Transaction::path(&f.config).exists());
    assert!(!f.root().join("switch-original-mode").exists());
}

#[tokio::test]
async fn cancellation_cannot_disable_transaction_cleanup() {
    let f = fixture();
    let old = f.read("flake/flake.lock");
    let mut tx = Transaction::begin(&f.config, candidate(&f)).unwrap();
    transaction::install_lock(&f.config, b"new-lock").unwrap();
    tx.phase(&f.config, Phase::ProfileInstalled).unwrap();
    f.runner.cancelled.store(true, Ordering::SeqCst);
    tx.rollback(&f.config, &f.runner).await.unwrap();
    assert_eq!(f.read("flake/flake.lock"), old);
    assert_eq!(f.read("switch-original-mode"), b"boot");
    assert!(!Transaction::path(&f.config).exists());
}
