use super::*;
use crate::persistence::testing::{Fault, Fixture};
use anyhow::Result;

async fn fixture() -> Fixture {
    Fixture::preferences(std::sync::Arc::new(tempfile::tempdir().unwrap())).await
}

#[tokio::test]
async fn preferences_survive_a_restart() -> Result<()> {
    let fixture = fixture().await;
    let (_, settings) = load(&fixture.storage).await?.prepare_patch(
        "editor.desktop".into(),
        Some(Some("media".into())),
        Some(true),
    )?;
    put_preference(
        &fixture.storage,
        fixture.storage.opening()?,
        "editor.desktop",
        &settings,
    )
    .await?;
    let fixture = Fixture::preferences(fixture.close().await).await;
    let loaded = load(&fixture.storage).await?;
    assert_eq!(loaded.for_application("editor.desktop"), Some(&settings));
    assert_eq!(settings.workspace_id.as_deref(), Some("4"));
    Ok(())
}

#[tokio::test]
async fn a_failed_preference_leaves_the_old_one() -> Result<()> {
    let fixture = fixture().await;
    let settings = |category: &str| ApplicationSettings {
        category: category.into(),
        category_set: true,
        ..Default::default()
    };
    put_preference(
        &fixture.storage,
        fixture.storage.opening()?,
        "app",
        &settings("media"),
    )
    .await?;
    fixture.faults.once(Fault::Write);
    let failed = put_preference(
        &fixture.storage,
        fixture.storage.opening()?,
        "app",
        &settings("text"),
    )
    .await;
    assert!(failed.unwrap_err().nothing_stored());
    let loaded = load(&fixture.storage).await?;
    assert_eq!(loaded.for_application("app"), Some(&settings("media")));
    Ok(())
}

#[tokio::test]
async fn an_unreadable_preference_is_no_reason_to_refuse_the_others() -> Result<()> {
    let fixture = fixture().await;
    fixture
        .put(
            "INSERT INTO app__preferences(id,payload) VALUES ('bad','not json'), \
             ('strange','{\"category\":\"no such\"}'), ('good','{\"category\":\"text\"}')",
        )
        .await;
    let loaded = load(&fixture.storage).await?;
    assert!(loaded.for_application("bad").is_none());
    assert!(loaded.for_application("strange").is_none());
    assert_eq!(loaded.for_application("good").unwrap().category, "text");
    // It stays where it is until the person sets another.
    put_preference(
        &fixture.storage,
        fixture.storage.opening()?,
        "bad",
        &ApplicationSettings::default(),
    )
    .await?;
    let loaded = load(&fixture.storage).await?;
    assert!(loaded.for_application("bad").is_some());
    Ok(())
}
