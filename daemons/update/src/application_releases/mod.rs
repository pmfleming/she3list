//! Finite metadata-only checks. Status/UI reads only the bounded atomic cache.
mod catalogue;
mod inventory;
mod source;
#[cfg(test)]
mod tests;
use crate::{
    config::Config,
    fs,
    job::{now, recent},
    process::Runner,
    vendor::discovery::{Http, Metadata},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use source::Source;
use std::{collections::BTreeSet, path::Path, time::Duration};

const MAX_BYTES: u64 = 512 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_REQUESTS: usize = 32;
const FRESH_SECONDS: u64 = 6 * 3600;
const RETRY_SECONDS: u64 = 3600;
const FILE: &str = "application-releases.json";

#[derive(Deserialize, Serialize)]
struct Entry {
    source: Source,
    version: Option<String>,
    checked_at: Option<u64>,
    attempted_at: u64,
    error: Option<String>,
}
#[derive(Deserialize, Serialize)]
struct Cache {
    schema_version: u32,
    entries: Vec<Entry>,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            schema_version: 1,
            entries: Vec::new(),
        }
    }
}
fn stamp(at: u64) -> bool {
    (1..253402300800).contains(&at)
}
fn load(directory: &Path) -> Result<Cache> {
    let database = directory.join(shelllist_update_store::FILE_NAME);
    if fs::optional_metadata(&database)?.is_some() {
        let store = shelllist_update_store::Store::open(&database, false, true)?;
        if store.has_namespace("releases")? {
            let entries = store
                .observations("releases")?
                .into_iter()
                .map(|(key, payload)| -> Result<Entry> {
                    let entry: Entry = serde_json::from_str(&payload)?;
                    ensure!(
                        serde_json::to_string(&entry.source)? == key,
                        "Release identity mismatch"
                    );
                    Ok(entry)
                })
                .collect::<Result<Vec<_>>>()?;
            return validate(Cache {
                schema_version: 1,
                entries,
            });
        }
    }
    let path = directory.join(FILE);
    if fs::optional_metadata(&path)?.is_none() {
        return Ok(Cache::default());
    }
    let bytes = fs::read_bounded(&path, MAX_BYTES, "Release cache exceeds size limit")?;
    let cache: Cache = serde_json::from_slice(&bytes)?;
    validate(cache)
}
fn validate(cache: Cache) -> Result<Cache> {
    ensure!(
        serde_json::to_vec(&cache)?.len() as u64 <= MAX_BYTES,
        "Release cache exceeds size limit"
    );
    let mut sources = BTreeSet::new();
    ensure!(
        cache.schema_version == 1
            && cache.entries.len() <= MAX_ENTRIES
            && cache.entries.iter().all(|entry| entry.source.validate()
                && sources.insert(&entry.source)
                && stamp(entry.attempted_at)
                && entry.checked_at.is_none_or(stamp)
                && entry.version.is_some() == entry.checked_at.is_some()
                && entry.version.as_deref().is_none_or(source::valid_version)
                && entry.error.as_ref().is_none_or(|error| error.len() <= 512)
                && (entry.version.is_some() || entry.error.is_some())),
        "Invalid release cache"
    );
    Ok(cache)
}
fn save(directory: &Path, cache: &Cache) -> Result<()> {
    let bytes = serde_json::to_vec(cache)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Release cache exceeds size limit"
    );
    let entries = cache
        .entries
        .iter()
        .map(|entry| {
            Ok((
                serde_json::to_string(&entry.source)?,
                serde_json::to_string(entry)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    shelllist_update_store::Store::open(
        &directory.join(shelllist_update_store::FILE_NAME),
        true,
        true,
    )?
    .replace("releases", &entries)?;
    fs::atomic_write(&directory.join(FILE), &bytes, 0o644)
}

/// Export the authoritative namespace, including validated legacy data before import.
pub(crate) fn export(directory: &Path, destination: &Path) -> Result<()> {
    fs::write_json(&destination.join(FILE), &load(directory)?, 0o644)
}

pub(crate) fn report(config: &Config) -> Value {
    let inventory = match inventory::read(&config.active_system) {
        Ok(inventory) => inventory,
        Err(error) => {
            return json!({"available":false,
            "active_system":null,"observed_at":null,"packages":[],"total":0,"error":format!("{error:#}")});
        }
    };
    let cache = load(&config.state_directory);
    let at = now();
    let packages: Vec<_> = inventory.packages.into_iter().map(|mut package| {
        let release = package.release_source.take().map(|source| {
                let entry = cache
                    .as_ref()
                    .ok()
                    .and_then(|cache| cache.entries.iter().find(|entry| entry.source == source));
                let error = cache
                    .as_ref()
                    .err()
                    .map(|_| "Release cache unavailable")
                    .or_else(|| entry.and_then(|entry| entry.error.as_deref()));
                json!({"version":entry.and_then(|entry| entry.version.as_ref()), "source":source.url(),
                    "checked_at":entry.and_then(|entry| entry.checked_at),
                    "attempted_at":entry.map(|entry| entry.attempted_at),
                    "stale":error.is_some() || !entry.and_then(|entry| entry.checked_at).is_some_and(|checked| recent(checked, at, FRESH_SECONDS)),
                    "error":error})
        });
        let mut value = json!(package);
        value["release"] = release.unwrap_or(Value::Null);
        value
    }).collect();
    json!({"available":true,"active_system":inventory.active,"observed_at":at,
        "packages":packages,"total":inventory.total,"error":null})
}

/// The installed CLI supplies embedded paths/CA roots, never arbitrary endpoints.
pub async fn check(config: &Config) -> Result<i32> {
    let runner = Runner::new(config.runtime_path.as_str());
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
    let mut cache = load(&config.state_directory).unwrap_or_default();
    let previous_count = cache.entries.len();
    cache
        .entries
        .retain(|entry| sources.contains(&entry.source));
    if cache.entries.len() != previous_count {
        save(&config.state_directory, &cache)?;
    }
    let mut due: Vec<_> = sources
        .into_iter()
        .filter_map(|source| {
            let entry = cache.entries.iter().find(|entry| entry.source == source);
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
        let previous = cache
            .entries
            .iter()
            .position(|entry| entry.source == source);
        let mut entry = previous
            .map(|index| cache.entries.remove(index))
            .unwrap_or(Entry {
                source,
                version: None,
                checked_at: None,
                attempted_at: at,
                error: None,
            });
        entry.refresh(client, at).await;
        failed |= entry.error.is_some();
        cache.entries.push(entry);
        save(&config.state_directory, &cache)?;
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
