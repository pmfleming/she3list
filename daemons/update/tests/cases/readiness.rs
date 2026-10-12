use std::{fs, os::unix::fs::PermissionsExt};

use shelllist_update_status::{Candidate, FILE_NAME, Readiness};
use update_worker::{job::Job, readiness::publish};

use crate::common::Fixture;

fn read(f: &Fixture) -> Readiness {
    // This is the same bounded wire decoder used by bar's consumer.
    Readiness::decode(&f.read(&format!("state/delayed/{FILE_NAME}"))).unwrap()
}

#[tokio::test]
async fn real_worker_publishes_complete_public_projection_and_keeps_legacy_outputs() {
    let mut f = Fixture::system().await;
    f.system_job(Job::Check(false)).await.unwrap();
    let queued = read(&f);
    assert!(!queued.ready && queued.candidate.is_none());
    f.ready().await;
    let ready = read(&f);
    assert!(ready.ready && ready.generation > queued.generation);
    let candidate = ready.candidate.unwrap();
    let private = f.json("state/delayed/ready.json");
    assert_eq!(candidate.revision, private["revision"]);
    assert_eq!(candidate.source_hash, private["source_hash"]);
    assert_eq!(candidate.base_hash, private["base_hash"]);
    assert_eq!(
        candidate.created_at,
        private["created_at"].as_u64().unwrap()
    );
    assert_eq!(
        candidate.auto_apply,
        private["auto_apply"].as_bool().unwrap()
    );
    assert_eq!(
        candidate.lock_hash,
        update_worker::fs::hash(&f.read("state/delayed/ready-flake.lock"))
    );
    assert_eq!(candidate.system, f.root().join("candidate"));
    assert_eq!(
        candidate.system,
        fs::canonicalize(f.root().join("state/delayed/system")).unwrap()
    );
    assert_eq!(
        f.read("state/delayed/ready-revision"),
        format!("{}\n", candidate.revision).as_bytes()
    );
    assert_eq!(
        f.read("state/delayed/ready-base-hash"),
        format!("{}\n", candidate.base_hash).as_bytes()
    );
    assert_eq!(
        f.read("state/delayed/ready-created-at"),
        format!("{}\n", candidate.created_at).as_bytes()
    );
    assert_eq!(
        fs::metadata(f.root().join("state/delayed").join(FILE_NAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert!(
        f.json("state/delayed/readiness.json").get("lock").is_none(),
        "No private lock bytes in the public protocol"
    );

    // A check can reuse an existing candidate while changing auto-apply policy.
    f.system_job(Job::Check(true)).await.unwrap();
    let reused = read(&f);
    assert!(reused.generation > ready.generation);
    assert!(reused.candidate.unwrap().auto_apply);
    assert!(f.root().join("state/delayed/auto-apply").exists());

    f.system_job(Job::Apply).await.unwrap();
    let cleared = read(&f);
    assert!(!cleared.ready && cleared.candidate.is_none());
    assert!(cleared.generation > reused.generation);
    assert!(!f.root().join("state/delayed/system").exists());
    assert!(!f.root().join("state/delayed/ready.json").exists());
}

#[tokio::test]
async fn old_private_ready_state_is_revalidated_before_public_migration() {
    let mut f = Fixture::system().await;
    f.ready().await;
    fs::remove_file(f.root().join("state/delayed").join(FILE_NAME)).unwrap();
    let private = f.read("state/delayed/ready.json");
    f.system_job(Job::Check(false)).await.unwrap();
    assert!(read(&f).ready);
    assert_eq!(f.read("state/delayed/ready.json"), private);

    // A blocked baseline must invalidate an otherwise complete old candidate.
    fs::write(f.config.flake_directory.join("source"), "unapproved").unwrap();
    f.system_job(Job::Check(false)).await.unwrap();
    assert!(!read(&f).ready);
    assert!(f.root().join("state/delayed/ready.json").exists());
}

#[tokio::test]
async fn public_display_state_cannot_authorize_apply() {
    let f = Fixture::system().await;
    let candidate = Candidate {
        revision: "fabricated".into(),
        source_hash: "a".repeat(64),
        lock_hash: "b".repeat(64),
        base_hash: "c".repeat(64),
        created_at: 1,
        auto_apply: true,
        system: f.root().join("candidate"),
    };
    publish(&f.root().join("state/delayed"), Some(candidate)).unwrap();
    f.system_job(Job::Apply).await.unwrap();
    assert!(!read(&f).ready);
    assert!(!f.root().join("switch-mode").exists());
    assert_eq!(f.profile("profile"), f.root().join("original"));
}

#[tokio::test]
async fn failed_invalidation_cannot_retire_artifacts_or_start_deployment() {
    let mut f = Fixture::system().await;
    f.ready().await;
    let private = f.read("state/delayed/ready.json");
    let mut incompatible = f.json("state/delayed/readiness.json");
    incompatible["schema_version"] = 2.into();
    f.write_json("state/delayed/readiness.json", &incompatible);
    assert!(f.system_job(Job::Apply).await.is_err());
    assert_eq!(f.read("state/delayed/ready.json"), private);
    assert!(f.root().join("state/delayed/system").exists());
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert!(!f.root().join("switch-mode").exists());
}

#[tokio::test]
async fn interrupted_cleanup_leaves_public_not_ready_even_with_old_artifacts() {
    let mut f = Fixture::system().await;
    f.ready().await;
    let generation = read(&f).generation;
    let blocked = f.root().join("state/delayed/ready-created-at");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("interrupt-removal"), "keep").unwrap();
    let manifest = f.manifest().await;
    f.write_json("manifest.json", &manifest);
    assert!(
        f.system_job(Job::Approve(f.root().join("manifest.json")))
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
