use crate::common::Fixture;
use std::fs;
use update_worker::fs::read_regular;

#[tokio::test]
async fn git_inspection_errors_are_never_treated_as_clean_sources() {
    let f = Fixture::new();
    fs::write(f.config.flake_directory.join(".git/index"), "broken").unwrap();
    assert!(f.source().clean_except_lock().await.is_err());
    fs::remove_dir_all(f.config.flake_directory.join(".git")).unwrap();
    assert!(f.source().stage().await.is_err());
}

#[tokio::test]
async fn source_inspection_never_executes_repository_fsmonitor() {
    let f = Fixture::new();
    let hook = f.effect("hook", "hook");
    f.git(&["config", "core.fsmonitor", hook.to_str().unwrap()]);
    assert!(f.source().clean_except_lock().await.unwrap());
    f.source().stage().await.unwrap();
    assert!(!f.root().join("executed").exists());
}

#[tokio::test]
async fn unsafe_git_trees_are_rejected_before_evaluation() {
    for (name, target) in [
        ("escape", "../outside"),
        ("absolute", "/etc/passwd"),
        ("cycle", "cycle"),
        ("dangling", "missing"),
        ("flake.lock", "source"),
    ] {
        let f = Fixture::new();
        let path = f.config.flake_directory.join(name);
        if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        std::os::unix::fs::symlink(target, path).unwrap();
        f.commit("unsafe tree");
        assert!(f.source().stage().await.is_err(), "accepted {name}");
        assert!(f.calls().is_empty());
    }
    let f = Fixture::new();
    let revision = f.git(&["rev-parse", "HEAD"]);
    f.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{revision},submodule"),
    ]);
    f.git(&["commit", "-qm", "submodule"]);
    assert!(f.source().stage().await.is_err());
    // Lexically contained links can escape through another link's directory target.
    let f = Fixture::new();
    fs::create_dir(f.config.flake_directory.join("dir")).unwrap();
    for (name, target) in [("b", "."), ("dir/a", "../b"), ("dir/escape", "a/../..")] {
        std::os::unix::fs::symlink(target, f.config.flake_directory.join(name)).unwrap();
    }
    f.commit("chained escape");
    assert!(f.source().stage().await.is_err());
}

#[tokio::test]
async fn live_lock_must_be_regular_and_cannot_redirect_snapshot_reads() {
    let f = Fixture::new();
    let lock = f.config.flake_directory.join("flake.lock");
    let original = fs::read(&lock).unwrap();
    fs::rename(&lock, f.root().join("outside-lock")).unwrap();
    std::os::unix::fs::symlink(f.root().join("outside-lock"), &lock).unwrap();
    assert!(read_regular(&lock).is_err());
    assert!(f.source().stage().await.is_err());
    assert_eq!(f.read("outside-lock"), original);
    fs::remove_file(&lock).unwrap();
    nix::unistd::mkfifo(&lock, nix::sys::stat::Mode::S_IRUSR).unwrap();
    assert!(read_regular(&lock).is_err());
    assert!(f.source().stage().await.is_err());
}
