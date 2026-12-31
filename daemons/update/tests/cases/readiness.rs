use std::{fs, os::unix::fs::PermissionsExt};

use shelllist_update_status::{Candidate, FILE_NAME, Readiness};
use update_worker::{job::Job, readiness::publish};

use crate::common::Fixture;

fn read(f: &Fixture) -> Readiness {
    // This is the same bounded wire decoder used by bar's consumer.
    Readiness::decode(&f.read(&format!("state/delayed/{FILE_NAME}"))).unwrap()
}

/// What the retired scheduled lane left behind: a published ready candidate.
fn legacy_candidate(f: &Fixture) {
    let delayed = f.root().join("state/delayed");
    fs::create_dir_all(&delayed).unwrap();
    std::os::unix::fs::symlink(f.root().join("candidate"), delayed.join("system")).unwrap();
    fs::write(delayed.join("ready.json"), "{}").unwrap();
    publish(
        &delayed,
        Some(Candidate {
            revision: "legacy".into(),
            source_hash: "a".repeat(64),
            lock_hash: "b".repeat(64),
            base_hash: "c".repeat(64),
            created_at: 1,
            auto_apply: false,
            system: f.root().join("candidate"),
        }),
    )
    .unwrap();
}

#[tokio::test]
async fn interrupted_cleanup_leaves_public_not_ready_even_with_old_artifacts() {
    let f = Fixture::system().await;
    legacy_candidate(&f);
    let generation = read(&f).generation;
    assert!(read(&f).ready);
    let blocked = f.root().join("state/delayed/ready-created-at");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("interrupt-removal"), "keep").unwrap();
    let manifest = f.manifest().await;
    f.write_json("manifest.json", &manifest);
    assert!(
        f.system_job(Job::Approve(f.root().join("manifest.json"), None))
            .await
            .is_err()
    );
    let invalidated = read(&f);
    assert!(!invalidated.ready && invalidated.generation > generation);
    assert!(
        f.root().join("state/delayed/system").exists(),
        "Cleanup was interrupted before retiring the system link"
    );
}

#[test]
fn real_publisher_and_consumer_decoder_agree_during_concurrent_replacement() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("delayed");
    let candidates = ["one", "two"].map(|revision| {
        let system = root.path().join(revision);
        fs::create_dir_all(system.join("bin")).unwrap();
        let switch = system.join("bin/switch-to-configuration");
        fs::write(&switch, "fixture").unwrap();
        fs::set_permissions(switch, fs::Permissions::from_mode(0o755)).unwrap();
        Candidate {
            revision: revision.into(),
            source_hash: "a".repeat(64),
            lock_hash: "b".repeat(64),
            base_hash: "c".repeat(64),
            created_at: if revision == "one" { 1 } else { 2 },
            auto_apply: revision == "one",
            system,
        }
    });
    publish(&directory, Some(candidates[0].clone())).unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for index in 0..80 {
                publish(&directory, Some(candidates[index % 2].clone())).unwrap();
                publish(&directory, None).unwrap();
            }
        });
        let mut last_generation = 0;
        for _ in 0..500 {
            let record = Readiness::decode(&fs::read(directory.join(FILE_NAME)).unwrap()).unwrap();
            assert!(record.generation >= last_generation);
            last_generation = record.generation;
            if let Some(candidate) = record.candidate {
                assert!(
                    candidates.contains(&candidate),
                    "No mixed-generation candidate fields"
                );
            } else {
                assert!(!record.ready);
            }
        }
        writer.join().unwrap();
    });
    // A failed ready publication never replaces the last complete record.
    let before = fs::read(directory.join(FILE_NAME)).unwrap();
    let mut missing = candidates[0].clone();
    missing.system = root.path().join("absent-system");
    assert!(publish(&directory, Some(missing)).is_err());
    assert_eq!(fs::read(directory.join(FILE_NAME)).unwrap(), before);
    fs::write(directory.join(".interrupted-write"), "{partial").unwrap();
    assert_eq!(fs::read(directory.join(FILE_NAME)).unwrap(), before);
}
