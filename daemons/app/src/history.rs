//! The resource history in the daemon's database. Only unfinished buckets, and finished
//! ones that wait for others to be stored with, live in memory. The service holds the history's lock for as long as anything is written, so
//! writes, queries and the final save follow each other.
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use app_api::{params::HistoryCursor, refusals::NoHistory};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{refuse, say};
use store::{ReadError, WriteError};

use crate::{
    metrics::{available_label, merge_label, rounded},
    model::{ResourceHistoryPoint, ResourceUsage},
    persistence::{self, Storage},
    rates::{BACKGROUND_POINT_MS, BACKGROUND_WAIT_MS, ENERGY_POINT_MS, READINGS_MEET_MS, Rate},
};

mod aggregate;
mod cursor;
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "the fields of a stored point are one text in the store, and no message, until the state is moved (job 12)"
)]
mod payload;
mod storage;
pub mod summary;
use aggregate::PendingPoint;

const RETENTION_MILLISECONDS: u64 = 24 * 60 * 60 * 1000;
const ENERGY_RETENTION_MILLISECONDS: u64 = 7 * 24 * 60 * 60 * 1000;
/// A batch that the database does not take is given up when it failed so often, over so
/// long. A passing trouble, such as a full disk, ends before; without an end one bad batch
/// would keep everything after it out of the history.
const GIVE_UP_FAILURES: u32 = 3;
const GIVE_UP_AFTER: Duration = Duration::from_secs(600);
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
    pub next_cursor: Option<HistoryCursor>,
}

/// The history cannot be read or written now.
#[derive(Debug)]
pub(crate) struct HistoryUnavailable(String);
impl std::fmt::Display for HistoryUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "resource history unavailable: {}", self.0)
    }
}
impl std::error::Error for HistoryUnavailable {}

fn cursor_over(sentence: &'static str) -> anyhow::Error {
    say(NoHistory::CursorOver, sentence)
}

/// A time that the database has no number for.
fn no_such_time(field: FieldName) -> anyhow::Error {
    let rule = Rule::Range {
        least: 0,
        most: i64::MAX,
    };
    refuse(
        Refused::<NoHistory>::Invalid { field, rule },
        "history timestamp exceeds signed 64-bit milliseconds",
    )
}

fn unavailable_for_reading(error: ReadError) -> anyhow::Error {
    let reason = match error {
        ReadError::Unavailable(error) => persistence::reason(&error),
        other => other.to_string(),
    };
    HistoryUnavailable(reason).into()
}

#[derive(Default)]
struct PendingBuckets {
    resources: HashMap<String, PendingPoint>,
    energy: HashMap<String, PendingEnergy>,
    /// The end of the last reading.
    read_until: Option<u64>,
    /// The last minute in which somebody watched, counted since 1970. What is left of it
    /// is still kept finely, so within a minute the points only ever become finer.
    watched: Option<u64>,
}

/// A finished bucket of one application.
#[derive(Debug, Clone)]
enum Bucket {
    Resources(String, Box<ResourceHistoryPoint>, Rate),
    Energy(String, EnergyHistoryPoint),
}

impl Bucket {
    fn begins(&self) -> u64 {
        let (end, duration) = match self {
            Self::Resources(_, point, _) => (point.timestamp_ms, point.duration_ms),
            Self::Energy(_, point) => (point.timestamp_ms, ENERGY_POINT_MS),
        };
        end.saturating_sub(duration)
    }
}

/// The service's resource history. Without its database sampling continues without
/// recording, and every reader receives the reason instead of an empty history.
pub struct History {
    storage: Arc<Storage>,
    pending: PendingBuckets,
    /// Finished and not stored yet, oldest first: for a while if nobody watches, and
    /// longer if a write failed.
    finished: VecDeque<Bucket>,
    sending: Option<Sending>,
    /// [`GIVE_UP_AFTER`], except in tests.
    give_up_after: Duration,
}

/// The transaction that is on its way, kept until it is known to be stored.
struct Sending {
    buckets: Vec<Bucket>,
    plan: storage::Plan,
    /// What the plan was made from, see [`store::Ready::opening`].
    opening: u64,
    failures: u32,
    first_failure: Option<Instant>,
}

impl Sending {
    /// Whether this error is the end of the batch.
    fn given_up(&mut self, error: &WriteError, after: Duration) -> bool {
        if refused(error) {
            return true;
        }
        if !matches!(error, WriteError::Failed(_) | WriteError::TimedOut) {
            return false;
        }
        self.failures += 1;
        let first = self.first_failure.get_or_insert_with(Instant::now);
        self.failures >= GIVE_UP_FAILURES && first.elapsed() >= after
    }
}

impl History {
    pub(crate) fn new(storage: Arc<Storage>) -> Self {
        Self {
            storage,
            pending: PendingBuckets::default(),
            finished: VecDeque::new(),
            sending: None,
            give_up_after: GIVE_UP_AFTER,
        }
    }

    /// Take in a sampling pass, and store the buckets it completes at once or, if nobody
    /// watches, when they are [`BACKGROUND_WAIT_MS`] old. Without the database the pass is
    /// not recorded: the history has a gap there.
    ///
    /// Nothing is lost or counted twice if this fails or is dropped half-way: what was
    /// completed is stored first the next time.
    pub(crate) async fn record_batch<'a>(
        &mut self,
        timestamp_ms: u64,
        duration_seconds: f64,
        rate: Rate,
        samples: impl IntoIterator<Item = (&'a str, &'a ResourceUsage)>,
    ) -> anyhow::Result<()> {
        if self.storage.ready().is_err() || !duration_seconds.is_finite() || duration_seconds <= 0.0
        {
            return Ok(());
        }
        storage::timestamp(timestamp_ms)?;
        // While old buckets cannot be stored, no new ones pile up behind them.
        self.save_if_due(timestamp_ms, rate).await?;
        self.pending.flush_expired(timestamp_ms, &mut self.finished);
        let duration_ms = (duration_seconds * 1000.0).round().max(1.0) as u64;
        let begins = self.pending.begins(timestamp_ms, duration_ms);
        let pass = Pass {
            end_ms: timestamp_ms,
            duration_ms: timestamp_ms - begins,
            rate,
        };
        for (id, usage) in samples {
            self.pending.record(id, &pass, usage, &mut self.finished);
        }
        self.pending.read_until = Some(timestamp_ms);
        if rate == Rate::Watched {
            self.pending.watched = Some(minute(timestamp_ms));
        }
        self.save_if_due(timestamp_ms, rate).await
    }

    async fn save_if_due(&mut self, now: u64, rate: Rate) -> anyhow::Result<()> {
        let old = |bucket: &Bucket| now.abs_diff(bucket.begins()) >= BACKGROUND_WAIT_MS;
        if rate == Rate::Watched || self.sending.is_some() || self.finished.iter().any(old) {
            self.save().await?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub async fn record(
        &mut self,
        id: &str,
        timestamp_ms: u64,
        duration_seconds: f64,
        usage: &ResourceUsage,
    ) -> anyhow::Result<()> {
        let samples = [(id, usage)];
        self.record_batch(timestamp_ms, duration_seconds, Rate::Watched, samples)
            .await
    }

    /// Store the finished buckets, a transaction for every [`BATCH_BUCKETS`].
    ///
    /// A plan says what the rows are, not what to add, so it can be sent twice. But it has
    /// in it what was stored when it was made: for another database another one is made.
    async fn save(&mut self) -> anyhow::Result<()> {
        loop {
            let ready = self.storage.ready();
            let ready = ready.map_err(|error| unavailable_for_reading(error.into()))?;
            let opening = ready.opening();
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
                    opening,
                    failures: 0,
                    first_failure: None,
                });
                continue;
            };
            if sending.opening != opening {
                if storage::is_stored(&self.storage, &sending.plan).await? {
                    self.sending = None;
                } else {
                    sending.plan = storage::plan(&self.storage, &sending.buckets).await?;
                    sending.opening = opening;
                    // What failed in the other database says nothing about this one.
                    (sending.failures, sending.first_failure) = (0, None);
                }
                continue;
            }
            let result = self.storage.write(&ready, sending.plan.statements.clone());
            if let Err(error) = result.await {
                if sending.given_up(&error, self.give_up_after) {
                    tracing::error!(%error, "a part of the resource history is lost");
                    self.sending = None;
                }
                return Err(HistoryUnavailable(error.to_string()).into());
            }
            self.sending = None;
        }
    }

    /// Finalize the buckets of idle applications, or all of them.
    async fn flush_expired(&mut self, timestamp_ms: u64) -> anyhow::Result<()> {
        self.pending.flush_expired(timestamp_ms, &mut self.finished);
        self.save().await
    }

    /// Store what is complete now. The final save also stores buckets that are not full.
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
        cursor: Option<&HistoryCursor>,
        limit: usize,
    ) -> anyhow::Result<HistoryPage> {
        self.available()?;
        if since_ms
            .zip(until_ms)
            .is_some_and(|(start, end)| start > end)
        {
            let rule = Rule::Against {
                other: field_name!("until_ms"),
            };
            let field = field_name!("since_ms");
            return Err(refuse(
                Refused::<NoHistory>::Invalid { field, rule },
                "history window start exceeds its end",
            ));
        }
        for (value, field) in [
            (since_ms, field_name!("since_ms")),
            (until_ms, field_name!("until_ms")),
        ] {
            if value.is_some_and(|value| storage::timestamp(value).is_err()) {
                return Err(no_such_time(field));
            }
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
        storage::timestamp(since_ms)?;
        storage::timestamp(until_ms)?;
        self.flush_expired(until_ms).await?;
        let now = now_milliseconds();
        let mut totals = storage::energy_totals(&self.storage, since_ms, until_ms, now).await?;
        for (id, point) in &self.pending.energy {
            if point.timestamp_ms.saturating_add(ENERGY_POINT_MS) >= since_ms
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
                .map(|point| Bucket::Resources(id.clone(), Box::new(point), Rate::Watched)),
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

/// One reading of all applications.
struct Pass {
    end_ms: u64,
    duration_ms: u64,
    rate: Rate,
}

fn minute(time_ms: u64) -> u64 {
    time_ms / BACKGROUND_POINT_MS
}

impl PendingPoint {
    /// When it is complete.
    fn full_ms(&self) -> u64 {
        self.timestamp_ms.saturating_add(self.rate.point_ms())
    }

    fn into_bucket(self, id: String) -> Option<Bucket> {
        let rate = self.rate;
        let point = Box::new(self.finish()?);
        Some(Bucket::Resources(id, point, rate))
    }
}

impl PendingBuckets {
    /// Where a reading begins: at the end of the last one, if that is what it means.
    fn begins(&self, end_ms: u64, duration_ms: u64) -> u64 {
        let begins = end_ms.saturating_sub(duration_ms);
        self.read_until
            .filter(|last| *last < end_ms && last.abs_diff(begins) <= READINGS_MEET_MS)
            .unwrap_or(begins)
    }

    fn flush_expired(&mut self, now: u64, finished: &mut VecDeque<Bucket>) {
        for (id, pending) in self.resources.extract_if(|_, p| p.full_ms() <= now) {
            finished.extend(pending.into_bucket(id));
        }
        for (id, pending) in self
            .energy
            .extract_if(|_, p| p.timestamp_ms.saturating_add(ENERGY_POINT_MS) <= now)
        {
            finished.push_back(Bucket::Energy(id, pending.finish()));
        }
    }

    fn record(
        &mut self,
        id: &str,
        pass: &Pass,
        usage: &ResourceUsage,
        finished: &mut VecDeque<Bucket>,
    ) {
        let &Pass {
            end_ms: timestamp_ms,
            duration_ms,
            rate,
        } = pass;
        let energy_start = timestamp_ms - timestamp_ms % ENERGY_POINT_MS;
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
        // If the clock was put back a little, the first part of the reading has its point.
        let told = self.read_until.filter(|last| *last < timestamp_ms);
        let mut start = sample_start
            .max(told.unwrap_or_default())
            .max(timestamp_ms.saturating_sub(RETENTION_MILLISECONDS));
        while start < timestamp_ms {
            let rate = if self.watched == Some(minute(start)) {
                Rate::Watched
            } else {
                rate
            };
            let bucket_start = start - start % rate.point_ms();
            let end = timestamp_ms.min(bucket_start.saturating_add(rate.point_ms()));
            // A discontinuous sample starts a new bucket.
            self.finish_resource(id, finished, |p| {
                p.timestamp_ms != bucket_start || p.end_ms != start
            });
            let pending = self.resources.entry(id.to_owned()).or_default();
            pending.timestamp_ms = bucket_start;
            pending.rate = rate;
            pending.add(usage, start - sample_start..end - sample_start, duration_ms);
            pending.end_ms = end;
            start = end;
        }
        // Commit this target's bucket when it ends exactly at the sample.
        // Other expired targets were drained once at the start of the batch.
        self.finish_resource(id, finished, |p| p.full_ms() <= timestamp_ms);
    }

    /// Move a target's pending resource bucket to `finished` when `done`.
    fn finish_resource(
        &mut self,
        id: &str,
        finished: &mut VecDeque<Bucket>,
        done: impl FnOnce(&PendingPoint) -> bool,
    ) {
        if self.resources.get(id).is_some_and(done)
            && let Some(pending) = self.resources.remove(id)
        {
            finished.extend(pending.into_bucket(id.to_owned()));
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
            timestamp_ms: self.timestamp_ms.saturating_add(ENERGY_POINT_MS),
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
mod rate_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod tests;
