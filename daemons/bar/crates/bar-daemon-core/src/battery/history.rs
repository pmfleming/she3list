use std::{
    collections::VecDeque,
    env, fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Instant,
};

use shelllist_daemon_core::AtomicFilePolicy;

use serde::{Deserialize, Serialize};

use crate::{
    model::{BatteryHistoryPoint, BatteryHistoryState, BatteryState},
    time::unix_ms as now_milliseconds,
};

const FILE_VERSION: u8 = 2;
const RETENTION_DAYS: u8 = 7;
const RETENTION_MILLISECONDS: u64 = RETENTION_DAYS as u64 * 24 * 60 * 60 * 1_000;
const BUCKET_MILLISECONDS: u64 = 15 * 60 * 1_000;
// The native monitor observes state every 30 seconds. A larger gap means the
// daemon could not observe the laptop (normally suspend, shutdown, or restart)
// and must not consume space on the graph's active-only timescale.
const MAX_OBSERVATION_GAP_MILLISECONDS: u64 = 2 * 60 * 1_000;
const LEGACY_POINT_GAP_MILLISECONDS: u64 = BUCKET_MILLISECONDS + MAX_OBSERVATION_GAP_MILLISECONDS;
// Allow minor wall-clock adjustments, but never interpolate across a sleep or
// clock jump. Linux Instant uses CLOCK_MONOTONIC, which excludes suspend time.
const CLOCK_TOLERANCE_MILLISECONDS: u64 = 1_000;

static HISTORY: OnceLock<Mutex<HistoryStore>> = OnceLock::new();
// Serializes durable writes and remembers the newest snapshot written, so a
// slower write of an older snapshot can never replace a newer file.
static WRITES: OnceLock<tokio::sync::Mutex<u64>> = OnceLock::new();

// Deserialize owned points; persist a borrowed deque without copying its samples.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct HistoryFile<P = Vec<BatteryHistoryPoint>> {
    version: u8,
    last_charge_timestamp_ms: u64,
    points: P,
}

#[derive(Debug)]
struct HistoryStore {
    path: Option<PathBuf>,
    last_charge_timestamp_ms: u64,
    points: VecDeque<BatteryHistoryPoint>,
    active_time_ms: u64,
    last_observation: Option<(u64, Instant)>,
    current_point: Option<BatteryHistoryPoint>,
    /// The point carried by the published battery state. It moves only when
    /// the reading itself changes or a history point is sampled, so an
    /// unchanged battery publishes an equal state instead of a fresh timestamp
    /// every 30 seconds. History reads always return `current_point`.
    published_point: Option<BatteryHistoryPoint>,
    energy: OnceLock<crate::model::EnergyHistory>,
    /// Incremented for every snapshot taken for persistence.
    snapshot_sequence: u64,
}

/// What a history file on disk turned out to be.
enum Loaded {
    Missing,
    Usable(HistoryFile),
    /// Written by a newer daemon: never overwrite it.
    Newer(u8),
    Unreadable(String),
}

fn read_history(path: &Path) -> Loaded {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(error) => return Loaded::Unreadable(error.to_string()),
    };
    match serde_json::from_slice::<HistoryFile>(&bytes) {
        Ok(file) if (1..=FILE_VERSION).contains(&file.version) => Loaded::Usable(file),
        Ok(file) if file.version > FILE_VERSION => Loaded::Newer(file.version),
        Ok(file) => Loaded::Unreadable(format!("unsupported version {}", file.version)),
        Err(error) => Loaded::Unreadable(error.to_string()),
    }
}

impl HistoryStore {
    fn load(mut path: Option<PathBuf>, now_ms: u64) -> Self {
        let loaded = path.as_deref().map_or(Loaded::Missing, read_history);
        let mut file = match loaded {
            Loaded::Missing => HistoryFile::default(),
            Loaded::Usable(file) => file,
            Loaded::Newer(version) => {
                // Keep recording in memory; the newer file stays authoritative.
                tracing::warn!(
                    version,
                    "battery history was written by a newer daemon; not saving over it"
                );
                path = None;
                HistoryFile::default()
            }
            Loaded::Unreadable(error) => {
                // Keep the evidence instead of silently overwriting it.
                if let Some(path) = path.as_deref() {
                    let aside = aside_path(path, now_ms);
                    match fs::rename(path, &aside) {
                        Ok(()) => {
                            tracing::warn!(%error, aside = %aside.display(), "battery history unreadable; kept aside and starting fresh")
                        }
                        Err(rename) => {
                            tracing::warn!(%error, %rename, "battery history unreadable and could not be kept aside; not saving over it");
                        }
                    }
                    if path.exists() {
                        return Self::empty(None, now_ms);
                    }
                }
                HistoryFile::default()
            }
        };
        if file.version < FILE_VERSION {
            migrate_legacy_points(&mut file.points);
        }
        normalize_modes(&mut file.points);
        let active_time_ms = file.points.last().map_or(0, |point| point.active_time_ms);
        let mut store = Self {
            path,
            last_charge_timestamp_ms: file.last_charge_timestamp_ms,
            points: file.points.into(),
            active_time_ms,
            // A process start always begins a new graph segment. This also
            // prevents downtime before startup from entering the timescale.
            last_observation: None,
            current_point: None,
            published_point: None,
            energy: OnceLock::new(),
            snapshot_sequence: 0,
        };
        store.prune(now_ms);
        store
    }

    fn empty(path: Option<PathBuf>, now_ms: u64) -> Self {
        let mut store = Self {
            path,
            last_charge_timestamp_ms: 0,
            points: VecDeque::new(),
            active_time_ms: 0,
            last_observation: None,
            current_point: None,
            published_point: None,
            energy: OnceLock::new(),
            snapshot_sequence: 0,
        };
        store.prune(now_ms);
        store
    }

    fn record(&mut self, state: &BatteryState, now_ms: u64, awake_now: Instant) -> bool {
        if !state.available {
            self.last_observation = None;
            self.current_point = None;
            self.published_point = None;
            return false;
        }
        self.prune(now_ms);

        let active_delta_ms = self.last_observation.and_then(|(wall, awake)| {
            let wall_delta = now_ms.checked_sub(wall)?;
            let awake_delta: u64 = awake_now
                .checked_duration_since(awake)?
                .as_millis()
                .try_into()
                .ok()?;
            (awake_delta <= MAX_OBSERVATION_GAP_MILLISECONDS
                && wall_delta.abs_diff(awake_delta) <= CLOCK_TOLERANCE_MILLISECONDS)
                .then_some(awake_delta)
        });
        let observation_continuous = active_delta_ms.is_some();
        self.active_time_ms = self
            .active_time_ms
            .saturating_add(active_delta_ms.unwrap_or_default());

        let previous = self.points.back();
        let power_transition = previous.is_some_and(|point| {
            point.plugged != state.plugged || point.charging != state.charging
        });
        if !state.plugged
            && (self.last_charge_timestamp_ms == 0 || previous.is_some_and(|point| point.plugged))
        {
            self.last_charge_timestamp_ms = now_ms;
        }
        let current_bucket = now_ms - now_ms % BUCKET_MILLISECONDS;
        let bucket_changed = previous.is_none_or(|point| {
            point.timestamp_ms - point.timestamp_ms % BUCKET_MILLISECONDS != current_bucket
        });
        self.last_observation = Some((now_ms, awake_now));
        let point = BatteryHistoryPoint {
            timestamp_ms: now_ms,
            active_time_ms: self.active_time_ms,
            continuous: observation_continuous && previous.is_some(),
            mode: mode(state.charging, state.plugged).into(),
            percentage: state.percentage,
            power_watts: finite_nonnegative(state.power_watts),
            power_valid: Some(
                state.power_available && state.power_watts.is_finite() && state.power_watts >= 0.0,
            ),
            time_to_full_seconds: (state.charging && state.time_to_full_seconds > 0)
                .then_some(state.time_to_full_seconds),
            charging: state.charging,
            plugged: state.plugged,
        };
        let sampled = !observation_continuous || bucket_changed || power_transition;
        if sampled {
            self.energy.take();
            self.points.push_back(point.clone());
            self.prune(now_ms);
        }
        if sampled
            || self
                .published_point
                .as_ref()
                .is_none_or(|published| !same_reading(published, &point))
        {
            self.published_point = Some(point.clone());
        }
        self.current_point = Some(point);
        sampled
    }

    /// `include_points` selects the full history read (with the latest
    /// observation) over the summary embedded in every battery publication.
    fn state(&self, include_points: bool) -> BatteryHistoryState {
        let first_active_time_ms = self
            .points
            .front()
            .map_or(self.active_time_ms, |point| point.active_time_ms);
        let active_duration_ms = self.points.back().map_or(0, |point| {
            point.active_time_ms.saturating_sub(first_active_time_ms)
        });
        let points: Vec<_> = if include_points {
            self.points
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, mut point)| {
                    point.active_time_ms =
                        point.active_time_ms.saturating_sub(first_active_time_ms);
                    if index == 0 {
                        point.continuous = false;
                    }
                    point
                })
                .collect()
        } else {
            Vec::new()
        };
        BatteryHistoryState {
            retention_days: RETENTION_DAYS,
            last_charge_timestamp_ms: self.last_charge_timestamp_ms,
            latest_timestamp_ms: self.points.back().map_or(0, |point| point.timestamp_ms),
            active_duration_ms,
            energy: if include_points {
                self.energy
                    .get_or_init(|| super::derived::energy(&points))
                    .clone()
            } else {
                Default::default()
            },
            points,
            current_point: if include_points {
                &self.current_point
            } else {
                &self.published_point
            }
            .clone()
            .map(|mut point| {
                point.active_time_ms = point.active_time_ms.saturating_sub(first_active_time_ms);
                point
            }),
        }
    }

    fn prune(&mut self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(RETENTION_MILLISECONDS);
        while self
            .points
            .front()
            .is_some_and(|point| point.timestamp_ms < cutoff)
        {
            self.points.pop_front();
            self.energy.take();
        }
    }

    /// Serialize under the history lock; the durable write happens after it.
    fn persistence_snapshot(&mut self) -> Option<(u64, PathBuf, serde_json::Result<Vec<u8>>)> {
        let path = self.path.clone()?;
        self.snapshot_sequence += 1;
        let file = HistoryFile {
            version: FILE_VERSION,
            last_charge_timestamp_ms: self.last_charge_timestamp_ms,
            points: &self.points,
        };
        Some((self.snapshot_sequence, path, serde_json::to_vec(&file)))
    }
}

/// Durable (fsynced, atomically renamed) and off the runtime threads.
async fn persist(sequence: u64, path: PathBuf, bytes: Vec<u8>) -> anyhow::Result<()> {
    let mut written = WRITES
        .get_or_init(|| tokio::sync::Mutex::new(0))
        .lock()
        .await;
    if sequence <= *written {
        return Ok(()); // A newer snapshot already reached the disk.
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    shelllist_daemon_tokio::write_bytes_atomic_async(path, bytes, AtomicFilePolicy::DURABLE)
        .await?;
    *written = sequence;
    Ok(())
}

pub(super) async fn attach_summary(mut state: BatteryState) -> BatteryState {
    let now_ms = now_milliseconds();
    let snapshot = {
        let mut history = shared_history(now_ms)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let snapshot = history
            .record(&state, now_ms, Instant::now())
            .then(|| history.persistence_snapshot())
            .flatten();
        state.history = history.state(false);
        snapshot
    };
    if let Some((sequence, path, bytes)) = snapshot {
        let result = match bytes {
            Ok(bytes) => persist(sequence, path, bytes).await,
            Err(error) => Err(error.into()),
        };
        if let Err(error) = result {
            tracing::warn!(error = %format_args!("{error:#}"), "battery history could not be saved");
        }
    }
    state.forecast = super::derived::forecast(&state);
    state
}

pub(super) fn snapshot() -> BatteryHistoryState {
    let now_ms = now_milliseconds();
    let history = shared_history(now_ms);
    let mut history = history
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    history.prune(now_ms);
    history.state(true)
}

fn shared_history(now_ms: u64) -> &'static Mutex<HistoryStore> {
    HISTORY.get_or_init(|| Mutex::new(HistoryStore::load(history_path(), now_ms)))
}

fn migrate_legacy_points(points: &mut [BatteryHistoryPoint]) {
    let mut active_time_ms = 0_u64;
    let mut previous_timestamp_ms = None;
    for point in points {
        let active_delta_ms = previous_timestamp_ms
            .and_then(|timestamp| point.timestamp_ms.checked_sub(timestamp))
            .filter(|delta| *delta <= LEGACY_POINT_GAP_MILLISECONDS);
        point.continuous = active_delta_ms.is_some();
        active_time_ms = active_time_ms.saturating_add(active_delta_ms.unwrap_or_default());
        point.active_time_ms = active_time_ms;
        previous_timestamp_ms = Some(point.timestamp_ms);
    }
}

fn normalize_modes(points: &mut [BatteryHistoryPoint]) {
    for point in points {
        if point.mode.is_empty() {
            point.mode = mode(point.charging, point.plugged).into();
        }
    }
}

const fn mode(charging: bool, plugged: bool) -> &'static str {
    if charging {
        "charging"
    } else if plugged {
        "holding"
    } else {
        "discharging"
    }
}

/// Equal apart from when it was observed.
fn same_reading(a: &BatteryHistoryPoint, b: &BatteryHistoryPoint) -> bool {
    BatteryHistoryPoint {
        timestamp_ms: b.timestamp_ms,
        active_time_ms: b.active_time_ms,
        ..a.clone()
    } == *b
}

fn finite_nonnegative(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        (value * 100.0).round() / 100.0
    } else {
        0.0
    }
}

fn history_path() -> Option<PathBuf> {
    env::var_os("BAR_DAEMON_BATTERY_HISTORY")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
                })
                .map(|root| root.join("bar-daemon/battery-history-v1.json"))
        })
}

fn aside_path(path: &Path, now_ms: u64) -> PathBuf {
    let mut value = path.as_os_str().to_owned();
    value.push(format!(".unreadable-{now_ms}"));
    PathBuf::from(value)
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn an_unchanged_reading_publishes_an_equal_summary_until_it_changes() {
        let mut store = HistoryStore::empty(None, 0);
        let mut state = BatteryState {
            available: true,
            percentage: 80,
            plugged: true,
            ..Default::default()
        };
        let wall = 1_000 * BUCKET_MILLISECONDS + 60_000;
        let awake = Instant::now();
        let observe = |store: &mut HistoryStore, state: &BatteryState, seconds: u64| {
            store.record(
                state,
                wall + seconds * 1_000,
                awake + std::time::Duration::from_secs(seconds),
            );
            (store.state(false), store.state(true))
        };
        observe(&mut store, &state, 0);
        let (settled, _) = observe(&mut store, &state, 30);
        let (summary, history) = observe(&mut store, &state, 60);
        assert_eq!(
            summary, settled,
            "an unchanged battery must not republish every observation"
        );
        assert_eq!(
            history.current_point.unwrap().timestamp_ms,
            wall + 60_000,
            "history reads still carry the latest observation"
        );
        state.percentage = 79;
        let (summary, _) = observe(&mut store, &state, 90);
        assert_ne!(summary, settled);
        assert_eq!(summary.current_point.unwrap().percentage, 79);
        let (later, _) = observe(&mut store, &state, 15 * 60);
        assert_eq!(
            later.current_point.as_ref().unwrap().timestamp_ms,
            wall + 15 * 60 * 1_000,
            "a sampled history point still advances the published point"
        );
    }

    #[test]
    fn an_unreadable_file_is_kept_aside_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("battery-history-v1.json");
        fs::write(&path, b"{\"version\":2,\"points\":[trunc").unwrap();
        let store = HistoryStore::load(Some(path.clone()), 1_000);
        assert_eq!(
            store.path.as_deref(),
            Some(path.as_path()),
            "a fresh file may be written"
        );
        assert!(store.points.is_empty());
        let aside = aside_path(&path, 1_000);
        assert_eq!(
            fs::read(&aside).unwrap(),
            b"{\"version\":2,\"points\":[trunc"
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_newer_file_is_left_alone_and_never_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("battery-history-v1.json");
        let newer = format!("{{\"version\":{},\"points\":[]}}", FILE_VERSION + 1);
        fs::write(&path, &newer).unwrap();
        let mut store = HistoryStore::load(Some(path.clone()), 1_000);
        assert!(store.path.is_none());
        assert!(store.persistence_snapshot().is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    }

    #[tokio::test]
    async fn writes_are_durable_and_an_older_snapshot_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/battery-history-v1.json");
        let mut store = HistoryStore::load(Some(path.clone()), 1_000);
        let (older, older_path, older_bytes) = store.persistence_snapshot().unwrap();
        store.last_charge_timestamp_ms = 42;
        let (newer, newer_path, newer_bytes) = store.persistence_snapshot().unwrap();
        assert!(newer > older);
        persist(newer, newer_path, newer_bytes.unwrap())
            .await
            .unwrap();
        persist(older, older_path, older_bytes.unwrap())
            .await
            .unwrap();
        let saved: HistoryFile = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved.last_charge_timestamp_ms, 42,
            "the newer snapshot stays on disk"
        );
        assert_eq!(saved.version, FILE_VERSION);
        let reloaded = HistoryStore::load(Some(path), 2_000);
        assert_eq!(reloaded.last_charge_timestamp_ms, 42);
    }
}
