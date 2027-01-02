use crate::common::Fixture;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use update_api::overview::{Repository, RepositoryState};
use update_worker::{
    encoding,
    fs::write_json,
    manifest::{self, Inspector},
};

#[test]
fn identity_encoding_and_filesystem_hashes_follow_the_durable_contract() {
    let golden: Value = serde_json::from_str(include_str!("../fixtures/python-v1.json")).unwrap();
    for case in golden["python_json"].as_array().unwrap() {
        assert_eq!(
            encoding::python_json(&case["value"]).unwrap(),
            case["encoded"]
        );
        assert_eq!(encoding::fingerprint(&case["value"]).unwrap(), case["hash"]);
    }
    assert_eq!(
        encoding::python_json(&json!("\u{7f}")).unwrap(),
        "\"\\u007f\""
    );
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("é"), "snowman ☃\n").unwrap();
    fs::write(temp.path().join("run"), "run\n").unwrap();
    fs::set_permissions(temp.path().join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("é", temp.path().join("link")).unwrap();
    fs::write(temp.path().join("flake.lock"), "ignored").unwrap();
    assert_eq!(
        manifest::frozen_identity(temp.path()).unwrap(),
        golden["configuration"]
    );
    for value in [
        json!(1.0),
        json!([1.25]),
        json!({"nested": {"float": -0.0}}),
    ] {
        assert!(encoding::python_json(&value).is_err());
        assert!(encoding::fingerprint(&value).is_err());
    }
}

fn inspector(f: &Fixture) -> Inspector<'_> {
    Inspector {
        config: &f.config,
        runner: &f.runner,
        root: &f.config.flake_directory,
    }
}
#[tokio::test]
async fn manifest_rejects_changes_after_capture_and_preserves_original_lock() {
    for scenario in [
        "unchanged",
        "sibling",
        "commit",
        "lock",
        "untracked",
        "hidden",
        "skip-worktree",
        "mode",
        "version",
        "ineligible",
    ] {
        let f = Fixture::new();
        // A dirty lock alone is eligible and its captured content is authoritative.
        fs::write(f.root().join("flake/flake.lock"), "{\"remote\":\"new\"}").unwrap();
        let destination = f.root().join("snapshot");
        let manifest = f.root().join("manifest.json");
        inspector(&f)
            .prepare(&destination, &manifest)
            .await
            .unwrap();
        let captured = f.json("manifest.json");
        assert_eq!(
            encoding::fingerprint(&captured["files"]).unwrap(),
            captured["configuration"]
        );
        fs::write(destination.join("root/flake.lock"), "disposable resolution").unwrap();
        match scenario {
            "sibling" => fs::write(f.root().join("dirty-sibling"), "dirty").unwrap(),
            "commit" => {
                fs::write(f.root().join("flake/source"), "later").unwrap();
                f.commit("later");
            }
            "lock" => fs::write(f.root().join("flake/flake.lock"), "changed").unwrap(),
            "untracked" => fs::write(f.root().join("flake/new"), "new").unwrap(),
            "hidden" | "skip-worktree" => {
                f.git(&[
                    "update-index",
                    if scenario == "hidden" {
                        "--assume-unchanged"
                    } else {
                        "--skip-worktree"
                    },
                    "source",
                ]);
                fs::write(f.root().join("flake/source"), "hidden").unwrap();
            }
            "mode" => fs::set_permissions(
                f.root().join("flake/source"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap(),
            "version" | "ineligible" => {
                let mut wrong = captured.clone();
                if scenario == "version" {
                    wrong["version"] = 2.into();
                } else {
                    wrong["eligible"] = false.into();
                }
                f.write_json("manifest.json", &wrong);
            }
            _ => {}
        }
        let result = inspector(&f).verify(&manifest).await;
        if matches!(scenario, "unchanged" | "sibling") {
            assert_eq!(result.unwrap().lock_hash, captured["lock"][2]);
        } else {
            let error = result.err().unwrap().to_string();
            if scenario == "lock" {
                assert!(error.contains("flake.lock"), "{error}");
            }
            if matches!(scenario, "hidden" | "skip-worktree" | "mode") {
                assert!(error.contains("source"), "{error}");
            }
        }
    }
}
#[tokio::test]
async fn archive_batches_git_reads_and_exports_only_committed_source_with_live_lock() {
    let f = Fixture::new();
    std::os::unix::fs::symlink("source", f.root().join("flake/link")).unwrap();
    f.commit("link");
    fs::write(f.root().join("flake/source"), "unapproved edit").unwrap();
    fs::write(f.root().join("flake/flake.lock"), "live lock").unwrap();
    let destination = f.root().join("export");
    let report = manifest::command(
        &f.config,
        &[
            "archive".into(),
            f.config.flake_directory.display().to_string(),
            destination.display().to_string(),
        ],
    )
    .await
    .unwrap();
    assert_eq!(fs::read(destination.join("source")).unwrap(), b"committed");
    assert_eq!(
        fs::read(destination.join("flake.lock")).unwrap(),
        b"live lock"
    );
    assert_eq!(
        fs::read_link(destination.join("link")).unwrap(),
        std::path::Path::new("source")
    );
    assert_eq!(
        report["source_hash"],
        f.source().stage().await.unwrap().identity().unwrap()
    );
    assert_eq!(report["lock_hash"], update_worker::fs::hash(b"live lock"));
    assert_eq!(f.read("flake/source"), b"unapproved edit");
}

#[tokio::test]
async fn dirty_capture_does_not_become_eligible_after_commit() {
    let f = Fixture::new();
    fs::write(f.root().join("flake/source"), "dirty").unwrap();
    inspector(&f)
        .prepare(&f.root().join("snapshot"), &f.root().join("manifest.json"))
        .await
        .unwrap();
    assert_eq!(f.json("manifest.json")["eligible"], false);
    let blocker = f.json("manifest.json")["approvalBlocker"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(blocker.contains("dirty at capture") && blocker.contains("source"));
    let eligibility = inspector(&f).eligibility().await.unwrap();
    assert_eq!(eligibility["eligible"], false);
    assert!(eligibility["blockers"].to_string().contains("source"));
    f.commit("later commit");
    assert!(
        inspector(&f)
            .verify(&f.root().join("manifest.json"))
            .await
            .is_err()
    );
}
#[tokio::test]
async fn helper_failures_and_changed_remote_pins_never_authorize_approval() {
    for failure in [
        "fail-prepare",
        "fail-prune",
        "wrong-helper-root",
        "remote-drift",
        "missing-lock",
    ] {
        let f = Fixture::new();
        f.mark(failure);
        if failure == "missing-lock" {
            fs::remove_file(f.root().join("flake/flake.lock")).unwrap();
        }
        let path = f.root().join("manifest.json");
        let result = inspector(&f)
            .prepare(&f.root().join("snapshot"), &path)
            .await;
        if failure == "remote-drift" {
            result.unwrap();
            let error = inspector(&f).verify(&path).await.err().unwrap().to_string();
            assert!(error.contains("remote pins changed during snapshot resolution"));
        } else if failure == "missing-lock" {
            result.unwrap();
            assert!(
                inspector(&f)
                    .verify(&path)
                    .await
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("missing regular configuration lock")
            );
        } else {
            assert!(result.is_err());
            assert!(!path.exists());
        }
    }
}
#[tokio::test]
async fn links_missing_locks_and_parent_replacement_fail_closed() {
    for mode in ["lock-link", "lock-missing", "parent-link"] {
        let f = Fixture::new();
        fs::create_dir(f.root().join("flake/dir")).unwrap();
        fs::write(f.root().join("flake/dir/file"), "payload").unwrap();
        f.commit("nested");
        let captured = f.manifest().await;
        write_json(&f.root().join("manifest.json"), &captured, 0o644).unwrap();
        if mode == "parent-link" {
            f.git(&["update-index", "--skip-worktree", "dir/file"]);
            fs::rename(f.root().join("flake/dir"), f.root().join("outside")).unwrap();
            std::os::unix::fs::symlink(f.root().join("outside"), f.root().join("flake/dir"))
                .unwrap();
        } else {
            fs::remove_file(f.root().join("flake/flake.lock")).unwrap();
            if mode == "lock-link" {
                std::os::unix::fs::symlink("source", f.root().join("flake/flake.lock")).unwrap();
            }
        }
        assert!(
            inspector(&f)
                .verify(&f.root().join("manifest.json"))
                .await
                .is_err(),
            "{mode}"
        );
    }
}
#[tokio::test]
async fn overall_status_is_read_only_and_reports_baseline_drift_and_legacy_age() {
    let f = Fixture::system().await;
    let before = f.read("state/approval.json");
    fs::create_dir_all(f.root().join("state/delayed")).unwrap();
    fs::write(f.root().join("state/delayed/last-check"), "100\n").unwrap();
    let report = update_worker::status::report(&f.config).await.unwrap();
    assert_eq!(report.system.last_successful_check, Some(100));
    assert_eq!(report.system.staged_since, None);
    assert_eq!(report.baseline.valid, Some(true));
    assert!(report.baseline.approved_at.is_some());
    assert_eq!(report.system.staged_for_next_boot, Some(false));
    assert_eq!(f.read("state/approval.json"), before);
    let mut old: Value = serde_json::from_slice(&before).unwrap();
    old.as_object_mut().unwrap().remove("approved_at");
    f.write_json("state/approval.json", &old);
    let report = update_worker::status::report(&f.config).await.unwrap();
    assert_eq!(report.baseline.approved_at, None);
    assert_eq!(report.baseline.valid, Some(true));
    fs::write(f.root().join("flake/source"), "changed").unwrap();
    let report = update_worker::status::report(&f.config).await.unwrap();
    assert_eq!(report.baseline.valid, Some(false));
    let reasons = report.baseline.reasons.join("\n");
    assert!(reasons.contains("configuration"), "{reasons}");
    fs::write(
        f.root().join("state/transaction.json"),
        "pending private transaction",
    )
    .unwrap();
    let report = update_worker::status::report(&f.config).await.unwrap();
    assert!(report.system.pending_transaction);
    assert_eq!(report.system.staged_for_next_boot, None);
    assert_eq!(
        f.read("state/transaction.json"),
        b"pending private transaction"
    );
}

async fn repository(f: &Fixture) -> Repository {
    let report = update_worker::status::report(&f.config).await.unwrap();
    match report.repository {
        RepositoryState::Known(repository) => repository,
        RepositoryState::Unknown { why } => panic!("{why}"),
    }
}

#[tokio::test]
async fn status_compares_cached_configuration_refs_without_fetch_or_index_writes() {
    let f = Fixture::new();
    f.git(&["branch", "-M", "main"]);
    f.git(&["remote", "add", "origin", "/nonexistent-read-only-fixture"]);
    f.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    f.git(&["branch", "--set-upstream-to=origin/main"]);
    let index = f.read("flake/.git/index");
    let read = repository(&f).await;
    assert_eq!(read.ahead, Some(0));
    assert_eq!(read.behind, Some(0));
    assert!(!read.dirty);
    assert_eq!(f.read("flake/.git/index"), index);
    f.git(&["checkout", "-qb", "remote-fixture"]);
    fs::write(f.root().join("flake/remote-change"), "remote").unwrap();
    f.commit("remote change");
    f.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    f.git(&["checkout", "-q", "main"]);
    let read = repository(&f).await;
    assert_eq!(read.ahead, Some(0));
    assert_eq!(read.behind, Some(1));
    fs::write(f.root().join("flake/local-change"), "local").unwrap();
    f.commit("local change");
    fs::write(f.root().join("flake/source"), "dirty").unwrap();
    let read = repository(&f).await;
    assert_eq!(read.ahead, Some(1));
    assert_eq!(read.behind, Some(1));
    assert!(read.dirty);
    assert!(
        f.calls().is_empty(),
        "status must not run an update/build effect"
    );
    assert!(!f.root().join("flake/.git/FETCH_HEAD").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("flake/source")).unwrap(),
        "dirty"
    );
}

#[test]
fn managed_lock_projection_still_protects_system_quarantine() {
    let f = Fixture::new();
    let live = f.json("flake/flake.lock");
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
            "null" => saved = Value::Null,
            "array" => saved = json!([]),
            "empty" => saved = json!({}),
            _ => {}
        }
        let bytes = if scenario == "corrupt" {
            b"broken".to_vec()
        } else {
            serde_json::to_vec(&saved).unwrap()
        };
        assert_eq!(
            update_worker::source::locks_match(&bytes, &f.read("flake/flake.lock")),
            matches!(scenario, "managed" | "renamed"),
            "{scenario}"
        );
    }
}
