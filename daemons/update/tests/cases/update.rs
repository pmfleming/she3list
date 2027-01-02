use crate::common::Fixture;
use serde_json::{Value, json};
use shelllist_daemon_core::{BlockingCaller, blocking_caller::NoAnswer, socket::Refused};
use std::{fs, time::Duration};
use update_api::{
    UpdateActions,
    actions::Begin,
    building::BuildSettings,
    params::Action,
    refusals::{NotStarted, WhyNot},
};
use update_worker::{
    building, deployed,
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

/// What a person is answered who asks for it.
async fn begin(f: &Fixture, action: Action) -> Result<(), Refused<NotStarted>> {
    let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let call = tokio::task::spawn_blocking(move || {
        let stream = theirs.into_std().unwrap();
        stream.set_nonblocking(false).unwrap();
        let long = Duration::from_secs(20);
        let mut root = BlockingCaller::over(UpdateActions, stream, long).unwrap();
        root.call::<Begin>(&action, long)
    });
    let served = update_worker::actions::serve(&f.config, &f.runner, ours);
    served.await.unwrap();
    call.await.unwrap().map_err(|why| match why {
        NoAnswer::Refused(refused) => refused,
        why => panic!("no answer: {why}"),
    })
}

fn why_not(f: &Fixture) -> Option<WhyNot> {
    update::refusal(&f.config).err().map(|it| it.why)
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
    for scenario in [
        "stale",
        "another-branch",
        "no-deployed-lock",
        "rolled-back",
        "lock-edited",
    ] {
        let f = approved().await;
        let mut id = plan(&f);
        match scenario {
            "stale" => id = "0123456789abcdef".into(),
            // Observations for another branch do not authorize the plan.
            "another-branch" => {
                let directory = f.config.packages_directory();
                let mut ledger = upstream::Ledger::load(&directory).unwrap();
                ledger.inputs.get_mut("nixpkgs").unwrap().reference =
                    "github:NixOS/nixpkgs/another-branch".into();
                ledger.save(&directory).unwrap();
            }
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
        if matches!(scenario, "stale" | "another-branch") {
            assert!(error.contains("pending updates changed"), "{error}");
        }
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

/// A failed runtime restoration keeps the journal until an explicit recovery,
/// which the panel requests without a rebuild.
#[tokio::test]
async fn the_panel_recovers_an_interrupted_deployment_without_a_rebuild() {
    let f = approved().await;
    let id = plan(&f);
    f.mark("fail-after-switch");
    f.mark("fail-restore");
    assert!(f.system_job(Job::Update(id)).await.is_err());
    assert_eq!(attempt(&f)["outcome"], "partial");
    assert_eq!(f.profile("active"), f.root().join("candidate"));
    assert_eq!(why_not(&f), Some(WhyNot::NeedsRecovery));
    fs::remove_file(f.root().join("fail-restore")).unwrap();
    assert!(update::recovery_pending(&f.config));
    assert_eq!(why_not(&f), Some(WhyNot::NeedsRecovery));
    f.effect("systemctl", "systemctl");
    // Admission: refused while a rebuild or update holds the deployment lock.
    let held = update_worker::fs::lock(&f.config.deployment_lock, false)
        .unwrap()
        .unwrap();
    let refused = begin(&f, Action::Recover).await.unwrap_err();
    assert_eq!(refused, Refused::Said(NotStarted::Running));
    // The unit itself also refuses rather than waiting or skipping silently.
    let error = f.system_job(Job::Recover).await.unwrap_err();
    assert!(error.to_string().contains("deployment lock"), "{error:#}");
    assert!(transaction::Transaction::path(&f.config).exists());
    drop(held);
    // Otherwise the request starts only the fixed recovery unit.
    begin(&f, Action::Recover).await.unwrap();
    assert_eq!(
        f.calls().last().unwrap(),
        &[
            "--no-block",
            "--job-mode=fail",
            "start",
            "nixos-update-recover.service"
        ]
    );
    // The unit's job restores the original system under both locks.
    f.system_job(Job::Recover).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert!(!update::recovery_pending(&f.config));
    assert_eq!(why_not(&f), None, "Update is offered again");
    let calls = f.calls().len();
    let refused = begin(&f, Action::Recover).await.unwrap_err();
    assert_eq!(refused, Refused::Said(NotStarted::NothingToRecover));
    assert_eq!(
        f.calls().len(),
        calls,
        "nothing to recover: no unit started"
    );
    assert_eq!(Job::parse(&["recover".into()]).unwrap(), Job::Recover);
    assert!(Job::parse(&["recover".into(), "now".into()]).is_err());
    assert_eq!(Job::Recover.operation(), "recover");
}

/// Only the units that are written down here are started, with nothing of the caller in them.
#[tokio::test]
async fn an_action_starts_its_own_unit_and_an_update_only_what_is_pending_now() {
    let f = approved().await;
    f.effect("systemctl", "systemctl");
    let plan = plan(&f);
    let apply = format!("nixos-update-apply@{plan}.service");
    for (action, unit) in [
        (Action::CheckSystem, "nixos-update-check-all.service"),
        (Action::CheckAiTools, "nixos-ai-tools-check.service"),
        (
            Action::CheckApplications,
            "nixos-update-application-releases.service",
        ),
        (Action::CheckPackages, "nixos-package-availability.service"),
        (Action::Update { plan: plan.clone() }, &apply),
    ] {
        begin(&f, action).await.unwrap();
        let started = ["--no-block", "--job-mode=fail", "start", unit];
        assert_eq!(f.calls().last().unwrap(), &started);
    }
    let calls = f.calls().len();
    let update = |plan: &str| Action::Update { plan: plan.into() };
    for plan in ["", "0123456789ABCDEF", "../../etc/passwd", "a b"] {
        let refused = begin(&f, update(plan)).await.unwrap_err();
        assert!(matches!(refused, Refused::Invalid { .. }), "{plan}");
    }
    let refused = begin(&f, update("0123456789abcdef")).await.unwrap_err();
    assert_eq!(refused, Refused::Said(NotStarted::Changed));
    let held = update_worker::fs::lock(&f.config.deployment_lock, false)
        .unwrap()
        .unwrap();
    for action in [update(&plan), Action::Reboot] {
        let refused = begin(&f, action).await.unwrap_err();
        assert_eq!(refused, Refused::Said(NotStarted::Running));
    }
    drop(held);
    fs::write(f.config.flake_directory.join("flake.lock"), b"{}").unwrap();
    let refused = begin(&f, update(&plan)).await.unwrap_err();
    let why = NotStarted::Blocked(WhyNot::LockChanged);
    assert_eq!(refused, Refused::Said(why));
    f.point_at_candidate(&f.config.active_system);
    let refused = begin(&f, Action::Reboot).await.unwrap_err();
    let why = NotStarted::Blocked(WhyNot::OtherNextBoot);
    assert_eq!(refused, Refused::Said(why));
    assert_eq!(f.calls().len(), calls, "nothing was started");
}

fn choose(f: &Fixture, in_background: bool, on_battery: bool) {
    let chosen = BuildSettings {
        in_background,
        on_battery,
    };
    assert_eq!(building::choose(&f.config, chosen).unwrap(), chosen);
}

async fn build_ahead(f: &Fixture) -> anyhow::Result<i32> {
    update_worker::cli::administer_as(&f.config, &["build-pending"]).await
}

/// The system of the pending plan is built once, and nothing else becomes of it until somebody
/// asks for the update.
#[tokio::test]
async fn what_is_pending_is_built_ahead_once_and_not_installed() {
    let f = approved().await;
    choose(&f, true, false);
    let id = plan(&f);
    let lock = f.read("flake/flake.lock");
    let held = update_worker::fs::lock(&f.config.deployment_lock, false)
        .unwrap()
        .unwrap();
    let calls = f.calls().len();
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls, "a rebuild is under way");
    drop(held);
    build_ahead(&f).await.unwrap();
    let built: Value = serde_json::from_slice(&f.read("built-lock")).unwrap();
    assert_eq!(built["nodes"]["nixpkgs"]["locked"]["rev"], revision('c'));
    let ahead = f.config.state_directory.join("update/ahead");
    let link = ahead.join(&id).join("build-1");
    assert_eq!(fs::canonicalize(link).unwrap(), f.root().join("candidate"));
    assert!(!f.root().join("switch-mode").exists());
    assert_eq!(f.profile("active"), f.root().join("original"));
    assert_eq!(f.profile("profile"), f.root().join("original"));
    assert_eq!(f.read("flake/flake.lock"), lock);
    assert!(!f.root().join("state/update/attempt.json").exists());
    assert!(!transaction::Transaction::path(&f.config).exists());
    let calls = f.calls().len();
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls, "it was built already");
    assert_eq!(plan(&f), id);
    f.system_job(Job::Update(id)).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("candidate"));
    // Nothing is pending, so nothing is kept for it.
    build_ahead(&f).await.unwrap();
    assert_eq!(fs::read_dir(ahead).unwrap().count(), 0);
}

#[tokio::test]
async fn a_plan_that_does_not_build_ahead_is_not_tried_again_by_itself() {
    let f = approved().await;
    choose(&f, true, false);
    let id = plan(&f);
    f.mark("fail-build");
    assert!(build_ahead(&f).await.is_err());
    let calls = f.calls().len();
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls);
    // It is no attempt of the person, who can still ask for it.
    assert!(update::last_attempt(&f.config).is_none());
    fs::remove_file(f.root().join("fail-build")).unwrap();
    f.system_job(Job::Update(id)).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("candidate"));
}

/// What the last rebuild did not approve is not built either.
#[tokio::test]
async fn nothing_is_built_ahead_where_an_update_would_be_refused() {
    let f = approved().await;
    choose(&f, true, false);
    fs::write(f.config.flake_directory.join("flake.lock"), b"{}").unwrap();
    assert_eq!(why_not(&f), Some(WhyNot::LockChanged));
    let calls = f.calls().len();
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls);
}

/// Nobody has chosen it: nothing is built. On battery it waits, and is built when mains power
/// has come.
#[tokio::test]
async fn the_computer_builds_by_itself_only_where_and_on_what_power_it_was_chosen() {
    let f = approved().await;
    let id = plan(&f);
    let calls = f.calls().len();
    let built = f.config.state_directory.join("update/ahead").join(id);
    build_ahead(&f).await.unwrap();
    choose(&f, false, true);
    build_ahead(&f).await.unwrap();
    choose(&f, true, false);
    f.mark("on-battery");
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls, "nothing was begun");
    assert!(!built.exists(), "a plan that waits was not tried");
    fs::remove_file(f.root().join("on-battery")).unwrap();
    build_ahead(&f).await.unwrap();
    assert!(built.join("build-1").exists());
}

#[tokio::test]
async fn on_battery_it_is_built_where_that_was_chosen_too() {
    let f = approved().await;
    let id = plan(&f);
    choose(&f, true, true);
    f.mark("on-battery");
    build_ahead(&f).await.unwrap();
    let ahead = f.config.state_directory.join("update/ahead");
    assert!(ahead.join(id).join("build-1").exists());
}

/// The press is the choice of the person, whatever the settings are.
#[tokio::test]
async fn an_update_by_hand_builds_on_battery() {
    let f = approved().await;
    let id = plan(&f);
    f.mark("on-battery");
    f.system_job(Job::Update(id)).await.unwrap();
    assert_eq!(f.profile("active"), f.root().join("candidate"));
}
