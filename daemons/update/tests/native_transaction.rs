mod common;
use common::Fixture;
use std::fs;
use update_worker::{
    source::hash,
    transaction::{self, Phase, Transaction},
};

fn fixture() -> Fixture {
    let f = Fixture::new();
    for name in ["original", "candidate"] {
        fs::create_dir_all(f.root().join(name).join("bin")).unwrap();
        let script = f.executable(&format!("switch-{name}"), "exit 0\n");
        fs::copy(
            script,
            f.root().join(name).join("bin/switch-to-configuration"),
        )
        .unwrap();
    }
    std::os::unix::fs::symlink(f.root().join("original"), &f.config.system_profile).unwrap();
    f.executable("nix-env", "exit 0\n");
    f
}

#[test]
fn finalization_uses_verified_revision_not_later_head() {
    let f = fixture();
    let verified = f.git(&["rev-parse", "HEAD"]);
    let candidate = transaction::approval(
        verified.clone(),
        f.root().join("candidate"),
        b"new-lock",
        "source-hash".into(),
    );
    let mut tx = Transaction::begin(&f.config, candidate).unwrap();
    fs::write(
        f.config.flake_directory.join("source"),
        "unbuilt concurrent source",
    )
    .unwrap();
    f.commit("concurrent");
    transaction::install_lock(&f.config, b"new-lock").unwrap();
    tx.publish(&f.config).unwrap();
    assert_eq!(
        transaction::read_approval(&f.config)
            .unwrap()
            .unwrap()
            .revision,
        verified
    );
    assert_ne!(verified, f.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        Transaction::load(&f.config).unwrap().unwrap().phase,
        Phase::Committed
    );
}

#[tokio::test]
async fn interrupted_metadata_publication_restores_complete_preimage() {
    let f = fixture();
    let old_lock = fs::read(f.config.flake_directory.join("flake.lock")).unwrap();
    let original = transaction::approval(
        "original-revision".into(),
        f.root().join("original"),
        &old_lock,
        "original-source".into(),
    );
    transaction::write_approval(&f.config, &original).unwrap();
    let candidate = transaction::approval(
        "candidate-revision".into(),
        f.root().join("candidate"),
        b"new-lock",
        "candidate-source".into(),
    );
    let mut tx = Transaction::begin(&f.config, candidate.clone()).unwrap();
    transaction::install_lock(&f.config, b"new-lock").unwrap();
    tx.phase(&f.config, Phase::BootStaged).unwrap();
    // Power loss/termination between publishing metadata and committing journal.
    transaction::write_approval(&f.config, &candidate).unwrap();
    let recovered = Transaction::load(&f.config).unwrap().unwrap();
    recovered.rollback(&f.config, &f.runner).await.unwrap();
    assert_eq!(
        transaction::read_approval(&f.config).unwrap(),
        Some(original)
    );
    assert_eq!(
        fs::read(f.config.flake_directory.join("flake.lock")).unwrap(),
        old_lock
    );
    assert_eq!(
        fs::read_to_string(f.config.state_directory.join("approved-revision")).unwrap(),
        "original-revision\n"
    );
    assert!(!Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn rollback_restores_absent_metadata_and_failed_rollback_retains_journal() {
    let f = fixture();
    let mut tx = Transaction::begin(
        &f.config,
        transaction::approval(
            "revision".into(),
            f.root().join("candidate"),
            b"candidate",
            "source".into(),
        ),
    )
    .unwrap();
    tx.phase(&f.config, Phase::ProfileInstalled).unwrap();
    transaction::write_approval(&f.config, &tx.candidate).unwrap();
    f.executable("nix-env", "exit 4\n");
    assert!(tx.rollback(&f.config, &f.runner).await.is_err());
    assert!(Transaction::path(&f.config).exists());
    f.executable("nix-env", "exit 0\n");
    tx.rollback(&f.config, &f.runner).await.unwrap();
    for name in transaction::METADATA {
        assert!(!f.config.state_directory.join(name).exists());
    }
}

#[test]
fn refuses_wrong_lock_and_corrupt_journal() {
    let f = fixture();
    let mut tx = Transaction::begin(
        &f.config,
        transaction::approval(
            "revision".into(),
            f.root().join("candidate"),
            b"candidate",
            "source".into(),
        ),
    )
    .unwrap();
    assert!(tx.publish(&f.config).is_err());
    assert!(transaction::read_approval(&f.config).unwrap().is_none());
    fs::write(Transaction::path(&f.config), b"{}").unwrap();
    assert!(Transaction::load(&f.config).is_err());
    assert_ne!(hash(b"candidate"), hash(b"original"));
}

#[tokio::test]
async fn rollback_never_overwrites_unrelated_live_lock_edits() {
    let f = fixture();
    let tx = Transaction::begin(
        &f.config,
        transaction::approval(
            "revision".into(),
            f.root().join("candidate"),
            b"candidate",
            "source".into(),
        ),
    )
    .unwrap();
    fs::write(
        f.config.flake_directory.join("flake.lock"),
        b"user edited this after interruption",
    )
    .unwrap();
    assert!(tx.rollback(&f.config, &f.runner).await.is_err());
    assert_eq!(
        fs::read(f.config.flake_directory.join("flake.lock")).unwrap(),
        b"user edited this after interruption"
    );
    assert!(Transaction::path(&f.config).exists());
}
