//! Finite metadata-only checks. What is shown is only what the last of them found.
#[expect(
    clippy::disallowed_types,
    reason = "the catalogues of the vendors are JSON"
)]
mod catalogue;
pub(crate) mod inventory;
#[expect(clippy::disallowed_types, reason = "the vendors answer in JSON")]
mod source;
#[cfg(test)]
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_types,
    reason = "the vendors answer in JSON, and Nix writes the inventory as JSON"
)]
mod tests;
use crate::{
    config::Config,
    fs,
    job::{now, recent},
    vendor::discovery::{Http, Metadata},
};
use anyhow::{Context, Result, ensure};
use source::Source;
use std::{collections::BTreeSet, path::Path, time::Duration};
use update_api::{
    observations::CheckedRelease,
    software::{Applications, Installed, Inventory, Release},
};

const MAX_ENTRIES: usize = 512;
const MAX_REQUESTS: usize = 32;
const FRESH_SECONDS: u64 = 6 * 3600;
const RETRY_SECONDS: u64 = 3600;

struct Entry {
    source: Source,
    version: Option<String>,
    checked_at: Option<u64>,
    attempted_at: u64,
    error: Option<String>,
}
impl From<CheckedRelease> for Entry {
    fn from(stored: CheckedRelease) -> Self {
        Self {
            source: stored.source.into(),
            version: stored.version,
            checked_at: stored.checked_at,
            attempted_at: stored.attempted_at,
            error: stored.error,
        }
    }
}
impl Entry {
    fn stored(&self) -> CheckedRelease {
        CheckedRelease {
            source: self.source.clone().into(),
            version: self.version.clone(),
            checked_at: self.checked_at,
            attempted_at: self.attempted_at,
            error: self.error.clone(),
        }
    }
}
fn stamp(at: u64) -> bool {
    (1..253402300800).contains(&at)
}
fn load(directory: &Path) -> Result<Vec<Entry>> {
    let ledger = shelllist_update_store::public::Ledger::of(directory);
    let releases = shelllist_update_store::public::releases(&ledger)?;
    let entries = releases.into_iter().flatten().map(Entry::from);
    validate(entries.collect())
}
fn validate(entries: Vec<Entry>) -> Result<Vec<Entry>> {
    let mut sources = BTreeSet::new();
    ensure!(
        entries.len() <= MAX_ENTRIES
            && entries.iter().all(|entry| entry.source.validate()
                && sources.insert(&entry.source)
                && stamp(entry.attempted_at)
                && entry.checked_at.is_none_or(stamp)
                && entry.version.is_some() == entry.checked_at.is_some()
                && entry.version.as_deref().is_none_or(source::valid_version)
                && entry.error.as_ref().is_none_or(|error| error.len() <= 512)
                && (entry.version.is_some() || entry.error.is_some())),
        "Invalid release cache"
    );
    Ok(entries)
}
fn save(directory: &Path, entries: &[Entry]) -> Result<()> {
    let rows = entries.iter().map(|entry| {
        let stored = entry.stored();
        let key = serde_json::to_string(&stored.source)?;
        Ok((key, serde_json::to_string(&stored)?))
    });
    shelllist_update_store::Store::open(
        &directory.join(shelllist_update_store::FILE_NAME),
        true,
        true,
    )?
    .replace("releases", &rows.collect::<Result<Vec<_>>>()?)
}

pub(crate) fn report(config: &Config) -> Applications {
    let inventory = match inventory::read(&config.active_system) {
        Ok(inventory) => inventory,
        Err(error) => {
            return Applications::Unknown {
                why: format!("{error:#}"),
            };
        }
    };
    let checked = load(&config.state_directory);
    let at = now();
    let packages = inventory.packages.into_iter().map(|mut package| Installed {
        release: package
            .release_source
            .take()
            .map(|source| release(&source, &checked, at)),
        package: package.shown(),
    });
    Applications::Known(Inventory {
        active_system: inventory.active.to_string_lossy().into_owned(),
        observed_at: at,
        packages: packages.collect(),
        total: u32::try_from(inventory.total).unwrap_or(u32::MAX),
    })
}
fn release(source: &Source, checked: &Result<Vec<Entry>>, at: u64) -> Release {
    let entry = checked
        .as_ref()
        .ok()
        .and_then(|entries| entries.iter().find(|entry| entry.source == *source));
    let error = match checked {
        Ok(_) => entry.and_then(|entry| entry.error.clone()),
        Err(_) => Some("Release cache unavailable".into()),
    };
    let checked_at = entry.and_then(|entry| entry.checked_at);
    let fresh = checked_at.is_some_and(|checked| recent(checked, at, FRESH_SECONDS));
    Release {
        version: entry.and_then(|entry| entry.version.clone()),
        source: source.url(),
        checked_at,
        attempted_at: entry.map(|entry| entry.attempted_at),
        stale: error.is_some() || !fresh,
        error,
    }
}

/// The installed CLI supplies embedded paths/CA roots, never arbitrary endpoints.
pub async fn check(config: &Config) -> Result<i32> {
    let runner = config.runner();
    let client = Http::new(&config.vendor.ca_bundle, &runner)?;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    // Dropping an in-flight HTTP future cannot install anything or publish a
    // partial record. Already completed atomic observations remain usable.
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(300), check_with_metadata(config, &client, now())) => result.context("Application release check timed out")?,
        _ = term.recv() => Ok(143),
        _ = interrupt.recv() => Ok(130),
    }
}
async fn check_with_metadata(config: &Config, client: &impl Metadata, at: u64) -> Result<i32> {
    fs::private_directory(&config.state_directory)?;
    let Some(_held) = fs::lock(
        &config.state_directory.join("application-releases.lock"),
        true,
    )?
    else {
        return Ok(75);
    };
    let sources: BTreeSet<_> = inventory::read(&config.active_system)?
        .packages
        .into_iter()
        .filter_map(|package| package.release_source)
        .collect();
    // A broken cache may be replaced by fresh observations, never trusted as
    // release evidence. Removed/changed sources cannot supply another identity.
    let mut entries = load(&config.state_directory).unwrap_or_default();
    let previous_count = entries.len();
    entries.retain(|entry| sources.contains(&entry.source));
    if entries.len() != previous_count {
        save(&config.state_directory, &entries)?;
    }
    let mut due: Vec<_> = sources
        .into_iter()
        .filter_map(|source| {
            let entry = entries.iter().find(|entry| entry.source == source);
            let attempted = entry.map_or(0, |entry| entry.attempted_at);
            let interval = if entry.is_some_and(|entry| entry.error.is_some()) {
                RETRY_SECONDS
            } else {
                FRESH_SECONDS
            };
            (!recent(attempted, at, interval)).then_some((attempted, source))
        })
        .collect();
    // Oldest attempts first, then source identity, so the cap cannot starve
    // later packages. Identical system/home sources share one read.
    due.sort();
    let mut failed = false;
    for (_, source) in due.into_iter().take(MAX_REQUESTS) {
        let previous = entries.iter().position(|entry| entry.source == source);
        let mut entry = previous
            .map(|index| entries.remove(index))
            .unwrap_or(Entry {
                source,
                version: None,
                checked_at: None,
                attempted_at: at,
                error: None,
            });
        entry.refresh(client, at).await;
        failed |= entry.error.is_some();
        entries.push(entry);
        save(&config.state_directory, &entries)?;
    }
    Ok(i32::from(failed))
}
impl Entry {
    async fn refresh(&mut self, client: &impl Metadata, at: u64) {
        let request = async { self.source.parse(&client.get(&self.source.url()).await?) };
        let result = tokio::time::timeout(Duration::from_secs(10), request)
            .await
            .context("Release request timed out")
            .and_then(|result| result);
        self.attempted_at = at;
        self.error = match result {
            Ok(version) => {
                self.version = Some(version);
                self.checked_at = Some(at);
                None
            }
            Err(error) => {
                // Keep the last successful observation; bound UTF-8 diagnostics.
                eprintln!("Application release check {}: {error:#}", self.source.url());
                Some(format!("{error:#}").chars().take(120).collect())
            }
        };
    }
}
