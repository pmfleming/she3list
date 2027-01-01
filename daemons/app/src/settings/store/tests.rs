use super::*;
use crate::persistence::testing::{Fault, Fixture};
use anyhow::Result;

async fn fixture() -> Fixture {
    Fixture::preferences(std::sync::Arc::new(tempfile::tempdir().unwrap())).await
}

fn category(name: &str) -> Change {
    Change::new(Some(Some(name.into())), None).unwrap()
}

async fn put(fixture: &Fixture, id: &str, change: Change) -> Result<(), WriteError> {
    put_change(&fixture.storage, &fixture.storage.ready()?, id, change).await
}

#[tokio::test]
async fn preferences_survive_a_restart() -> Result<()> {
    let fixture = fixture().await;
    let new_workspace = |yes| Change::new(None, Some(yes)).unwrap();
    let none = Change::new(Some(None), None)?;
    put(
        &fixture,
        "both",
        Change::new(Some(Some("media".into())), Some(true))?,
    )
    .await?;
    put(&fixture, "none", none).await?;
    put(&fixture, "never", new_workspace(true)).await?;
    put(&fixture, "twice", category("code")).await?;
    put(&fixture, "twice", new_workspace(true)).await?;
    put(&fixture, "twice", category("text")).await?;
    put(&fixture, "nothing", Change::default()).await?;
    let fixture = Fixture::preferences(fixture.close().await).await;
    let loaded = load(&fixture.storage).await?;
    let found = |id: &str| {
        let settings = loaded.for_application(id)?;
        let category = settings.category_name();
        Some((category, settings.workspace(), settings.new_workspace))
    };
    assert_eq!(found("both"), Some((Some("media"), Some(4), true)));
    assert_eq!(found("none"), Some((Some(""), None, false)));
    assert_eq!(found("never"), Some((None, None, true)));
    assert_eq!(found("twice"), Some((Some("text"), Some(5), true)));
    assert_eq!(found("nothing"), None);
    Ok(())
}

#[tokio::test]
async fn a_failed_preference_leaves_the_old_one() -> Result<()> {
    let fixture = fixture().await;
    put(&fixture, "app", category("media")).await?;
    fixture.faults.once(Fault::Write);
    let failed = put(&fixture, "app", category("text")).await;
    assert!(failed.unwrap_err().nothing_stored());
    let loaded = load(&fixture.storage).await?;
    let found = loaded.for_application("app").unwrap();
    assert_eq!(found.category_name(), Some("media"));
    Ok(())
}

/// The names are in the migration and in [`Category`].
#[tokio::test]
async fn the_database_takes_our_categories_and_no_others() -> Result<()> {
    let fixture = fixture().await;
    for known in Category::ALL {
        put(&fixture, known.name(), category(known.name())).await?;
    }
    let loaded = load(&fixture.storage).await?;
    for known in Category::ALL {
        let found = loaded.for_application(known.name()).unwrap();
        assert_eq!(found.category, Some(Some(known)));
    }
    for wrong in [
        "INSERT INTO app__preferences(id,category) VALUES ('app','games')",
        "INSERT INTO app__preferences(id,new_workspace) VALUES ('app',2)",
        "UPDATE app__preferences SET category='Code'",
    ] {
        let ready = fixture.storage.ready()?;
        let refused = fixture.storage.write(&ready, vec![sql!(wrong)]).await;
        assert!(
            matches!(refused, Err(WriteError::Constraint(_))),
            "{wrong}: {refused:?}"
        );
    }
    Ok(())
}
