use crate::common::{Fixture, wait_for};
use serde_json::json;
use std::{fs, time::Duration};
use update_worker::{
    fs::lock,
    job::{now, recent},
    source::locks_match,
};

#[tokio::test]
async fn committed_source_stable_profile_and_receipt_gate_the_fast_path() {
    let f = Fixture::new();
    fs::write(f.config.flake_directory.join("source"), "dirty").unwrap();
    let original = f.read("flake/flake.lock");
    f.ai(false).await.unwrap();
    assert_eq!(f.read("observed-source"), b"committed");
    assert_eq!(f.read("flake/source"), b"dirty");
    assert_eq!(f.read("flake/flake.lock"), original);
    assert_eq!(f.profile("ai/current"), f.root().join("new-profile"));
    let receipt = f.json("ai/receipt.json");
    assert_eq!(receipt["revision"], f.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        receipt["lock_hash"],
        update_worker::fs::hash(&f.read("ai/flake.lock"))
    );
    for name in ["last-stale-notification", "last-failure-notification"] {
        f.mark(&format!("ai/{name}"));
    }
    f.ai(false).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "current");
    assert_eq!(f.calls().iter().filter(|c| c[0] == "build").count(), 2);
    assert!(!f.root().join("ai/last-stale-notification").exists());
    assert!(!f.root().join("ai/last-failure-notification").exists());
    f.assert_stage_removed();
}

#[tokio::test]
async fn failures_at_each_build_boundary_preserve_profile_and_success_metadata() {
    for (step, builds) in [("update", 0), ("extensions", 1), ("profile", 2)] {
        let f = Fixture::new();
        f.mark(&format!("fail-{step}"));
        for name in ["flake.lock", "source-revision", "last-success"] {
            fs::write(f.root().join("ai").join(name), "old").unwrap();
        }
        assert!(f.ai(false).await.is_err(), "{step}");
        assert_eq!(f.profile("ai/current"), f.root().join("old-profile"));
        for name in ["flake.lock", "source-revision", "last-success"] {
            assert_eq!(f.read(&format!("ai/{name}")), b"old");
        }
        assert!(!f.root().join("ai/receipt.json").exists());
        assert_eq!(f.calls().iter().filter(|c| c[0] == "build").count(), builds);
        if f.root().join("observed-stage").exists() {
            f.assert_stage_removed();
        }
    }
}

#[tokio::test]
async fn only_compatible_managed_input_caches_are_reused() {
    for scenario in [
        "managed",
        "renamed",
        "unmanaged",
        "alias",
        "shared",
        "corrupt",
        "null",
        "array",
        "empty",
    ] {
        let f = Fixture::new();
        let live = f.json("flake/flake.lock");
        let mut saved = live.clone();
        saved["nodes"]["fast"]["locked"]["rev"] = "cached".into();
        match scenario {
            "renamed" => {
                saved["nodes"]["renamed"] = saved["nodes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("fast")
                    .unwrap();
                saved["nodes"]["root"]["inputs"]["nixpkgs-unstable"] = "renamed".into();
            }
            "unmanaged" => saved["nodes"]["stable"]["locked"]["rev"] = "other".into(),
            "alias" => saved["nodes"]["root"]["inputs"]["nixpkgs"] = "fast".into(),
            "shared" => saved["nodes"]["stable"]["inputs"] = json!({"shared":"fast"}),
            "null" => saved = json!(null),
            "array" => saved = json!([]),
            "empty" => saved = json!({}),
            _ => {}
        }
        let bytes = if scenario == "corrupt" {
            b"broken".to_vec()
        } else {
            serde_json::to_vec(&saved).unwrap()
        };
        let compatible = matches!(scenario, "managed" | "renamed");
        assert_eq!(
            locks_match(&bytes, &f.read("flake/flake.lock")),
            compatible,
            "{scenario}"
        );
        fs::write(f.root().join("ai/flake.lock"), &bytes).unwrap();
        f.ai(false).await.unwrap();
        assert_eq!(
            f.json("observed-lock"),
            if compatible { saved } else { live },
            "{scenario}"
        );
    }
}

#[tokio::test]
async fn missing_corrupt_or_mismatched_receipts_require_checked_rebuilds() {
    for scenario in ["missing", "corrupt", "revision", "lock_hash", "profile"] {
        let f = Fixture::new();
        f.ai(false).await.unwrap();
        let path = f.root().join("ai/receipt.json");
        match scenario {
            "missing" => fs::remove_file(path).unwrap(),
            "corrupt" => fs::write(path, "{").unwrap(),
            key => {
                let mut receipt = f.json("ai/receipt.json");
                receipt[key] = "wrong".into();
                f.write_json("ai/receipt.json", &receipt);
            }
        }
        f.ai(false).await.unwrap();
        assert_eq!(
            f.calls().iter().filter(|c| c[0] == "build").count(),
            4,
            "{scenario}"
        );
        assert_eq!(f.json("status.json")["phase"], "activated");
    }
}

#[tokio::test]
async fn metadata_failure_keeps_published_profile_and_forces_checked_retry() {
    let f = Fixture::new();
    let receipt = f.root().join("ai/receipt.json");
    fs::create_dir(&receipt).unwrap();
    fs::remove_file(f.root().join("ai/current")).unwrap(); // Reach publication rather than the fast-path read.
    assert!(f.ai(false).await.is_err());
    assert_eq!(f.profile("ai/current"), f.root().join("new-profile"));
    assert!(!f.root().join("ai/last-success").exists());
    fs::remove_dir(receipt).unwrap();
    f.ai(false).await.unwrap();
    assert_eq!(f.calls().iter().filter(|c| c[0] == "build").count(), 4);
    assert!(f.root().join("ai/last-success").exists());
}

#[tokio::test]
async fn changed_source_and_dangling_profile_force_rebuilds() {
    let f = Fixture::new();
    f.ai(false).await.unwrap();
    fs::write(f.config.flake_directory.join("source"), "new source").unwrap();
    f.commit("source change");
    f.ai(false).await.unwrap();
    fs::remove_dir(f.root().join("new-profile")).unwrap();
    f.ai(false).await.unwrap();
    assert_eq!(f.calls().iter().filter(|c| c[0] == "build").count(), 6);
    assert!(f.root().join("ai/current").exists());
}

#[tokio::test]
async fn freshness_boundaries_and_clock_rollback_do_not_suppress_notifications() {
    let f = Fixture::new();
    assert!(recent(100, 199, 100));
    assert!(!recent(100, 200, 100));
    assert!(!recent(200, 100, 100));
    for stamp in [
        None,
        Some("invalid".into()),
        Some((now() + 3600).to_string()),
        Some((now() - f.config.stale_seconds).to_string()),
    ] {
        if let Some(stamp) = stamp {
            fs::write(f.root().join("ai/last-success"), stamp).unwrap();
        }
        fs::write(
            f.root().join("ai/last-stale-notification"),
            (now() + 3600).to_string(),
        )
        .unwrap();
        f.ai(true).await.unwrap();
        assert_eq!(f.json("status.json")["phase"], "stale");
        let marker = f.read("ai/last-stale-notification");
        assert!(
            std::str::from_utf8(&marker)
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap()
                <= now()
        );
        f.ai(true).await.unwrap();
        assert_eq!(f.read("ai/last-stale-notification"), marker);
    }
    fs::write(f.root().join("ai/last-success"), now().to_string()).unwrap();
    f.ai(true).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "current");
    assert!(f.calls().is_empty());
}

#[tokio::test]
async fn interruption_preserves_profile_releases_locks_and_cleans_stage() {
    let f = Fixture::new();
    f.mark("pause-extensions");
    let mut child = tokio::process::Command::from(f.worker("ai-update"))
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_for(&f.root().join("started")).await;
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child.id().unwrap() as i32),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(143));
    assert_eq!(f.json("state/jobs/ai-tools.json")["status"], "interrupted");
    assert_eq!(f.profile("ai/current"), f.root().join("old-profile"));
    assert!(!f.root().join("ai/last-success").exists());
    assert!(
        lock(&f.root().join("ai/update.lock"), true)
            .unwrap()
            .is_some()
    );
    assert!(
        lock(&f.root().join("state/jobs/ai-tools.lock"), true)
            .unwrap()
            .is_some()
    );
    f.assert_stage_removed();
}
