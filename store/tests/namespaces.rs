//! Requirements 2 (namespaces) and 3 (the database is never required).
mod common;
use common::*;
use std::time::{Duration, Instant};
use store::{
    Overflow, ReadError, Refusal, Registration, Store, TableLimit, Why, WriteError, sql,
    testing::{Fault, Faults, TestStore},
};

fn refusal(store: &Store, name: &str) -> Option<Refusal> {
    match store.namespace(name).ready() {
        Err(error) => match error.why {
            Why::Disabled(refusal) => Some(refusal),
            _ => None,
        },
        Ok(_) => None,
    }
}

#[tokio::test]
async fn each_namespace_migrates_alone_and_a_failure_stays_inside_it() {
    let root = tempfile::tempdir().unwrap();
    let cap = |table| TableLimit::RefuseBeyond {
        table,
        max_rows: 10,
    };
    let failing = Registration::new("bad", "bad", Overflow::Refuse)
        .migration("CREATE TABLE bad__a(x INTEGER) STRICT;")
        .migration("CREATE TABLE bad__b(x INTEGER) STRICT; INSERT INTO bad__missing VALUES (1);")
        .limit(cap("bad__a"));
    let reaching =
        Registration::new("reach", "reach", Overflow::Refuse).migration("DROP TABLE alpha__notes;");
    let unnamed = Registration::new("unnamed", "unnamed", Overflow::Refuse)
        .migration("CREATE TABLE notes(x INTEGER) STRICT;");
    let unlimited = Registration::new("unlimited", "unlimited", Overflow::Refuse)
        .migration("CREATE TABLE unlimited__a(x INTEGER) STRICT;");
    let ending = Registration::new("ending", "ending", Overflow::Refuse).migration("COMMIT;");
    let invalid = Registration::new("not_valid", "x", Overflow::Refuse);
    let store = start(
        root.path(),
        vec![
            failing,
            reaching,
            unnamed,
            unlimited,
            ending,
            invalid,
            notes("alpha", Overflow::Refuse),
        ],
    );
    let alpha = ready(&store, "alpha").await;
    add(&alpha, "alpha", "works").await.unwrap();
    assert_eq!(bodies(&alpha, "alpha").await, ["works"]);
    for (name, why) in [
        ("bad", Refusal::MigrationFailed),
        ("reach", Refusal::MigrationFailed),
        ("unnamed", Refusal::SchemaRejected),
        ("unlimited", Refusal::SchemaRejected),
        ("ending", Refusal::MigrationFailed),
        ("not_valid", Refusal::RegistrationInvalid),
    ] {
        until(name, || refusal(&store, name).is_some()).await;
        assert_eq!(refusal(&store, name), Some(why), "{name}");
    }
    // The first of the two migrations was undone together with the second.
    assert!(store.shutdown(SOON).await);
    let fixed = Registration::new("bad", "bad", Overflow::Refuse)
        .migration("CREATE TABLE bad__a(x INTEGER) STRICT;")
        .limit(cap("bad__a"));
    let store = start(root.path(), vec![fixed]);
    ready(&store, "bad").await;
}

#[tokio::test]
async fn migrations_continue_from_the_recorded_version_and_a_newer_file_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let first = notes("alpha", Overflow::Refuse);
    let second = first
        .clone()
        .migration("ALTER TABLE alpha__notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;");
    let store = start(root.path(), vec![first.clone()]);
    add(&ready(&store, "alpha").await, "alpha", "old")
        .await
        .unwrap();
    assert!(store.shutdown(SOON).await);

    let store = start(root.path(), vec![second]);
    let alpha = ready(&store, "alpha").await;
    let rows = alpha
        .query(sql!("SELECT body, pinned FROM alpha__notes"))
        .await
        .unwrap();
    assert_eq!(
        (rows[0].text(0), rows[0].integer(1)),
        (Some("old"), Some(0))
    );
    assert!(store.shutdown(SOON).await);

    // Yesterday's program meets today's file, beside a namespace that works.
    let mut impostor = notes("beta", Overflow::Refuse);
    let store = start(root.path(), vec![first, impostor.clone()]);
    ready(&store, "beta").await;
    until("the newer schema is refused", || {
        refusal(&store, "alpha") == Some(Refusal::SchemaNewer)
    })
    .await;
    assert!(store.shutdown(SOON).await);

    impostor.identity = "somebody else";
    let store = start(root.path(), vec![impostor]);
    until("identity mismatch", || {
        refusal(&store, "beta") == Some(Refusal::IdentityMismatch)
    })
    .await;
}

/// Starting takes no time and cannot fail, whatever state the database is in.
#[tokio::test]
async fn a_service_starts_without_its_store_and_gets_it_later() {
    let started = Instant::now();
    let test = {
        let faults = Faults::default();
        faults.always(Fault::Open);
        TestStore::with(files(), vec![notes("alpha", Overflow::Refuse)], faults)
    };
    let handle = test.store.namespace("alpha");
    let error = handle.ready().err().expect("unavailable");
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(matches!(error.why, Why::Waiting(_)), "{error:?}");
    until("the reason is shown", || {
        test.store.health().detail.contains("injected fault: Open")
    })
    .await;
    assert!(
        handle
            .ready_within(Duration::from_millis(100))
            .await
            .is_err()
    );
    test.faults.clear();
    let alpha = handle.ready_within(SOON).await.expect("available");
    add(&alpha, "alpha", "late").await.unwrap();

    // Each kind of failure reaches the caller as an error, never as silence.
    test.faults.once(Fault::Write);
    let failed = add(&alpha, "alpha", "x").await.unwrap_err();
    assert!(matches!(failed, WriteError::Failed(_)) && failed.nothing_stored());
    test.faults.once(Fault::Read);
    let read = alpha.query(sql!("SELECT body FROM alpha__notes")).await;
    assert!(matches!(read, Err(ReadError::Failed(_))));
    assert_eq!(bodies(&alpha, "alpha").await, ["late"]);
    assert!(matches!(
        test.store
            .namespace("nobody")
            .ready()
            .err()
            .map(|error| error.why),
        Some(Why::NotRegistered)
    ));
}

/// A directory that cannot be used is reported, and nothing is written there.
#[tokio::test]
async fn an_unsafe_directory_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let linked = root.path().join("linked");
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    let store = Store::start(config(&linked), vec![notes("alpha", Overflow::Refuse)]);
    until("the reason is shown", || {
        store.health().detail.contains("symlink")
    })
    .await;
    assert!(store.namespace("alpha").ready().is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

/// Asking for a reopen does not get an impossible namespace past its check.
#[tokio::test]
async fn an_invalid_registration_stays_off() {
    let root = tempfile::tempdir().unwrap();
    let invalid = Registration::new("../reach", "x", Overflow::Refuse);
    let twice = || notes("alpha", Overflow::Refuse);
    let store = start(root.path(), vec![invalid, twice(), twice()]);
    ready(&store, "alpha").await;
    for _ in 0..2 {
        until("it is refused", || {
            refusal(&store, "../reach") == Some(Refusal::RegistrationInvalid)
        })
        .await;
        store.namespace("../reach").reopen();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(!root.path().join("../reach.owner.lock").exists());
    add(&ready(&store, "alpha").await, "alpha", "works")
        .await
        .unwrap();
}
