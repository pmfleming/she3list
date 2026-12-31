//! The person's preferences in the database: the only thing about the applications that
//! nobody can find out again. A change is acknowledged when it is on disk.
use super::{ApplicationSettings, SettingsStore};
use crate::persistence::Storage;
use store::{ReadError, Row, WriteError, sql};

pub(crate) async fn load(storage: &Storage) -> Result<SettingsStore, ReadError> {
    let rows = storage
        .read(vec![sql!("SELECT id,payload FROM app__preferences")])
        .await?;
    let preferences = rows.iter().flatten().filter_map(preference).collect();
    Ok(SettingsStore::from_entries(preferences))
}

/// A preference that this version cannot read stays where it is until the person sets
/// another one. It is no reason to refuse all of them.
fn preference(row: &Row) -> Option<(String, ApplicationSettings)> {
    let id = row.text(0)?;
    let read = serde_json::from_str::<ApplicationSettings>(row.text(1)?);
    match read {
        Ok(settings)
            if settings.category.is_empty()
                || crate::settings::workspace_for_category(&settings.category).is_some() =>
        {
            Some((id.to_owned(), settings))
        }
        other => {
            let error = other.err().map(|error| error.to_string());
            tracing::error!(id, ?error, "a stored preference cannot be read");
            None
        }
    }
}

/// `opening` is the one that the other fields of `settings` were read from.
pub(crate) async fn put_preference(
    storage: &Storage,
    opening: u64,
    id: &str,
    settings: &ApplicationSettings,
) -> Result<(), WriteError> {
    let payload =
        serde_json::to_string(settings).map_err(|error| WriteError::Failed(error.to_string()))?;
    let statement = sql!(
        "INSERT INTO app__preferences(id,payload) VALUES (?1,?2) \
         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        id,
        payload,
    );
    storage.write(opening, vec![statement]).await.map(drop)
}

#[cfg(test)]
mod tests;
