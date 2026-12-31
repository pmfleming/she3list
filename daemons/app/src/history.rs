//! The resource history in the daemon's database. Only unfinished buckets live in
//! memory. The service holds the history's lock for as long as anything is written, so
//! writes, queries and the final save follow each other.
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use store::{ReadError, WriteError};

use crate::{
    metrics::{available_label, merge_label, rounded},
    model::{ResourceHistoryPoint, ResourceUsage},
    persistence::{self, Storage},
};

mod aggregate;
mod cursor;
mod payload;
mod storage;
pub mod summary;
use aggregate::PendingPoint;

const BUCKET_MILLISECONDS: u64 = 15_000;
const RETENTION_MILLISECONDS: u64 = 24 * 60 * 60 * 1000;
const ENERGY_BUCKET_MILLISECONDS: u64 = 60_000;
const ENERGY_RETENTION_MILLISECONDS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Buckets in one transaction. A point takes 1 to 4 KB, so this is 2 MB at most, which
/// leaves most of the store's 4 s to a slow disk. An ordinary pass has a few hundred.
const BATCH_BUCKETS: usize = 512;

#[derive(Debug, Clone, Default)]
struct EnergyHistoryPoint {
    timestamp_ms: u64,
    energy_mwh: f64,
    energy_source: String,
    energy_confidence: String,
}

#[derive(Debug, Clone, Default)]
struct PendingEnergy {
    timestamp_ms: u64,
    energy_mwh: f64,
    energy_source: String,
    energy_confidence: String,
}

#[derive(Debug, Clone)]
pub struct EnergyTotal {
    pub target_id: String,
    pub energy_mwh: f64,
    pub energy_source: String,
    pub energy_confidence: String,
}

#[derive(Debug)]
pub struct HistoryPage {
    pub points: Vec<ResourceHistoryPoint>,
    pub summary: summary::HistorySummary,
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

#[derive(Debug)]
pub(crate) struct InvalidHistoryQuery(String);
impl std::fmt::Display for InvalidHistoryQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InvalidHistoryQuery {}
fn invalid(message: impl ToString) -> anyhow::Error {
    InvalidHistoryQuery(message.to_string()).into()
}

fn unavailable_for_reading(error: ReadError) -> anyhow::Error {
    let reason = match error {
        ReadError::Unavailable(error) => persistence::reason(&error),
        other => other.to_string(),
    };
    anyhow::anyhow!("resource history unavailable: {reason}")
}

#[derive(Default)]
struct PendingBuckets {
    resources: HashMap<String, PendingPoint>,
    energy: HashMap<String, PendingEnergy>,
}

/// A finished bucket of one application.
#[derive(Debug, Clone)]
enum Bucket {
    Resources(String, Box<ResourceHistoryPoint>),
    Energy(String, EnergyHistoryPoint),
}

/// The service's resource history. Without its database sampling continues without
/// recording, and every reader receives the reason instead of an empty history.
pub struct History {
    storage: Arc<Storage>,
    pending: PendingBuckets,
    /// Finished and not stored yet, oldest first. Empty unless a write failed.
    finished: VecDeque<Bucket>,
    sending: Option<Sending>,
}

/// The transaction that is on its way, kept until it is known to be stored.
struct Sending {
    buckets: Vec<Bucket>,
    plan: storage::Plan,
    /// What the plan was made from, see [`Storage::generation`].
    generation: u64,
}

impl History {
    pub(crate) fn new(storage: Arc<Storage>) -> Self {
        Self {
            storage,
            pending: PendingBuckets::default(),
            finished: VecDeque::new(),
            sending: None,
        }
    }

    /// Take in a sampling pass and store the buckets it completes. Without the database
    /// the pass is not recorded: the history has a gap there.
    ///
    /// Nothing is lost or counted twice if this fails or is dropped half-way: what was
    /// completed is stored first the next time.
    pub async fn record_batch<'a>(
        &mut self,
        timestamp_ms: u64,
        duration_seconds: f64,
        samples: impl IntoIterator<Item = (&'a str, &'a ResourceUsage)>,
    ) -> anyhow::Result<()> {
        if self.storage.ready().is_err() || !duration_seconds.is_finite() || duration_seconds <= 0.0
        {
            return Ok(());
        }
        storage::timestamp(timestamp_ms)?;
        // While old buckets cannot be stored, no new ones pile up behind them.
        self.save().await?;
        self.pending.flush_expired(timestamp_ms, &mut self.finished);
        let duration_ms = (duration_seconds * 1000.0).round().max(1.0) as u64;
        for (id, usage) in samples {
            self.pending
                .record(id, timestamp_ms, duration_ms, usage, &mut self.finished);
        }
        self.save().await
    }

    #[cfg(test)]
    pub async fn record(
        &mut self,
        id: &str,
        timestamp_ms: u64,
        duration_seconds: f64,
        usage: &ResourceUsage,
    ) -> anyhow::Result<()> {
        self.record_batch(timestamp_ms, duration_seconds, [(id, usage)])
            .await
    }

    /// Store the finished buckets, a transaction for every [`BATCH_BUCKETS`].
    ///
    /// A plan says what the rows are, not what to add, so it can be sent twice. But it has
    /// in it what was stored when it was made: for another database another one is made.
    async fn save(&mut self) -> anyhow::Result<()> {
        loop {
            let generation = self.storage.generation();
            let Some(sending) = &mut self.sending else {
                if self.finished.is_empty() {
                    return Ok(());
                }
                let count = self.finished.len().min(BATCH_BUCKETS);
                let batch = &self.finished.make_contiguous()[..count];
                let plan = storage::plan(&self.storage, batch).await?;
                self.sending = Some(Sending {
                    buckets: self.finished.drain(..count).collect(),
                    plan,
                    generation,
                });
                continue;
            };
            if sending.generation != generation {
                if storage::is_stored(&self.storage, &sending.plan).await? {
                    self.sending = None;
                } else {
                    sending.plan = storage::plan(&self.storage, &sending.buckets).await?;
                    sending.generation = generation;
                }
                continue;
            }
            let result = self.storage.write(sending.plan.statements.clone()).await;
            if let Err(error) = result {
                if refused(&error) {
                    tracing::error!(%error, "a part of the resource history is lost");
                    self.sending = None;
                }
                anyhow::bail!("resource history unavailable: {error}");
            }
            self.sending = None;
        }
    }

    /// Finalize the buckets of idle applications, or all of them.
    async fn flush_expired(&mut self, timestamp_ms: u64) -> anyhow::Result<()> {
        self.pending.flush_expired(timestamp_ms, &mut self.finished);
        self.save().await
    }

    /// Periodic maintenance. The final save also stores buckets that are not full.
    pub async fn flush(&mut self, final_save: bool) -> anyhow::Result<()> {
        if self.storage.ready().is_err() {
            return Ok(());
        }
        self.flush_expired(if final_save {
            u64::MAX
        } else {
            now_milliseconds()
        })
        .await
    }

    pub async fn query_window(
        &mut self,
        target_id: &str,
        since_ms: Option<u64>,
        until_ms: Option<u64>,
        cursor: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<HistoryPage> {
        self.available()?;
        if since_ms
            .zip(until_ms)
            .is_some_and(|(start, end)| start > end)
        {
            return Err(invalid("history window start exceeds its end"));
        }
        for value in [since_ms, until_ms].into_iter().flatten() {
            storage::timestamp(value).map_err(invalid)?;
        }
        let now = now_milliseconds();
        self.flush_expired(now).await?;
        let window = storage::Window {
            id: target_id,
            since: since_ms,
            until: until_ms,
            cursor,
            limit: limit.clamp(1, 10_000),
            now,
        };
        storage::query_window(&self.storage, window).await
    }

    pub async fn energy_totals(
        &mut self,
        since_ms: u64,
        until_ms: u64,
    ) -> anyhow::Result<Vec<EnergyTotal>> {
        self.available()?;
        storage::timestamp(since_ms).map_err(invalid)?;
        storage::timestamp(until_ms).map_err(invalid)?;
        self.flush_expired(until_ms).await?;
        let now = now_milliseconds();
        let mut totals = storage::energy_totals(&self.storage, since_ms, until_ms, now).await?;
        for (id, point) in &self.pending.energy {
            if point
                .timestamp_ms
                .saturating_add(ENERGY_BUCKET_MILLISECONDS)
                >= since_ms
                && point.timestamp_ms <= until_ms
            {
                totals.entry(id.clone()).or_default().add(
                    point.energy_mwh,
                    &point.energy_source,
                    &point.energy_confidence,
                );
            }
        }
        Ok(totals
            .into_iter()
            .filter_map(|(target_id, total)| {
                (total.energy_mwh > 0.0).then(|| EnergyTotal {
                    target_id,
                    energy_mwh: rounded(total.energy_mwh, 4),
                    energy_source: available_label(total.energy_source),
                    energy_confidence: available_label(total.energy_confidence),
                })
            })
            .collect())
    }

    fn available(&self) -> anyhow::Result<()> {
        self.storage
            .ready()
            .map(drop)
            .map_err(|error| unavailable_for_reading(error.into()))
    }

    #[cfg(test)]
    async fn insert_points(
        &mut self,
        id: String,
        points: impl IntoIterator<Item = ResourceHistoryPoint>,
    ) -> anyhow::Result<()> {
        self.finished.extend(
            points
                .into_iter()
                .map(|point| Bucket::Resources(id.clone(), Box::new(point))),
        );
        self.save().await
    }
}

/// Whether the store will never take this write, however often it is sent.
fn refused(error: &WriteError) -> bool {
    matches!(
        error,
        WriteError::TooLarge
            | WriteError::TableFull { .. }
            | WriteError::NotAllowed(_)
            | WriteError::Constraint(_)
    )
}

impl PendingBuckets {
    fn flush_expired(&mut self, now: u64, finished: &mut VecDeque<Bucket>) {
        for (id, pending) in self
            .resources
            .extract_if(|_, p| p.timestamp_ms.saturating_add(BUCKET_MILLISECONDS) <= now)
        {
            if let Some(point) = pending.finish() {
                finished.push_back(Bucket::Resources(id, Box::new(point)));
            }
        }
        for (id, pending) in self
            .energy
            .extract_if(|_, p| p.timestamp_ms.saturating_add(ENERGY_BUCKET_MILLISECONDS) <= now)
        {
            finished.push_back(Bucket::Energy(id, pending.finish()));
        }
    }

    fn record(
        &mut self,
        id: &str,
        timestamp_ms: u64,
        duration_ms: u64,
        usage: &ResourceUsage,
        finished: &mut VecDeque<Bucket>,
    ) {
        let energy_start = timestamp_ms - timestamp_ms % ENERGY_BUCKET_MILLISECONDS;
        if self
            .energy
            .get(id)
            .is_some_and(|p| p.timestamp_ms != energy_start)
            && let Some(pending) = self.energy.remove(id)
        {
            finished.push_back(Bucket::Energy(id.to_owned(), pending.finish()));
        }
        let energy = self.energy.entry(id.to_owned()).or_default();
        energy.timestamp_ms = energy_start;
        energy.add(
            usage.energy.energy_mwh,
            &usage.energy.energy_source,
            &usage.energy.energy_confidence,
        );
        let sample_start = timestamp_ms.saturating_sub(duration_ms);
        let mut start = sample_start.max(timestamp_ms.saturating_sub(RETENTION_MILLISECONDS));
        while start < timestamp_ms {
            let bucket_start = start - start % BUCKET_MILLISECONDS;
            let end = timestamp_ms.min(bucket_start.saturating_add(BUCKET_MILLISECONDS));
            // A discontinuous sample starts a new bucket.
            self.finish_resource(id, finished, |p| {
                p.timestamp_ms != bucket_start || p.end_ms != start
            });
            let pending = self.resources.entry(id.to_owned()).or_default();
            pending.timestamp_ms = bucket_start;
            pending.add(usage, start - sample_start..end - sample_start, duration_ms);
            pending.end_ms = end;
            start = end;
        }
        // Commit this target's bucket when it ends exactly at the sample.
        // Other expired targets were drained once at the start of the batch.
        self.finish_resource(id, finished, |p| {
            p.timestamp_ms.saturating_add(BUCKET_MILLISECONDS) <= timestamp_ms
        });
    }

    /// Move a target's pending resource bucket to `finished` when `done`.
    fn finish_resource(
        &mut self,
        id: &str,
        finished: &mut VecDeque<Bucket>,
        done: impl FnOnce(&PendingPoint) -> bool,
    ) {
        if self.resources.get(id).is_some_and(done)
            && let Some(point) = self.resources.remove(id).and_then(PendingPoint::finish)
        {
            finished.push_back(Bucket::Resources(id.to_owned(), Box::new(point)));
        }
    }
}

impl PendingEnergy {
    fn add(&mut self, energy_mwh: f64, source: &str, confidence: &str) {
        if energy_mwh.is_finite() && energy_mwh > 0.0 {
            self.energy_mwh += energy_mwh;
        }
        merge_label(&mut self.energy_source, source);
        merge_label(&mut self.energy_confidence, confidence);
    }
    fn finish(self) -> EnergyHistoryPoint {
        EnergyHistoryPoint {
            timestamp_ms: self.timestamp_ms.saturating_add(ENERGY_BUCKET_MILLISECONDS),
            energy_mwh: rounded(self.energy_mwh, 4),
            energy_source: available_label(self.energy_source),
            energy_confidence: available_label(self.energy_confidence),
        }
    }
}

pub fn now_milliseconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod measure_tests;
#[cfg(test)]
mod persistence_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod tests;
