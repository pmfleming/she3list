use super::*;
use crate::{
    persistence::testing::{Fault, Fixture},
    software::Record,
};

fn catalog(revision: u64, records: impl Iterator<Item = Record>) -> Snapshot {
    Snapshot {
        revision,
        observed_at: 1000 + revision,
        inventory_available: true,
        inventory_total: 0,
        inventory_included: 0,
        error: None,
        entries: records.collect(),
    }
}

/// About 700 bytes as JSON, like a real one with its installation.
fn record(index: usize, name: &str) -> Record {
    Record {
        id: format!("app-{index:05}.desktop"),
        name: format!("{name} {index} {}", "x".repeat(600)),
        icon: "app".into(),
        kind: "desktop-application".into(),
        category: "code".into(),
        installations: Vec::new(),
    }
}

async fn stored(fixture: &Fixture) -> (i64, Option<Stored>) {
    let count = fixture.sql("SELECT COUNT(*) FROM app__applications").await;
    let loaded = load(&fixture.storage).await.unwrap();
    (count[0].integer(0).unwrap(), loaded.stored)
}

fn mark(snapshot: &Snapshot) -> Option<Stored> {
    Some(Stored {
        revision: snapshot.revision,
        observed_at: snapshot.observed_at,
    })
}

#[tokio::test]
async fn preferences_and_observations_survive_a_restart() -> Result<()> {
    let fixture = Fixture::new().await;
    let loaded = load(&fixture.storage).await?;
    assert!(loaded.stored.is_none() && loaded.observations.is_none());
    let (_, settings) = loaded.settings.prepare_patch(
        "editor.desktop".into(),
        Some(Some("media".into())),
        Some(true),
    )?;
    put_preference(&fixture.storage, "editor.desktop", &settings).await?;
    let observations: Observations = serde_json::from_value(serde_json::json!({
        "schema_version": 1, "tools": [],
        "applications": {"available": true, "total": 1, "error": null,
            "packages": [{"scope": "system", "name": "editor", "version": "1.2"}]}
    }))?;
    let snapshot = catalog(1, [record(1, "Editor")].into_iter());
    save(&fixture.storage, &snapshot, &observations).await?;
    let fixture = Fixture::again(fixture.close().await).await;
    let loaded = load(&fixture.storage).await?;
    assert_eq!(
        loaded.settings.for_application("editor.desktop"),
        Some(&settings)
    );
    assert_eq!(settings.workspace_id.as_deref(), Some("4"));
    assert_eq!(loaded.stored, mark(&snapshot));
    let packages = loaded.observations.unwrap().applications.packages;
    assert_eq!(packages[0].version.as_deref(), Some("1.2"));
    Ok(())
}

#[tokio::test]
async fn a_failed_preference_leaves_the_old_one() -> Result<()> {
    let fixture = Fixture::new().await;
    let settings = |category: &str| ApplicationSettings {
        category: category.into(),
        category_set: true,
        ..Default::default()
    };
    put_preference(&fixture.storage, "app", &settings("media")).await?;
    fixture.faults.once(Fault::Write);
    let failed = put_preference(&fixture.storage, "app", &settings("text")).await;
    assert!(failed.unwrap_err().nothing_stored());
    let loaded = load(&fixture.storage).await?.settings;
    assert_eq!(loaded.for_application("app"), Some(&settings("media")));
    Ok(())
}

#[tokio::test]
async fn an_unreadable_preference_is_no_reason_to_refuse_the_others() -> Result<()> {
    let fixture = Fixture::new().await;
    fixture
        .put(
            "INSERT INTO app__preferences(id,payload) VALUES ('bad','not json'), \
             ('strange','{\"category\":\"no such\"}'), ('good','{\"category\":\"text\"}')",
        )
        .await;
    let loaded = load(&fixture.storage).await?.settings;
    assert!(loaded.for_application("bad").is_none());
    assert!(loaded.for_application("strange").is_none());
    assert_eq!(loaded.for_application("good").unwrap().category, "text");
    // It stays where it is until the person sets another.
    put_preference(&fixture.storage, "bad", &ApplicationSettings::default()).await?;
    let loaded = load(&fixture.storage).await?.settings;
    assert!(loaded.for_application("bad").is_some());
    Ok(())
}

#[tokio::test]
async fn a_catalog_above_one_megabyte_is_stored_in_parts_and_then_only_what_changed() -> Result<()>
{
    let fixture = Fixture::new().await;
    let nothing = Observations::default();
    let committed = || fixture.counts().committed;
    // 4000 records are 2.7 MB, so this takes two transactions.
    let first = catalog(1, (0..4000).map(|index| record(index, "First")));
    save(&fixture.storage, &first, &nothing).await?;
    assert_eq!(stored(&fixture).await, (4000, mark(&first)));
    assert_eq!(committed(), 2);
    // The same again needs no write at all.
    save(&fixture.storage, &first, &nothing).await?;
    assert_eq!(committed(), 2);
    // One changed, one gone, one new: one small transaction.
    let changed = (1..4001).map(|index| record(index, if index == 7 { "New" } else { "First" }));
    let second = catalog(2, changed);
    save(&fixture.storage, &second, &nothing).await?;
    assert_eq!(stored(&fixture).await, (4000, mark(&second)));
    assert_eq!(committed(), 3);
    let row = fixture
        .sql("SELECT payload FROM app__applications WHERE id='app-00007.desktop'")
        .await;
    let read: Record = serde_json::from_str(row[0].text(0).unwrap())?;
    assert_eq!(read, second.entries[6]);
    let gone = fixture
        .sql("SELECT 1 FROM app__applications WHERE id='app-00000.desktop'")
        .await;
    assert!(gone.is_empty());
    let empty = catalog(3, std::iter::empty());
    save(&fixture.storage, &empty, &nothing).await?;
    assert_eq!(stored(&fixture).await, (0, mark(&empty)));
    let many = catalog(4, (0..=MOST_RECORDS).map(|index| record(index, "")));
    assert!(save(&fixture.storage, &many, &nothing).await.is_err());
    assert_eq!(stored(&fixture).await, (0, mark(&empty)));
    Ok(())
}

/// Between two of its transactions a catalog is marked as incomplete, and the next
/// attempt brings the rest.
#[tokio::test]
async fn a_catalog_that_was_stored_half_is_completed() -> Result<()> {
    let nothing = Observations::default();
    for fault in [Fault::Write, Fault::CommitUnheard, Fault::CommitLost] {
        let fixture = Fixture::new().await;
        let old = catalog(1, (0..10).map(|index| record(index, "Old")));
        save(&fixture.storage, &old, &nothing).await?;
        let new = catalog(2, (0..4000).map(|index| record(index, "New")));
        // Whoever stops it, a fault or the end of the process.
        let batches = async {
            let saving = save(&fixture.storage, &new, &nothing);
            tokio::pin!(saving);
            loop {
                tokio::select! {
                    biased;
                    result = &mut saving => return result,
                    () = tokio::time::sleep(std::time::Duration::from_millis(1)) => {
                        if fixture.counts().committed == 2 {
                            fixture.faults.once(fault);
                            return saving.await;
                        }
                    }
                }
            }
        };
        let first = batches.await;
        fixture.ready().await;
        fixture.faults.clear();
        if first.is_err() {
            assert_ne!(stored(&fixture).await.1, mark(&old), "{fault:?}");
        }
        save(&fixture.storage, &new, &nothing).await?;
        assert_eq!(stored(&fixture).await, (4000, mark(&new)), "{fault:?}");
        let old_ones = fixture
            .sql("SELECT COUNT(*) FROM app__applications WHERE payload LIKE '%Old%'")
            .await;
        assert_eq!(old_ones[0].integer(0), Some(0));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "measures, see docs/move-to-the-project-store.md"]
async fn measure_the_largest_catalog() -> Result<()> {
    let fixture = Fixture::new().await;
    let long = "A description as long as an ordinary one is. ".repeat(6);
    fn records(name: &str) -> impl Iterator<Item = Record> {
        (0..MOST_RECORDS).map(move |index| record(index, name))
    }
    // What `update-worker` may say at most.
    let worker = Observations {
        tools: vec![serde_json::json!({"tool": "x".repeat((2 << 20) - 200)})],
        ..Default::default()
    };
    save(&fixture.storage, &catalog(1, records(&long)), &worker).await?;
    fixture
        .storage
        .print_times("8192 programs and a full observation, all new");
    save(&fixture.storage, &catalog(2, records("Changed")), &worker).await?;
    fixture.storage.print_times("8192 programs, all changed");
    let rows = "SELECT sum(length(payload)),max(length(payload)) FROM app__applications";
    println!(
        "bytes of all programs, and of the largest: {:?}",
        fixture.sql(rows).await
    );
    Ok(())
}
