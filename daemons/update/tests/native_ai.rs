mod common;
use common::Fixture;
use std::fs;
use update_worker::{ai::Ai, job::Job, source::Source};

#[tokio::test]
async fn update_uses_committed_source_and_stable_profile_then_fast_path() {
    let f = Fixture::new();
    f.fake_nix();
    fs::write(f.config.flake_directory.join("source"), "dirty").unwrap();
    let original = fs::read(f.config.flake_directory.join("flake.lock")).unwrap();
    let mut status = f.status(Job::AiUpdate);
    let mut ai = Ai {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    };
    ai.update().await.unwrap();
    assert_eq!(
        fs::read_to_string(f.root().join("observed-source")).unwrap(),
        "committed"
    );
    assert_eq!(
        fs::read(f.config.flake_directory.join("flake.lock")).unwrap(),
        original
    );
    assert_eq!(
        fs::canonicalize(f.config.ai_state_directory.join("current")).unwrap(),
        f.root().join("new-profile")
    );
    ai.update().await.unwrap();
    assert_eq!(
        fs::read_to_string(f.root().join("calls"))
            .unwrap()
            .lines()
            .count(),
        4
    );
}
#[tokio::test]
async fn failed_extensions_preserve_profile_and_metadata() {
    let f = Fixture::new();
    f.fake_nix();
    fs::write(f.root().join("fail-extensions"), "").unwrap();
    let mut status = f.status(Job::AiUpdate);
    assert!(
        Ai {
            config: &f.config,
            runner: &f.runner,
            status: &mut status
        }
        .update()
        .await
        .is_err()
    );
    assert_eq!(
        fs::canonicalize(f.config.ai_state_directory.join("current")).unwrap(),
        f.root().join("old-profile")
    );
    assert!(!f.config.ai_state_directory.join("receipt.json").exists());
    assert!(!f.config.ai_state_directory.join("last-success").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("calls"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}
#[tokio::test]
async fn failed_profile_preserves_success_metadata() {
    let f = Fixture::new();
    f.fake_nix();
    fs::write(f.root().join("fail-profile"), "").unwrap();
    let mut status = f.status(Job::AiUpdate);
    assert!(
        Ai {
            config: &f.config,
            runner: &f.runner,
            status: &mut status
        }
        .update()
        .await
        .is_err()
    );
    assert_eq!(
        fs::canonicalize(f.config.ai_state_directory.join("current")).unwrap(),
        f.root().join("old-profile")
    );
    assert!(!f.config.ai_state_directory.join("last-success").exists());
}
#[tokio::test]
async fn source_rejects_escape_and_git_status_error() {
    let f = Fixture::new();
    std::os::unix::fs::symlink(f.root(), f.config.flake_directory.join("escape")).unwrap();
    f.commit("escape");
    let source = Source {
        config: &f.config,
        runner: &f.runner,
    };
    assert!(source.stage().await.is_err());
    fs::write(f.config.flake_directory.join(".git/index"), "broken").unwrap();
    assert!(source.clean_except_lock().await.is_err());
}
#[tokio::test]
async fn git_fsmonitor_is_never_executed() {
    let f = Fixture::new();
    let marker = f.root().join("executed");
    let hook = f.executable("hook", &format!("touch '{}'", marker.display()));
    f.git(&["config", "core.fsmonitor", hook.to_str().unwrap()]);
    let source = Source {
        config: &f.config,
        runner: &f.runner,
    };
    assert!(source.clean_except_lock().await.unwrap());
    source.stage().await.unwrap();
    assert!(!marker.exists());
}
#[tokio::test]
async fn legacy_lock_contention_skips_and_staleness_has_no_nix_effect() {
    let f = Fixture::new();
    f.fake_nix();
    let mut status = f.status(Job::AiUpdate);
    let _lock = update_worker::fs::lock(&f.config.ai_state_directory.join("update.lock"), true)
        .unwrap()
        .unwrap();
    let mut ai = Ai {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    };
    ai.update().await.unwrap();
    ai.stale().await.unwrap();
    assert!(!f.root().join("calls").exists());
}

#[tokio::test]
async fn receipt_failure_does_not_claim_success_and_forces_checked_retry() {
    let f = Fixture::new();
    f.fake_nix();
    let receipt = f.config.ai_state_directory.join("receipt.json");
    fs::create_dir(&receipt).unwrap();
    // Avoid the fast-path receipt read on the first update.
    fs::remove_file(f.config.ai_state_directory.join("current")).unwrap();
    let mut status = f.status(Job::AiUpdate);
    let mut ai = Ai {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    };
    assert!(ai.update().await.is_err());
    assert!(!f.config.ai_state_directory.join("last-success").exists());
    fs::remove_dir(receipt).unwrap();
    ai.update().await.unwrap();
    assert!(f.config.ai_state_directory.join("last-success").exists());
}

#[tokio::test]
async fn changed_source_and_dangling_profile_force_rebuilds() {
    let f = Fixture::new();
    f.fake_nix();
    let mut status = f.status(Job::AiUpdate);
    let mut ai = Ai {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    };
    ai.update().await.unwrap();
    fs::write(f.config.flake_directory.join("source"), "new source").unwrap();
    f.commit("change");
    ai.update().await.unwrap();
    assert_eq!(
        fs::read_to_string(f.root().join("calls"))
            .unwrap()
            .lines()
            .count(),
        6
    );
    fs::remove_dir(f.root().join("new-profile")).unwrap();
    // Fake Nix still publishes a dangling link, so canonicalization fails closed.
    assert!(ai.update().await.is_err());
    assert_eq!(
        fs::read_to_string(f.root().join("calls"))
            .unwrap()
            .lines()
            .count(),
        9
    );
}

#[tokio::test]
async fn archived_lock_link_and_chained_escape_are_rejected() {
    let f = Fixture::new();
    let lock = f.config.flake_directory.join("flake.lock");
    fs::rename(&lock, f.config.flake_directory.join("real-lock")).unwrap();
    std::os::unix::fs::symlink("real-lock", &lock).unwrap();
    f.commit("lock link");
    assert!(update_worker::source::read_regular(&lock).is_err());
    let fifo = f.root().join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
    assert!(update_worker::source::read_regular(&fifo).is_err());
    assert!(
        Source {
            config: &f.config,
            runner: &f.runner
        }
        .stage()
        .await
        .is_err()
    );
    let tree = f.root().join("tree");
    fs::create_dir_all(tree.join("dir")).unwrap();
    std::os::unix::fs::symlink(".", tree.join("b")).unwrap();
    std::os::unix::fs::symlink("../b", tree.join("dir/a")).unwrap();
    std::os::unix::fs::symlink("a/../..", tree.join("dir/escape")).unwrap();
    assert!(update_worker::source::validate_tree(&tree, &tree).is_err());
}

#[tokio::test]
async fn future_success_is_stale_and_notifications_are_throttled() {
    let f = Fixture::new();
    f.fake_nix();
    fs::write(
        f.config.ai_state_directory.join("last-success"),
        "999999999999",
    )
    .unwrap();
    let mut status = f.status(Job::AiStale);
    let mut ai = Ai {
        config: &f.config,
        runner: &f.runner,
        status: &mut status,
    };
    ai.stale().await.unwrap();
    let marker = fs::read(f.config.ai_state_directory.join("last-stale-notification")).unwrap();
    ai.stale().await.unwrap();
    assert_eq!(
        fs::read(f.config.ai_state_directory.join("last-stale-notification")).unwrap(),
        marker
    );
    let status: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root().join("status.json")).unwrap()).unwrap();
    assert_eq!(status["phase"], "stale");
    assert!(!f.root().join("calls").exists());
}
