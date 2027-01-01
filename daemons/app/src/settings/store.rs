//! The person's preferences in the database: the only thing about the applications that
//! nobody can find out again. A change is acknowledged when it is on disk.
use super::{ApplicationSettings, Category, Change, SettingsStore};
use crate::persistence::Storage;
use store::{ReadError, Ready, Row, WriteError, sql};

pub(crate) async fn load(storage: &Storage) -> Result<SettingsStore, ReadError> {
    let rows = storage
        .read(vec![sql!(
            "SELECT id,category,new_workspace FROM app__preferences"
        )])
        .await?;
    let preferences = rows.iter().flatten().filter_map(preference).collect();
    Ok(SettingsStore::from_entries(preferences))
}

/// The database refuses a category that is none of ours. If there is one all the same, it
/// is no reason to refuse all the others.
fn preference(row: &Row) -> Option<(String, ApplicationSettings)> {
    let id = row.text(0)?;
    let category = row.text(1);
    let known = category.map(Category::from_name);
    if category.is_some_and(|name| !name.is_empty()) && known == Some(None) {
        tracing::error!(id, category, "a stored preference cannot be read");
        return None;
    }
    let settings = ApplicationSettings {
        category: known,
        new_workspace: row.integer(2) == Some(1),
    };
    Some((id.to_owned(), settings))
}

/// Each field is stored by itself: what the database has in the other one stays.
pub(crate) async fn put_change(
    storage: &Storage,
    ready: &Ready,
    id: &str,
    change: Change,
) -> Result<(), WriteError> {
    let category = change.category.map(|category| {
        sql!(
            "INSERT INTO app__preferences(id,category) VALUES (?1,?2) \
             ON CONFLICT(id) DO UPDATE SET category=excluded.category",
            id,
            category.map_or("", Category::name),
        )
    });
    let new_workspace = change.new_workspace.map(|new_workspace| {
        sql!(
            "INSERT INTO app__preferences(id,new_workspace) VALUES (?1,?2) \
             ON CONFLICT(id) DO UPDATE SET new_workspace=excluded.new_workspace",
            id,
            i64::from(new_workspace),
        )
    });
    let statements: Vec<_> = category.into_iter().chain(new_workspace).collect();
    if statements.is_empty() {
        return Ok(());
    }
    storage.write(ready, statements).await.map(drop)
}

#[cfg(test)]
mod tests;
