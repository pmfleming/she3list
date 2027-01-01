//! Keeping engine versions apart, and moving a database from one to the next.
mod common;
use common::*;
use std::path::{Path, PathBuf};
use store::{Overflow, Problem, Request};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn recorded(root: &Path) -> String {
    std::fs::read_to_string(root.join(format!("{}.engine", stem("alpha")))).unwrap()
}

fn pretend_version(root: &Path, version: &str) {
    std::fs::write(
        root.join(format!("{}.engine", stem("alpha"))),
        format!("version={version}\n"),
    )
    .unwrap();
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
    assert!(recorded(root.path()).starts_with(&format!("version={version}\n")));
    assert!(
        upgrade_copies(root.path()).is_empty(),
        "a new database needs no copy"
    );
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
    assert!(recorded(root.path()).starts_with(&format!("version={version}\n")));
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
    std::fs::write(main_file(root.path(), "alpha"), "damaged".repeat(2000)).unwrap();
    let store = start(root.path(), alpha());
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
}

/// If the copy cannot be made or read, the original is not touched, and
/// nothing is replaced until somebody asks for it.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_verified_copy_the_new_engine_stays_away() {
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path(), "alpha");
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
    // Asking for a check does not ask for a replacement.
    store.request_check("somebody was curious").unwrap();
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::OtherEngine);
    let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
    let Err(store::NotDone::StillBroken(same)) = again else {
        panic!("it cannot be read");
    };
    assert_eq!(same, found);
    assert_eq!(std::fs::read(&main).unwrap(), before);
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert!(!store.health().set_aside.is_empty());
}
