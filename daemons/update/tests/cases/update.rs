use crate::common::Fixture;
use serde_json::{Value, json};
use std::fs;
use update_worker::{
    deployed,
    job::{Job, now},
    pending, transaction, update, upstream,
};

const STORE_COPY: &str = "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source";

fn revision(c: char) -> String {
    c.to_string().repeat(40)
}

/// A configuration with one remote input and one local project, approved by a
/// rebuild that recorded its deployed lock, with a newer nixpkgs observed four
/// days ago and so past the three-day waiting period.
async fn approved() -> Fixture {
    let f = Fixture::system().await;
    f.mark("switch-now");
    let lock = json!({"version":7,"root":"root","nodes":{
        "root":{"inputs":{"nixpkgs":"nixpkgs"}},
        "nixpkgs":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
            "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":revision('a'),
                "lastModified":1_000_000,"narHash":"sha256-old"}}}});
    let mut bytes = serde_json::to_vec_pretty(&lock).unwrap();
    bytes.push(b'\n');
    fs::write(f.config.flake_directory.join("flake.lock"), &bytes).unwrap();
    f.commit("remote inputs");
    f.approve().await;
    let mut built = lock.clone();
    built["nodes"]["root"]["inputs"]["shelllist"] = json!("shelllist");
    built["nodes"]["shelllist"] = json!({
        "original":{"type":"git","url":"file:///home/user/Projects/shelllist"},
        "locked":{"type":"path","path":STORE_COPY,"narHash":"sha256-local"}});
    let hash = deployed::record(
        &f.config,
        &f.runner,
        &serde_json::to_vec(&built).unwrap(),
        &bytes,
    )
    .await
    .unwrap();
    let mut approval = transaction::read_approval(&f.config).unwrap().unwrap();
    approval.deployed_lock = Some(hash);
    transaction::write_approval(&f.config, &approval).unwrap();
    let mut ledger = upstream::Ledger::default();
    let observed = json!({"type":"github","owner":"NixOS","repo":"nixpkgs","rev":revision('c'),
        "lastModified":1_000_000 + 40 * 86400,"narHash":"sha256-new","__final":true});
    ledger
        .record(
            "nixpkgs",
            "github:NixOS/nixpkgs/nixos-26.05",
            &observed,
            now() - 4 * 86400,
        )
        .unwrap();
    ledger.save(&f.config.packages_directory()).unwrap();
    f
}

fn plan(f: &Fixture) -> String {
    let set = pending::compute(&f.config, now(), None);
    assert_eq!(set.items.len(), 1, "{set:?}");
    assert_eq!(set.items[0].behind_days, Some(40));
    set.id
}

fn attempt(f: &Fixture) -> Value {
    f.json("state/update/attempt.json")
}

#[tokio::test]
async fn update_switches_now_from_the_approved_commit_and_deployed_local_copies() {
    let f = approved().await;
    let id = plan(&f);
    // Later configuration and checkout edits are not approved; they never reach the build.
    fs::write(f.config.flake_directory.join("source"), "unapproved edit").unwrap();
    f.system_job(Job::Update(id)).await.unwrap();
    assert_eq!(f.read("built-source"), b"committed");
    let built: Value = serde_json::from_slice(&f.read("built-lock")).unwrap();
    assert_eq!(built["nodes"]["nixpkgs"]["locked"]["rev"], revision('c'));
    assert_eq!(built["nodes"]["nixpkgs"]["original"]["ref"], "nixos-26.05");
    assert_eq!(built["nodes"]["shelllist"]["locked"]["path"], STORE_COPY);
    // Switched now, not staged for the next boot.
    assert_eq!(f.read("switch-mode"), b"switch\n");
    assert_eq!(f.profile("active"), f.root().join("candidate"));
    assert_eq!(f.profile("profile"), f.root().join("candidate"));
    // The live lock carries the new revision so the next rebuild keeps it.
    let live = f.json("flake/flake.lock");
    assert_eq!(live["nodes"]["nixpkgs"]["locked"]["rev"], revision('c'));
    assert!(live["nodes"].get("shelllist").is_none());
    let approval = transaction::read_approval(&f.config).unwrap().unwrap();
    assert_eq!(approval.system, f.root().join("candidate"));
    assert_eq!(
        approval.lock_hash,
        update_worker::fs::file_hash(&f.config.flake_directory.join("flake.lock")).unwrap()
    );
    assert!(deployed::load(&f.config, approval.deployed_lock.as_deref().unwrap()).is_ok());
    assert!(!transaction::Transaction::path(&f.config).exists());
    let record = attempt(&f);
    assert_eq!(
        (record["outcome"].as_str(), record["changed"].as_bool()),
        (Some("activated"), Some(true))
    );
    assert!(f.calls().iter().all(|args| args[..2] != ["flake", "check"]));
    assert!(f.calls().iter().all(|args| args[..2] != ["flake", "lock"]));
    // Nothing is pending afterwards, and the published set says so.
    assert!(
        f.json("state/pending.json")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn observations_for_another_branch_do_not_authorize_an_update() {
    let f = approved().await;
    let id = plan(&f);
    let directory = f.config.packages_directory();
    let mut ledger = upstream::Ledger::load(&directory).unwrap();
    ledger.inputs.get_mut("nixpkgs").unwrap().reference =
        "github:NixOS/nixpkgs/another-branch".into();
    ledger.save(&directory).unwrap();
    let calls = f.calls().len();
    let error = f.system_job(Job::Update(id)).await.unwrap_err().to_string();
    assert!(error.contains("pending updates changed"), "{error}");
    assert_eq!(f.calls().len(), calls);
    assert!(!f.root().join("switch-mode").exists());
}

#[tokio::test]
async fn failed_builds_change_nothing_name_a_blocker_and_never_retry() {
    let f = approved().await;
    let id = plan(&f);
    let lock = f.read("flake/flake.lock");
    let approval = transaction::read_approval(&f.config).unwrap();
    f.mark("fail-build");
    assert!(f.system_job(Job::Update(id.clone())).await.is_err());
    assert_eq!(f.read("flake/flake.lock"), lock);
    assert_eq!(transaction::read_approval(&f.config).unwrap(), approval);
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert!(!f.root().join("switch-mode").exists());
    let record = attempt(&f);
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["changed"], false);
    assert_eq!(record["blocker"]["item"], "input:nixpkgs");
    // One blocked item leaves nothing to update without it.
    let set = pending::compute(&f.config, now(), None);
    assert_eq!(
        update::plans(&set, update::last_attempt(&f.config).as_ref()).len(),
        1
    );
}

#[tokio::test]
async fn stale_plans_and_unapproved_states_are_refused_with_a_reason() {
    for scenario in ["stale", "no-deployed-lock", "rolled-back", "lock-edited"] {
        let f = approved().await;
        let mut id = plan(&f);
        match scenario {
            "stale" => id = "0123456789abcdef".into(),
            "no-deployed-lock" => {
                let mut approval = transaction::read_approval(&f.config).unwrap().unwrap();
                approval.deployed_lock = None;
                transaction::write_approval(&f.config, &approval).unwrap();
            }
            "rolled-back" => f.point_at_candidate(&f.config.active_system),
            _ => fs::write(f.config.flake_directory.join("flake.lock"), b"{}").unwrap(),
        }
        let calls = f.calls().len();
        let error = f.system_job(Job::Update(id)).await.unwrap_err().to_string();
        let record = attempt(&f);
        assert_eq!(record["outcome"], "refused", "{scenario}");
        assert_eq!(record["error"], error.as_str(), "{scenario}");
        assert_eq!(f.calls().len(), calls, "{scenario} built something");
        assert!(!f.root().join("switch-mode").exists(), "{scenario}");
    }
}

#[tokio::test]
async fn failed_switch_restores_the_original_system() {
    let f = approved().await;
    let id = plan(&f);
    let lock = f.read("flake/flake.lock");
    f.mark("fail-switch");
    assert!(f.system_job(Job::Update(id)).await.is_err());
    assert_eq!(f.read("flake/flake.lock"), lock);
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert_eq!(f.read("switch-original-mode"), b"switch");
    assert!(!transaction::Transaction::path(&f.config).exists());
    assert_eq!(attempt(&f)["outcome"], "failed");
}

#[tokio::test]
async fn switch_recovery_restores_runtime_and_preserves_a_concurrent_lock_edit() {
    let f = approved().await;
    let id = plan(&f);
    f.mark("fail-after-switch");
    f.mark("edit-lock-after-switch");
    let error = f.system_job(Job::Update(id)).await.unwrap_err().to_string();
    assert!(error.contains("previous system was restored"), "{error}");
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert_eq!(f.read("flake/flake.lock"), b"owner edit");
    assert!(!transaction::Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn failed_runtime_restoration_keeps_the_journal_until_explicit_recovery() {
    let f = approved().await;
    let id = plan(&f);
    f.mark("fail-after-switch");
    f.mark("fail-restore");
    assert!(f.system_job(Job::Update(id)).await.is_err());
    assert_eq!(attempt(&f)["outcome"], "partial");
    assert!(transaction::Transaction::path(&f.config).exists());
    assert_eq!(f.profile("active"), f.root().join("candidate"));
    assert!(update::refusal(&f.config).unwrap_err().contains("recovery"));
    fs::remove_file(f.root().join("fail-restore")).unwrap();
    transaction::recover(&f.config, &f.runner).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert!(!transaction::Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn the_panel_recovers_an_interrupted_deployment_without_a_rebuild() {
    let f = approved().await;
    let id = plan(&f);
    f.mark("fail-after-switch");
    f.mark("fail-restore");
    assert!(f.system_job(Job::Update(id)).await.is_err());
    fs::remove_file(f.root().join("fail-restore")).unwrap();
    assert!(update::recovery_pending(&f.config));
    assert!(update::refusal(&f.config).unwrap_err().contains("recover"));
    f.effect("systemctl", "systemctl");
    let recover = br#"{"action":"recover"}"#;
    // Admission: refused while a rebuild or update holds the deployment lock.
    let held = update_worker::fs::lock(&f.config.deployment_lock, false)
        .unwrap()
        .unwrap();
    let error = update_worker::actions::request(&f.config, &f.runner, recover)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("already running"), "{error:#}");
    // The unit itself also refuses rather than waiting or skipping silently.
    let error = f.system_job(Job::Recover).await.unwrap_err();
    assert!(error.to_string().contains("deployment lock"), "{error:#}");
    assert!(transaction::Transaction::path(&f.config).exists());
    drop(held);
    // Otherwise the request starts only the fixed recovery unit.
    update_worker::actions::request(&f.config, &f.runner, recover)
        .await
        .unwrap();
    assert_eq!(
        f.calls().last().unwrap(),
        &[
            "--no-block",
            "--job-mode=fail",
            "start",
            "nixos-update-recover.service"
        ]
    );
    for invalid in [
        &br#"{"action":"recover","plan":"0123456789abcdef"}"#[..],
        br#"{"action":"recover","tool":"codex"}"#,
        br#"{"action":"recover","unit":"sshd.service"}"#,
    ] {
        assert!(
            update_worker::actions::request(&f.config, &f.runner, invalid)
                .await
                .is_err()
        );
    }
    // The unit's job restores the original system under both locks.
    f.system_job(Job::Recover).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert!(!update::recovery_pending(&f.config));
    assert!(
        update::refusal(&f.config).is_ok(),
        "Update is offered again"
    );
    let calls = f.calls().len();
    let error = update_worker::actions::request(&f.config, &f.runner, recover)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("No interrupted deployment"));
    assert_eq!(
        f.calls().len(),
        calls,
        "nothing to recover: no unit started"
    );
    assert_eq!(Job::parse(&["recover".into()]).unwrap(), Job::Recover);
    assert!(Job::parse(&["recover".into(), "now".into()]).is_err());
    assert_eq!(Job::Recover.operation(), "recover");
}
