//! Keeping engine versions apart, and moving a database from one to the next.
mod common;
use common::*;
use std::path::{Path, PathBuf};
use store::{Overflow, Waiting, Why};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn recorded(root: &Path) -> String {
    std::fs::read_to_string(root.join("she3list.engine")).unwrap()
}

fn pretend_version(root: &Path, version: &str) {
    std::fs::write(root.join("she3list.engine"), format!("version={version}\n")).unwrap();
}

fn upgrade_copies(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root.join("snapshots"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("before-turso"))
        .collect()
}

/// The version the store reports is the engine's, not the wrapper's.
#[tokio::test]
async fn the_engine_version_is_known() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    ready(&store, "alpha").await;
    let lock = include_str!("../../Cargo.lock");
    let core = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"turso_core\""));
    let version = store.health().engine;
    assert!(
        core.unwrap().contains(&format!("version = \"{version}\"")),
        "{version}"
    );
    assert_eq!(recorded(root.path()), format!("version={version}\n"));
    assert!(
        upgrade_copies(root.path()).is_empty(),
        "a new database needs no copy"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn processes_with_different_engines_do_not_share_the_file() {
    let root = tempfile::tempdir().unwrap();
    let old = start(root.path(), alpha());
    add(&ready(&old, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    // As if the running process had been built with an earlier engine.
    pretend_version(root.path(), "0.7.0");
    let new = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
    until("it is refused", || new.health().detail.contains("Turso")).await;
    let error = new.namespace("beta").ready().err().unwrap();
    assert_eq!(error.why, Why::Waiting(Waiting::OtherEngine));
    assert!(error.detail.contains("Turso 0.7.0") && error.detail.contains(new.health().engine));
    // The one that was there first is not disturbed.
    add(&ready(&old, "alpha").await, "alpha", "two")
        .await
        .unwrap();
    // Once it has ended, the other copies the database and goes on.
    assert!(old.shutdown(SOON).await);
    add(&ready(&new, "beta").await, "beta", "three")
        .await
        .unwrap();
    assert_eq!(upgrade_copies(root.path()).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_engine_starts_with_a_verified_copy() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    add(&ready(&store, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let version = store.health().engine;
    assert!(store.shutdown(SOON).await);
    pretend_version(root.path(), "0.7.0");
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    let copies = upgrade_copies(root.path());
    assert_eq!(copies.len(), 1);
    assert!(
        copies[0]
            .to_string_lossy()
            .ends_with(&format!("-before-turso-{version}.db"))
    );
    assert_eq!(recorded(root.path()), format!("version={version}\n"));
    // Periodic snapshots do not push it out.
    for body in ["two", "three", "four", "five"] {
        add(&handle, "alpha", body).await.unwrap();
        store.snapshot().await.result.unwrap();
    }
    assert_eq!(upgrade_copies(root.path()), copies);
    assert!(store.shutdown(SOON).await);
    // It is a snapshot like any other: a recovery can use it.
    for entry in std::fs::read_dir(root.path().join("snapshots")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|end| end == "db") && !copies.contains(&path) {
            std::fs::remove_file(path).unwrap();
        }
    }
    std::fs::write(root.path().join("she3list.db"), "damaged".repeat(2000)).unwrap();
    let store = start(root.path(), alpha());
    assert_eq!(
        bodies(&ready(&store, "alpha").await, "alpha").await,
        ["one"]
    );
}

/// If the copy cannot be made or read, the original is not touched, and
/// nothing is replaced until somebody asks for it.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_verified_copy_the_new_engine_stays_away() {
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join("she3list.db");
    let store = start(root.path(), alpha());
    add(&ready(&store, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    store.snapshot().await.result.unwrap();
    assert!(store.shutdown(SOON).await);
    pretend_version(root.path(), "0.7.0");
    std::fs::write(&main, "written differently".repeat(1000)).unwrap();
    let before = std::fs::read(&main).unwrap();
    let store = start(root.path(), alpha());
    until("it is refused", || {
        store.health().detail.contains("cannot read the database")
    })
    .await;
    assert!(store.namespace("alpha").ready().is_err());
    assert_eq!(std::fs::read(&main).unwrap(), before);
    assert!(store.health().set_aside.is_empty() && store.health().last_recovery.is_none());
    store.request_recovery("the user said so").unwrap();
    assert_eq!(
        bodies(&ready(&store, "alpha").await, "alpha").await,
        ["one"]
    );
    assert!(!store.health().set_aside.is_empty());
}
