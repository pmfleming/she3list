use super::*;
use std::os::unix::fs::PermissionsExt;

fn legacy_catalog() -> Catalog {
    let catalog = Catalog::seed(&ActivityConfig::default());
    let (catalog, _) = catalog
        .add(
            Place {
                name: "Dublin".into(),
                country: "Ireland".into(),
                region: String::new(),
                timezone: "Europe/Dublin".into(),
                latitude: 53.3498,
                longitude: -6.2603,
            },
            1,
        )
        .unwrap();
    catalog
}

#[tokio::test]
async fn a_fresh_store_is_private_owned_and_seeded_with_home() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, catalog) = LocationStore::open(root.clone(), None, ActivityConfig::default())
        .await
        .unwrap();
    assert_eq!(catalog.cities.len(), 1);
    assert_eq!(catalog.cities[0].id, HOME);
    assert!(
        LocationStore::open(root.clone(), None, ActivityConfig::default())
            .await
            .is_err(),
        "one owner at a time"
    );
    assert_eq!(
        fs::metadata(&root).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(root.join("locations.db"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    store.shutdown().await.unwrap();
    let (_store, reopened) = LocationStore::open(root, None, ActivityConfig::default())
        .await
        .unwrap();
    assert_eq!(reopened.cities, catalog.cities);
}

#[tokio::test]
async fn every_sidecar_is_private_after_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, catalog) = LocationStore::open(root.clone(), None, ActivityConfig::default())
        .await
        .unwrap();
    let (next, _) = catalog
        .add(legacy_catalog().cities[1].place.clone(), catalog.revision)
        .unwrap();
    assert_eq!(store.save_catalog(next).await, Outcome::Saved);
    // Turso 0.8.3 with multiprocess WAL creates `-tshm`, not `-shm`.
    assert!(root.join("locations.db-tshm").exists());
    for entry in fs::read_dir(&root).unwrap() {
        let entry = entry.unwrap();
        assert_eq!(
            entry.metadata().unwrap().permissions().mode() & 0o777,
            0o600,
            "{}",
            entry.file_name().to_string_lossy()
        );
    }
}

#[tokio::test]
async fn the_json_catalog_is_imported_once_and_kept_as_a_hashed_backup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let legacy = dir.path().join("locations.json");
    let catalog = legacy_catalog();
    let bytes = serde_json::to_vec(&catalog).unwrap();
    fs::write(&legacy, &bytes).unwrap();
    let open = || {
        LocationStore::open(
            root.clone(),
            Some(legacy.clone()),
            ActivityConfig::default(),
        )
    };
    let (store, imported) = open().await.unwrap();
    assert_eq!(imported.cities, catalog.cities);
    assert_eq!(imported.revision, catalog.revision);
    assert_eq!(imported.next_id, catalog.next_id);
    assert_eq!(fs::read(&legacy).unwrap(), bytes, "the original is kept");
    let backup = root.join(format!("legacy-locations-{}.json", fingerprint(&bytes)));
    assert_eq!(fs::read(&backup).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Later changes live in the store; the import is never replayed.
    let (next, _) = imported
        .add(
            Place {
                name: "Taipei".into(),
                country: String::new(),
                region: String::new(),
                timezone: "Asia/Taipei".into(),
                latitude: 25.03,
                longitude: 121.57,
            },
            imported.revision,
        )
        .unwrap();
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    store.shutdown().await.unwrap();
    let (store, reopened) = open().await.unwrap();
    assert_eq!(reopened.cities, next.cities);
    store.shutdown().await.unwrap();
    // Moving the original away is fine; changing it is not a second import.
    fs::remove_file(&legacy).unwrap();
    let (store, _) = open().await.unwrap();
    store.shutdown().await.unwrap();
    fs::write(&legacy, b"{}").unwrap();
    assert!(open().await.is_err());
}

#[tokio::test]
async fn a_broken_legacy_catalog_is_refused_and_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let legacy = dir.path().join("locations.json");
    fs::write(&legacy, b"broken").unwrap();
    assert!(
        LocationStore::open(
            root.clone(),
            Some(legacy.clone()),
            ActivityConfig::default()
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read(&legacy).unwrap(), b"broken");
    // Nothing was imported: a fixed file still imports later.
    fs::write(&legacy, serde_json::to_vec(&legacy_catalog()).unwrap()).unwrap();
    let (_store, catalog) = LocationStore::open(root, Some(legacy), ActivityConfig::default())
        .await
        .unwrap();
    assert_eq!(catalog.cities.len(), 2);
}

#[tokio::test]
async fn the_schema_itself_allows_exactly_one_home() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let _owner = own(&root).unwrap();
    let seed = Seed {
        legacy: None,
        config: ActivityConfig::default(),
    };
    let mut db = Database::open(&root, Some(&seed)).await.unwrap();
    let insert =
        "INSERT INTO cities VALUES('city:1','Dublin','','','Europe/Dublin',53.3,-6.2,1,1,1,1)";
    let second_home = db
        .transaction(async |conn| {
            conn.execute(insert, ()).await?;
            Ok(())
        })
        .await;
    // Turso rolled these back cleanly: no reopen is needed.
    assert!(
        second_home.is_err_and(|failed| !failed.unknown),
        "a second Home violates the index"
    );
    let unforecast_home = db
        .transaction(async |conn| {
            conn.execute("UPDATE cities SET weather=0 WHERE home=1", ())
                .await?;
            Ok(())
        })
        .await;
    assert!(
        unforecast_home.is_err_and(|failed| !failed.unknown),
        "Home needs coordinates and weather"
    );
    // A rejected write rolls back and leaves the store usable.
    let mut catalog = db.catalog().await.unwrap();
    assert_eq!(catalog.cities.len(), 1);
    catalog.cities.clear();
    assert!(
        db.save_catalog(catalog)
            .await
            .is_err_and(|failed| !failed.unknown),
        "Home is required"
    );
    assert_eq!(db.catalog().await.unwrap().cities.len(), 1);
    assert_eq!(
        db.integer("PRAGMA application_id").await.unwrap(),
        APPLICATION_ID
    );
}

#[tokio::test]
async fn a_foreign_or_empty_database_is_preserved_not_reinitialised() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    fs::write(root.join("locations.db"), b"").unwrap();
    assert!(
        LocationStore::open(root.clone(), None, ActivityConfig::default())
            .await
            .is_err()
    );
    assert_eq!(fs::read(root.join("locations.db")).unwrap(), b"");
}

#[tokio::test]
async fn the_location_log_keeps_the_newest_two_hundred_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, _) = LocationStore::open(root.clone(), None, ActivityConfig::default())
        .await
        .unwrap();
    assert_eq!(store.last_location().await.unwrap(), None);
    let entry = |n: i64| LoggedLocation {
        accepted_unix_ms: 1_766_400_000_000 + n,
        timezone: "Europe/Dublin".into(),
        latitude: 53.35,
        longitude: -6.26,
        source: crate::model::LocationSource::Ip,
        accuracy_meters: (n % 2 == 0).then_some(26_000.0),
        mode: Some("automatic".into()),
    };
    for n in 0..LOG_ROWS + 5 {
        assert_eq!(store.record_location(entry(n)).await, Outcome::Saved);
    }
    assert_eq!(
        store.last_location().await.unwrap(),
        Some(entry(LOG_ROWS + 4))
    );
    store.shutdown().await.unwrap();
    let db = Database::open(&root, None).await.unwrap();
    assert_eq!(
        db.integer("SELECT count(*) FROM location_log")
            .await
            .unwrap(),
        LOG_ROWS
    );
    assert_eq!(
        db.integer("SELECT min(accepted_unix_ms) FROM location_log")
            .await
            .unwrap(),
        1_766_400_000_000 + 5
    );
    // The schema refuses what the log must never hold.
    let mut db = db;
    let invalid = db
        .transaction(async |conn| {
            conn.execute(
                "INSERT INTO location_log(accepted_unix_ms,timezone,latitude,longitude,source) VALUES(1,'Europe/Dublin',91,0,'ip')",
                (),
            )
            .await?;
            Ok(())
        })
        .await;
    assert!(invalid.is_err_and(|failed| !failed.unknown));
}

// Recovery after a failed write. `Disk` tests fail Turso's real WAL I/O (its
// own syscall backend, with the next write or fsync failing); `faults::arm`
// tests use the hook points in the transaction and reopen path.
use super::faults::{self, Disk, Fault, Wal};

fn dublin() -> Place {
    legacy_catalog().cities[1].place.clone()
}

async fn open_at(root: &Path) -> (LocationStore, Catalog) {
    LocationStore::open(root.to_owned(), None, ActivityConfig::default())
        .await
        .unwrap()
}

/// What the next process finds, once this one has let the store go.
async fn after_restart(store: LocationStore, root: &Path) -> Catalog {
    store.shutdown().await.unwrap();
    let (store, catalog) = open_at(root).await;
    store.shutdown().await.unwrap();
    catalog
}

#[tokio::test]
async fn a_commit_lost_to_a_full_disk_is_not_saved_and_the_next_write_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let disk = Disk::install(&root);
    let (store, home) = open_at(&root).await;
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    disk.fail_next(Wal::NoSpace);
    match store.save_catalog(next.clone()).await {
        Outcome::NotSaved(failure, durable) => {
            assert!(failure.disk_full, "{}", failure.cause);
            assert_eq!(durable, home);
        }
        other => panic!("{other:?}"),
    }
    assert!(!disk.pending(), "the commit reached the WAL");
    assert_eq!(store.unavailable(), None);
    // Nothing is replayed and nothing is refused: the same change saves now.
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    assert_eq!(after_restart(store, &root).await, next);
}

#[tokio::test]
async fn a_forecast_lost_to_a_full_disk_does_not_stop_city_saves() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let disk = Disk::install(&root);
    let (store, home) = open_at(&root).await;
    disk.fail_next(Wal::NoSpace);
    let reading = WeatherState {
        id: HOME.into(),
        updated_unix_ms: 1,
        ..Default::default()
    };
    assert!(matches!(
        store.save_forecasts(vec![reading]).await,
        Outcome::NotSaved(
            Failure {
                disk_full: true,
                ..
            },
            _
        )
    ));
    assert!(!disk.pending());
    assert!(store.forecasts().await.unwrap().is_empty());
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    assert_eq!(after_restart(store, &root).await, next);
}

#[tokio::test]
async fn a_commit_that_landed_but_reported_failure_is_saved() {
    // Real: the WAL frames are written and fsync fails.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let disk = Disk::install(&root);
    let (store, home) = open_at(&root).await;
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    disk.fail_next(Wal::SyncFails);
    let outcome = store.save_catalog(next.clone()).await;
    assert!(!disk.pending(), "the commit reached fsync");
    let durable = store.catalog().await.unwrap();
    // Whatever Turso made of it, the report agrees with the disk.
    assert_eq!(outcome == Outcome::Saved, durable == next, "{outcome:?}");
    assert_eq!(outcome, Outcome::Saved);
    assert_eq!(after_restart(store, &root).await, next);

    // Hook: COMMIT succeeds, then reports a failure.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, home) = open_at(&root).await;
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    faults::arm(&root, Fault::LandedCommit);
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    assert!(!faults::armed(&root, Fault::LandedCommit));
    assert_eq!(store.catalog().await.unwrap(), next);
    assert_eq!(after_restart(store, &root).await, next);
}

#[tokio::test]
async fn rollback_and_sidecar_failures_take_the_reopen_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, home) = open_at(&root).await;
    // A failing reopen shows whether a failure took the reopen path.
    faults::arm(&root, Fault::Reopen);
    let rejected = WeatherState {
        id: "x".repeat(241),
        ..Default::default()
    };
    // A statement Turso rejects and rolls back cleanly needs no reopen...
    assert!(matches!(
        store.save_forecasts(vec![rejected.clone()]).await,
        Outcome::NotSaved(..)
    ));
    assert!(faults::armed(&root, Fault::Reopen));
    // ...but when ROLLBACK fails, only a reopen can say what is durable.
    faults::arm(&root, Fault::Rollback);
    assert!(matches!(
        store.save_forecasts(vec![rejected]).await,
        Outcome::Unavailable(_)
    ));
    assert!(!faults::armed(&root, Fault::Rollback));
    assert!(!faults::armed(&root, Fault::Reopen));
    store.expire_retry().await;
    assert_eq!(store.recover().await, Ok(home.clone()));

    // Sidecars left unprotected after a commit: reopen, and find it landed.
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    faults::arm(&root, Fault::Sidecar);
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    assert!(!faults::armed(&root, Fault::Sidecar));
    let mut cork = dublin();
    cork.name = "Cork".into();
    cork.latitude = 51.9;
    cork.longitude = -8.47;
    let (last, _) = next.add(cork, next.revision).unwrap();
    faults::arm(&root, Fault::Sidecar);
    faults::arm(&root, Fault::Reopen);
    assert!(matches!(
        store.save_catalog(last.clone()).await,
        Outcome::Unavailable(_)
    ));
    assert!(!faults::armed(&root, Fault::Reopen));
    store.expire_retry().await;
    assert_eq!(store.recover().await, Ok(last));
}

#[tokio::test]
async fn an_unavailable_store_keeps_its_lock_and_retries_at_most_every_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, home) = open_at(&root).await;
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    faults::arm(&root, Fault::LostCommit);
    faults::arm(&root, Fault::Reopen);
    let Outcome::Unavailable(failure) = store.save_catalog(next.clone()).await else {
        panic!("the reopen was armed to fail");
    };
    assert!(
        failure.cause.contains("injected reopen failure"),
        "{}",
        failure.cause
    );
    assert_eq!(store.unavailable(), Some(failure.clone()));
    assert!(
        LocationStore::open(root.clone(), None, ActivityConfig::default())
            .await
            .is_err(),
        "no other owner can take the store in between"
    );
    // A reopen would succeed now, so these show that none was tried.
    assert_eq!(store.recover().await, Err(failure.clone()));
    assert_eq!(
        store.save_catalog(next.clone()).await,
        Outcome::Unavailable(failure)
    );
    assert!(store.forecasts().await.is_err());
    store.expire_retry().await;
    assert_eq!(
        store.recover().await,
        Ok(home),
        "the lost commit stays lost"
    );
    assert_eq!(store.unavailable(), None);
    assert_eq!(store.save_catalog(next.clone()).await, Outcome::Saved);
    assert_eq!(after_restart(store, &root).await, next);
}

#[tokio::test]
async fn a_reopen_never_recreates_a_missing_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    let (store, home) = open_at(&root).await;
    let aside = dir.path().join("aside.db");
    fs::rename(root.join("locations.db"), &aside).unwrap();
    let (next, _) = home.add(dublin(), home.revision).unwrap();
    faults::arm(&root, Fault::LostCommit);
    let Outcome::Unavailable(failure) = store.save_catalog(next).await else {
        panic!("the store file is gone");
    };
    assert!(failure.cause.contains("missing"), "{}", failure.cause);
    assert!(!root.join("locations.db").exists(), "nothing was created");
    fs::rename(&aside, root.join("locations.db")).unwrap();
    store.expire_retry().await;
    assert_eq!(store.recover().await, Ok(home));
}

#[tokio::test]
async fn a_store_that_fails_to_open_at_startup_opens_later_with_its_seed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("locations");
    // Something in the way of the store directory.
    fs::write(&root, b"not a directory").unwrap();
    let config = ActivityConfig {
        world_clocks: vec![super::super::config::WorldClockConfig {
            timezone: "Asia/Tokyo".into(),
            label: "Tokyo".into(),
        }],
        ..Default::default()
    };
    let (store, opened) = LocationStore::start(root.clone(), None, config)
        .await
        .unwrap();
    let failure = opened.unwrap_err();
    assert_eq!(store.unavailable(), Some(failure.clone()));
    fs::remove_file(&root).unwrap();
    assert_eq!(
        store.recover().await,
        Err(failure),
        "not before ten seconds"
    );
    store.expire_retry().await;
    let catalog = store.recover().await.unwrap();
    assert!(
        catalog
            .cities
            .iter()
            .any(|city| city.place.timezone == "Asia/Tokyo"),
        "seeded as decided at startup"
    );
    assert_eq!(store.unavailable(), None);
    assert_eq!(after_restart(store, &root).await, catalog);
}
