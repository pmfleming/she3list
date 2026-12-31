//! What the database remembers of the catalog and of the person's preferences.
//!
//! Preferences are the only thing here that cannot be found out again: a change is
//! acknowledged when it is on disk. The rest is written when somebody has time, only
//! where it differs from what is there, and can be written again at any moment.
use super::{Observations, Snapshot};
use crate::{
    persistence::{BATCH_BYTES, Storage, fingerprint},
    settings::{ApplicationSettings, SettingsStore},
};
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, HashMap};
use store::{ReadError, Row, Statement, WriteError, sql};

const MOST_RECORDS: usize = 8192;

/// Which catalog the database holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stored {
    pub revision: u64,
    pub observed_at: u64,
}

pub(crate) struct Loaded {
    pub settings: SettingsStore,
    pub stored: Option<Stored>,
    pub observations: Option<Observations>,
}

pub(crate) async fn load(storage: &Storage) -> Result<Loaded, ReadError> {
    let mut rows = storage
        .read(vec![
            sql!("SELECT id,payload FROM app__preferences"),
            sql!("SELECT revision,observed_at FROM app__catalog"),
            sql!("SELECT payload FROM app__worker_observation"),
        ])
        .await?
        .into_iter();
    let mut next = || rows.next().unwrap_or_default();
    let preferences: BTreeMap<_, _> = next().iter().filter_map(preference).collect();
    let stored = next().first().and_then(|row| {
        Some(Stored {
            revision: row.integer(0)?.cast_unsigned(),
            observed_at: row.integer(1)?.cast_unsigned(),
        })
    });
    let observations = next().first().and_then(|row| {
        serde_json::from_str(row.text(0)?)
            .inspect_err(|error| tracing::warn!(%error, "the last answer of the worker is lost"))
            .ok()
    });
    Ok(Loaded {
        settings: SettingsStore::from_entries(preferences),
        stored,
        observations,
    })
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

pub(crate) async fn put_preference(
    storage: &Storage,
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
    storage.write(vec![statement]).await.map(drop)
}

/// Wait until a write that nobody waited for has ended, because this one is behind it, and
/// have the next [`save`] compare every record.
pub(crate) async fn begin_again(storage: &Storage) -> Result<()> {
    storage
        .write(vec![sql!("DELETE FROM app__catalog")])
        .await?;
    Ok(())
}

/// Bring the stored catalog up to this one. Of several transactions the first says that
/// the catalog is incomplete and the last that it is complete, so whoever is stopped in
/// between only has to begin again.
pub(crate) async fn save(
    storage: &Storage,
    snapshot: &Snapshot,
    observations: &Observations,
) -> Result<()> {
    ensure!(
        snapshot.entries.len() <= MOST_RECORDS,
        "software catalog exceeds {MOST_RECORDS} records"
    );
    let mut found = storage
        .read(vec![
            sql!("SELECT revision FROM app__catalog"),
            sql!("SELECT revision FROM app__worker_observation"),
            sql!("SELECT id,revision FROM app__applications"),
        ])
        .await?
        .into_iter();
    let mut next = || found.next().unwrap_or_default();
    let revision = snapshot.revision.cast_signed();
    let only = |rows: Vec<Row>| rows.first().and_then(|row| row.integer(0));
    if only(next()) == Some(revision) {
        return Ok(());
    }
    let observed = only(next());
    let mut stored: HashMap<String, i64> = next()
        .iter()
        .filter_map(|row| Some((row.text(0)?.to_owned(), row.integer(1)?)))
        .collect();
    let mut batches = Batches::new(storage);
    for record in &snapshot.entries {
        let payload = serde_json::to_string(record)?;
        let print = fingerprint(&payload);
        if stored.remove(&record.id) != Some(print) {
            let bytes = payload.len();
            let statement = sql!(
                "INSERT INTO app__applications(id,revision,payload) VALUES (?1,?2,?3) \
                 ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, payload=excluded.payload",
                record.id.as_str(),
                print,
                payload,
            );
            batches.push(bytes, statement).await?;
        }
    }
    for id in stored.into_keys() {
        let statement = sql!("DELETE FROM app__applications WHERE id=?1", id);
        batches.push(0, statement).await?;
    }
    let payload = serde_json::to_string(observations)?;
    let print = fingerprint(&payload);
    if observed != Some(print) {
        let bytes = payload.len();
        let statement = sql!(
            "INSERT INTO app__worker_observation(id,revision,payload) VALUES (1,?1,?2) \
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, payload=excluded.payload",
            print,
            payload,
        );
        batches.push(bytes, statement).await?;
    }
    let complete = sql!(
        "INSERT INTO app__catalog(id,revision,observed_at) VALUES (1,?1,?2) \
         ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, observed_at=excluded.observed_at",
        revision,
        snapshot.observed_at.cast_signed(),
    );
    batches.finish(complete).await
}

#[cfg(test)]
mod tests;

/// Sends statements in transactions of about [`BATCH_BYTES`].
struct Batches<'a> {
    storage: &'a Storage,
    waiting: Vec<Statement>,
    bytes: usize,
    split: bool,
}

impl<'a> Batches<'a> {
    fn new(storage: &'a Storage) -> Self {
        Self {
            storage,
            waiting: Vec::new(),
            bytes: 0,
            split: false,
        }
    }

    async fn push(&mut self, bytes: usize, statement: Statement) -> Result<()> {
        if self.bytes + bytes > BATCH_BYTES && !self.waiting.is_empty() {
            if !self.split {
                self.waiting.push(sql!("DELETE FROM app__catalog"));
                self.split = true;
            }
            self.send().await?;
        }
        self.bytes += bytes;
        self.waiting.push(statement);
        Ok(())
    }

    async fn finish(mut self, last: Statement) -> Result<()> {
        self.waiting.push(last);
        self.send().await
    }

    async fn send(&mut self) -> Result<()> {
        self.bytes = 0;
        let statements = std::mem::take(&mut self.waiting);
        self.storage.write(statements).await?;
        Ok(())
    }
}
