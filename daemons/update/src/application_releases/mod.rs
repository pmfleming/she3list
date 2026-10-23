//! Finite metadata-only checks. Status/UI reads only the bounded atomic cache.
mod catalogue;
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
pub(crate) use source::Source;
use std::{collections::BTreeSet, io::Read, path::Path, time::Duration};

const MAX_BYTES: u64 = 512 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_REQUESTS: usize = 32;
const FRESH_SECONDS: u64 = 6 * 3600;
const RETRY_SECONDS: u64 = 3600;
const FILE: &str = "application-releases.json";

#[derive(Clone, Deserialize, Serialize)]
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
    let path = directory.join(FILE);
    if fs::optional_metadata(&path)?.is_none() {
        return Ok(Cache::default());
    }
    let mut bytes = Vec::new();
    fs::open_regular(&path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Release cache exceeds size limit"
    );
    let cache: Cache = serde_json::from_slice(&bytes)?;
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
    fs::atomic_write(&directory.join(FILE), &bytes, 0o644)
}

pub(crate) fn decorate(config: &Config, inventory: &mut Value) {
    if inventory["available"] != true {
        return;
    }
    let cache = load(&config.state_directory);
    let at = now();
    for package in inventory["packages"].as_array_mut().into_iter().flatten() {
        let source = package
            .as_object_mut()
            .and_then(|p| p.remove("release_source"))
            .and_then(|value| serde_json::from_value::<Source>(value).ok());
        package["release"] = match source {
            None => Value::Null,
            Some(source) => {
                let entry = cache
                    .as_ref()
                    .ok()
                    .and_then(|cache| cache.entries.iter().find(|entry| entry.source == source));
                let error = cache
                    .as_ref()
                    .err()
                    .map(|_| "Release cache unavailable".to_string())
                    .or_else(|| entry.and_then(|entry| entry.error.clone()));
                json!({"version":entry.and_then(|entry| entry.version.as_ref()), "source":source.url(),
                    "checked_at":entry.and_then(|entry| entry.checked_at),
                    "attempted_at":entry.map(|entry| entry.attempted_at),
                    "stale":error.is_some() || !entry.and_then(|entry| entry.checked_at).is_some_and(|checked| recent(checked, at, FRESH_SECONDS)),
                    "error":error})
            }
        };
    }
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
    let inventory = crate::status::applications::read(&config.active_system)?;
    let sources: BTreeSet<Source> = inventory["packages"]
        .as_array()
        .context("Missing packages")?
        .iter()
        .filter_map(|p| p.get("release_source"))
        .map(|value| serde_json::from_value(value.clone()))
        .collect::<std::result::Result<_, _>>()?;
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
        .iter()
        .filter(|source| {
            cache
                .entries
                .iter()
                .find(|entry| &entry.source == *source)
                .is_none_or(|entry| {
                    !recent(
                        entry.attempted_at,
                        at,
                        if entry.error.is_some() {
                            RETRY_SECONDS
                        } else {
                            FRESH_SECONDS
                        },
                    )
                })
        })
        .cloned()
        .collect();
    // Oldest attempts first, including unqueried identities, so the request cap
    // cannot starve later packages. Identical system/home sources share one read.
    due.sort_by_key(|source| {
        cache
            .entries
            .iter()
            .find(|entry| &entry.source == source)
            .map_or(0, |entry| entry.attempted_at)
    });
    let mut failed = false;
    for source in due.into_iter().take(MAX_REQUESTS) {
        let result = async {
            let bytes = client.get(&source.url()).await?;
            source.parse(&bytes)
        };
        let result = tokio::time::timeout(Duration::from_secs(10), result)
            .await
            .context("Release request timed out")
            .and_then(|result| result);
        let previous = cache
            .entries
            .iter()
            .find(|entry| entry.source == source)
            .cloned();
        let mut entry = previous.unwrap_or(Entry {
            source: source.clone(),
            version: None,
            checked_at: None,
            attempted_at: at,
            error: None,
        });
        entry.attempted_at = at;
        match result {
            Ok(version) => {
                entry.version = Some(version);
                entry.checked_at = Some(at);
                entry.error = None;
            }
            Err(error) => {
                failed = true;
                // Bounded UTF-8 diagnostics; full transport details stay in the journal.
                eprintln!("Application release check {}: {error:#}", source.url());
                entry.error = Some(format!("{error:#}").chars().take(120).collect());
            }
        }
        cache.entries.retain(|entry| entry.source != source);
        cache.entries.push(entry);
        save(&config.state_directory, &cache)?;
    }
    Ok(i32::from(failed))
}
