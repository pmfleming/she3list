mod common;
use common::{Fixture, which};
use std::{fs, os::unix::fs::PermissionsExt};
use update_worker::{graph, job::Job, source::Source, system::System, transaction};

async fn fixture() -> Fixture {
    let f = Fixture::new();
    fs::write(
        &f.config.local_build_helper,
        r#"import json,shutil,sys
from pathlib import Path
if sys.argv[1]=='prepare':
    root=Path(sys.argv[3])/'root'
    shutil.copytree(sys.argv[2],root)
    print(json.dumps({'flake':'path:'+str(root)}))
elif sys.argv[1]=='prune-lock':
    pass
else:
    raise SystemExit(2)
"#,
    )
    .unwrap();
    for name in ["original", "candidate"] {
        fs::create_dir_all(f.root().join(name).join("bin")).unwrap();
        let body = if name == "candidate" {
            format!(
                "echo \"$1\" > '{0}/switch-mode'\ntest ! -e '{0}/fail-switch'\n",
                f.root().display()
            )
        } else {
            "exit 0\n".into()
        };
        let script = f.executable(&format!("switch-{name}"), &body);
        fs::copy(
            script,
            f.root().join(name).join("bin/switch-to-configuration"),
        )
        .unwrap();
    }
    for link in [&f.config.active_system, &f.config.system_profile] {
        std::os::unix::fs::symlink(f.root().join("original"), link).unwrap();
    }
    f.executable(
        "nix-env",
        "set -eu\n[ \"$1\" = --profile ]; [ \"$3\" = --set ]; ln -sfn \"$4\" \"$2\"\n",
    );
    let script = format!(
        r#"#!{}
import json,os,sys
from pathlib import Path
root=Path({:?})
a=sys.argv[1:]
with (root/'calls').open('a') as f: f.write(json.dumps(a)+'\n')
if a[:2]==['flake','update']:
    stage=Path(a[a.index('--flake')+1].removeprefix('path:'))
    lock=json.loads((stage/'flake.lock').read_text())
    node='fast' if a[2]=='nixpkgs-unstable' else 'stable'
    lock['nodes'][node]['locked']['rev']='new-'+node
    Path(a[a.index('--output-lock-file')+1]).write_text(json.dumps(lock))
elif a[:2]==['flake','check']:
    if (root/'fail-check').exists(): raise SystemExit(9)
elif a[0]=='build':
    if (root/'fail-build').exists(): raise SystemExit(8)
    if '--out-link' in a:
        link=Path(a[a.index('--out-link')+1])
        link.unlink(missing_ok=True)
        link.symlink_to(root/'candidate')
    if '--print-out-paths' in a:
        print(root/('original' if (root/'wrong-candidate').exists() else 'candidate'))
else: raise SystemExit(7)
"#,
        which("python3").display(),
        f.root().to_str().unwrap()
    );
    let nix = f.root().join("bin/nix");
    fs::write(&nix, script).unwrap();
    fs::set_permissions(nix, fs::Permissions::from_mode(0o755)).unwrap();
    let stage = Source {
        config: &f.config,
        runner: &f.runner,
    }
    .stage()
    .await
    .unwrap();
    transaction::write_approval(
        &f.config,
        &transaction::approval(
            stage.revision,
            f.root().join("original"),
            &fs::read(stage.path.join("flake.lock")).unwrap(),
            graph::tree_identity(&stage.path).unwrap(),
        ),
    )
    .unwrap();
    f
}
async fn execute(f: &Fixture, job: Job) -> anyhow::Result<()> {
    let mut status = f.status(job.clone());
    System {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    }
    .execute(&job)
    .await
}
async fn ready(f: &mut Fixture) {
    execute(f, Job::Check(false)).await.unwrap();
    f.config.delay_seconds = 0;
    execute(f, Job::Check(false)).await.unwrap();
    assert!(f.config.state_directory.join("delayed/ready.json").exists());
}

#[tokio::test]
async fn quarantine_then_next_boot_staging() {
    let mut f = fixture().await;
    execute(&f, Job::Check(true)).await.unwrap();
    let frozen = fs::read(f.config.state_directory.join("delayed/queue.json")).unwrap();
    execute(&f, Job::Check(true)).await.unwrap();
    assert_eq!(
        fs::read(f.config.state_directory.join("delayed/queue.json")).unwrap(),
        frozen
    );
    assert!(!f.root().join("switch-mode").exists());
    f.config.delay_seconds = 0;
    execute(&f, Job::Run).await.unwrap();
    assert_eq!(
        fs::read_to_string(f.root().join("switch-mode")).unwrap(),
        "boot\n"
    );
    assert_eq!(
        fs::canonicalize(&f.config.active_system).unwrap(),
        f.root().join("original")
    );
    assert_eq!(
        fs::canonicalize(&f.config.system_profile).unwrap(),
        f.root().join("candidate")
    );
    assert!(!transaction::Transaction::path(&f.config).exists());
    assert!(!f.config.state_directory.join("delayed/ready.json").exists());
}
#[tokio::test]
async fn wrong_candidate_is_not_staged() {
    let mut f = fixture().await;
    ready(&mut f).await;
    fs::write(f.root().join("wrong-candidate"), "").unwrap();
    assert!(execute(&f, Job::Apply).await.is_err());
    assert!(!f.root().join("switch-mode").exists());
    assert!(!transaction::Transaction::path(&f.config).exists());
}
#[tokio::test]
async fn failed_boot_restores_profile_lock_and_approval() {
    let mut f = fixture().await;
    ready(&mut f).await;
    let lock = fs::read(f.config.flake_directory.join("flake.lock")).unwrap();
    let approval = transaction::read_approval(&f.config).unwrap();
    fs::write(f.root().join("fail-switch"), "").unwrap();
    assert!(execute(&f, Job::Apply).await.is_err());
    assert_eq!(
        fs::read(f.config.flake_directory.join("flake.lock")).unwrap(),
        lock
    );
    assert_eq!(transaction::read_approval(&f.config).unwrap(), approval);
    assert_eq!(
        fs::canonicalize(&f.config.system_profile).unwrap(),
        f.root().join("original")
    );
    assert!(!transaction::Transaction::path(&f.config).exists());
}
#[tokio::test]
async fn dirty_hidden_and_unapproved_sources_are_blocked() {
    let f = fixture().await;
    f.git(&["update-index", "--assume-unchanged", "source"]);
    fs::write(f.config.flake_directory.join("source"), "hidden edits").unwrap();
    execute(&f, Job::Check(true)).await.unwrap();
    assert!(!f.root().join("calls").exists());
    f.git(&["update-index", "--no-assume-unchanged", "source"]);
    f.commit("unapproved");
    execute(&f, Job::Check(true)).await.unwrap();
    assert!(!f.root().join("calls").exists());
}
#[tokio::test]
async fn corrupt_index_fails_closed_and_legacy_journal_is_not_deleted() {
    let f = fixture().await;
    fs::write(f.config.flake_directory.join(".git/index"), "corrupt").unwrap();
    assert!(execute(&f, Job::Check(true)).await.is_err());
    assert!(!f.root().join("calls").exists());
    fs::create_dir(f.config.state_directory.join("apply-transaction")).unwrap();
    assert!(execute(&f, Job::Apply).await.is_err());
    assert!(f.config.state_directory.join("apply-transaction").exists());
}
#[tokio::test]
async fn catchup_clock_rollback_runs_check_instead_of_waiting() {
    let f = fixture().await;
    fs::create_dir(f.config.state_directory.join("delayed")).unwrap();
    fs::write(
        f.config.state_directory.join("delayed/last-check"),
        "999999999999",
    )
    .unwrap();
    execute(&f, Job::CatchUp).await.unwrap();
    assert!(f.root().join("calls").exists());
}

#[tokio::test]
async fn approval_checks_manifest_and_records_native_source_identity() {
    let f = fixture().await;
    fs::write(
        &f.config.source_state_helper,
        "import pathlib,sys\nprint(pathlib.Path(sys.argv[3]).read_text())\n",
    )
    .unwrap();
    let manifest = f.root().join("manifest.json");
    let identity = serde_json::json!({"revision":f.git(&["rev-parse", "HEAD"]), "lockHash":update_worker::source::file_hash(&f.config.flake_directory.join("flake.lock")).unwrap()});
    fs::write(&manifest, serde_json::to_vec(&identity).unwrap()).unwrap();
    execute(&f, Job::Approve(manifest.clone())).await.unwrap();
    let approved = transaction::read_approval(&f.config).unwrap().unwrap();
    assert!(!approved.source_hash.is_empty());
    fs::write(&manifest, "{\"revision\":\"wrong\",\"lockHash\":\"wrong\"}").unwrap();
    assert!(execute(&f, Job::Approve(manifest)).await.is_err());
    assert_eq!(
        transaction::read_approval(&f.config).unwrap(),
        Some(approved)
    );
}

#[tokio::test]
async fn missing_native_approval_and_modified_lock_do_not_run_nix() {
    let f = fixture().await;
    let approval_path = f.config.state_directory.join("approval.json");
    let approval = fs::read(&approval_path).unwrap();
    fs::remove_file(&approval_path).unwrap();
    execute(&f, Job::Run).await.unwrap();
    assert!(!f.root().join("calls").exists());
    fs::write(approval_path, approval).unwrap();
    fs::write(
        f.config.flake_directory.join("flake.lock"),
        "unapproved lock",
    )
    .unwrap();
    execute(&f, Job::Run).await.unwrap();
    assert!(!f.root().join("calls").exists());
}

#[tokio::test]
async fn changed_source_helper_output_is_rejected_before_building() {
    let f = fixture().await;
    let mut helper = fs::read_to_string(&f.config.local_build_helper).unwrap();
    helper
        .push_str("\nif sys.argv[1]=='prepare': (root/'source').write_text('changed by helper')\n");
    fs::write(&f.config.local_build_helper, helper).unwrap();
    assert!(execute(&f, Job::Check(true)).await.is_err());
    assert!(!f.root().join("calls").exists());
}

#[tokio::test]
async fn check_failure_never_publishes_a_ready_candidate() {
    let mut f = fixture().await;
    execute(&f, Job::Check(true)).await.unwrap();
    f.config.delay_seconds = 0;
    fs::write(f.root().join("fail-check"), "").unwrap();
    assert!(execute(&f, Job::Run).await.is_err());
    assert!(!f.config.state_directory.join("delayed/ready.json").exists());
    assert!(!f.root().join("switch-mode").exists());
}

#[tokio::test]
async fn post_boot_recovery_finishes_captured_approval_without_reading_head() {
    let f = fixture().await;
    let revision = f.git(&["rev-parse", "HEAD"]);
    let mut tx = transaction::Transaction::begin(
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
    fs::remove_file(&f.config.active_system).unwrap();
    std::os::unix::fs::symlink(f.root().join("candidate"), &f.config.active_system).unwrap();
    fs::write(f.config.flake_directory.join("source"), "concurrent").unwrap();
    f.commit("concurrent");
    execute(&f, Job::Apply).await.unwrap();
    assert_eq!(
        transaction::read_approval(&f.config)
            .unwrap()
            .unwrap()
            .revision,
        revision
    );
    assert!(!transaction::Transaction::path(&f.config).exists());
}

#[tokio::test]
async fn automatic_check_preserves_queued_and_blocked_phases() {
    let f = fixture().await;
    execute(&f, Job::Run).await.unwrap();
    let status: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root().join("status.json")).unwrap()).unwrap();
    assert_eq!(status["phase"], "queued");
    fs::remove_file(f.config.state_directory.join("approval.json")).unwrap();
    execute(&f, Job::Run).await.unwrap();
    let status: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root().join("status.json")).unwrap()).unwrap();
    assert_eq!(status["phase"], "blocked");
}

#[tokio::test]
async fn local_source_gc_roots_live_for_the_entire_stage() {
    let f = fixture().await;
    let mut stage = Source {
        config: &f.config,
        runner: &f.runner,
    }
    .stage()
    .await
    .unwrap();
    graph::prepare(&f.config, &f.runner, &mut stage)
        .await
        .unwrap();
    assert_eq!(stage.workspaces.len(), 1);
    let workspace = stage.workspaces[0].path().to_owned();
    assert!(workspace.exists());
    drop(stage);
    assert!(!workspace.exists());
}
