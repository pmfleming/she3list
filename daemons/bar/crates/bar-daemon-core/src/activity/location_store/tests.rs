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
