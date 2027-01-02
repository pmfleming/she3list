use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use anyhow::{Context, Result};
use bar_api::activity::location::NotSaved;
use chrono::{Local, TimeZone};
use shelllist_daemon_tokio::frames::say;
use tokio::sync::{Mutex, RwLock};

use crate::{state::StateStore, time::unix_ms_i64 as unix_ms};

#[path = "agenda_service.rs"]
#[expect(
    clippy::disallowed_methods,
    reason = "how much an entry takes is measured by its JSON in the store (job 12)"
)]
mod agenda_service;

use super::{
    catalog::Catalog,
    config::{self, ActivityConfig},
    location_store::{Failure, Outcome},
    model::{
        ActivityEvent, ActivityRange, ActivitySourceState, ActivityState, WeatherState,
        chronological, clock as clock_now,
    },
    provider::ProviderRegistry,
    refusal::Cause,
    weather,
};

#[derive(Default)]
struct ActivityData {
    config: ActivityConfig,
    events_by_source: HashMap<String, Vec<ActivityEvent>>,
    source_states: HashMap<String, ActivitySourceState>,
    // One accepted record snapshot; legacy task counts are derived, not mirrored.
    // Turso remains the single writable persistence owner.
    agenda_store: Option<super::agenda_store::Store>,
    agenda_snapshot: Option<super::agenda_store::model::Snapshot>,
    import_revision: u64,
    agenda_catalog: Option<super::agenda::CachedCatalog>,
    todo_error: Option<String>,
    weather: WeatherState,
    weather_locations: Vec<WeatherState>,
    catalog: Option<super::catalog::Catalog>,
    /// Set while `catalog` may not be what the store holds (it failed to open,
    /// or a save's outcome is unknown); cleared once the store's is read again.
    catalog_failure: Option<Failure>,
    /// The newest accepted location in the log.
    last_known: Option<super::location_store::LoggedLocation>,
}

impl ActivityData {
    fn readable_agenda(&self) -> Result<&super::agenda_store::model::Snapshot> {
        if let Some(error) = &self.todo_error {
            let sentence = super::agenda::bounded_diagnostic(error, 1024);
            return Err(Cause::Unavailable.because(sentence));
        }
        self.agenda_snapshot.as_ref().ok_or_else(|| {
            Cause::Unavailable.because("Agenda store unavailable; no accepted snapshot")
        })
    }

    fn source_diagnostics(&self) -> bar_api::activity::agenda::SourceDiagnostics {
        super::agenda::source_diagnostics(self.config.calendar_sources.iter().filter_map(
            |source| {
                let error = self.source_states.get(&source.id)?.error.as_deref()?;
                Some((source.display_name(), error))
            },
        ))
    }

    fn incomplete_todo_count(&self) -> u32 {
        self.agenda_snapshot
            .as_ref()
            .map_or(0, |snapshot| {
                snapshot
                    .items
                    .iter()
                    .filter(|item| item.task.as_ref().is_some_and(|task| !task.completed))
                    .count()
            })
            .try_into()
            .unwrap_or(u32::MAX)
    }

    // Apply a committed contiguous delta. The service reloads a full snapshot
    // on revision gaps; historical receipts must never roll accepted data back.
    fn apply_agenda_result(
        &mut self,
        result: &super::agenda_store::model::MutationResult,
    ) -> Result<bool> {
        let snapshot = self
            .agenda_snapshot
            .as_mut()
            .context("Agenda cache unavailable; resolve request by receipt")?;
        if result.catalog_revision <= snapshot.catalog_revision {
            return Ok(false);
        }
        if let Some(item) = &result.item {
            snapshot.items.retain(|record| record.id != item.id);
            snapshot.items.push(item.clone());
        }
        if let Some(id) = &result.deleted_id {
            snapshot.items.retain(|record| &record.id != id);
        }
        snapshot.catalog_revision = result.catalog_revision;
        Ok(true)
    }
}

/// The status-bar line while saved cities cannot be changed.
const CITIES_UNAVAILABLE: &str = "Saved cities can't be changed right now. Retrying.";

/// Why a city is not saved. What failed goes to the journal.
fn city_not_saved(failure: &Failure, cause: Option<Cause>) -> anyhow::Error {
    tracing::warn!(cause = %failure.cause, "city not saved");
    let sentence = if failure.disk_full {
        "City not saved: the disk is full. Free some space and try again."
    } else {
        "City not saved: storage error. Try again."
    };
    match cause {
        Some(cause @ Cause::Unconfirmed) => cause.because(sentence),
        _ if failure.disk_full => say(NotSaved::DiskFull, sentence),
        Some(cause) => cause.because(sentence),
        None => anyhow::anyhow!(sentence),
    }
}

fn no_city_store() -> anyhow::Error {
    Cause::Unavailable.because("City store unavailable")
}

pub(crate) struct ActivityService {
    data: RwLock<ActivityData>,
    state: StateStore,
    config_path: PathBuf,
    todo_path: PathBuf,
    location_store: Option<super::location_store::LocationStore>,
    providers: ProviderRegistry,
    refresh_guard: Mutex<()>,
    publication_guard: Mutex<()>,
    todo_guard: Mutex<()>,
    todo_sequence: AtomicU64,
}

impl ActivityService {
    pub(crate) async fn new(state: StateStore) -> Arc<Self> {
        Self::with_paths(state, config::config_path(), config::todo_path()).await
    }

    /// A service whose config and agenda live in one test directory.
    #[cfg(test)]
    pub(crate) async fn in_dir(state: StateStore, directory: &std::path::Path) -> Arc<Self> {
        Self::with_paths(
            state,
            directory.join("config.json"),
            directory.join("todos.json"),
        )
        .await
    }

    pub(crate) async fn with_paths(
        state: StateStore,
        config_path: PathBuf,
        todo_path: PathBuf,
    ) -> Arc<Self> {
        let opened = Self::open_agenda(&todo_path).await;
        let (agenda_store, agenda_snapshot, todo_error) = match opened {
            Ok((store, snapshot)) => (Some(store), Some(snapshot), None),
            Err(error) => (None, None, Some(super::agenda::store_unavailable(&error))),
        };
        let catalog_root = todo_path.with_file_name("locations");
        let legacy_catalog = todo_path.with_file_name("locations.json");
        let started = async {
            // The calendar config only seeds a first catalog: once imported, a
            // malformed config cannot replace saved cities.
            let seeded = !tokio::fs::try_exists(catalog_root.join("locations.db")).await?
                && !tokio::fs::try_exists(&legacy_catalog).await?;
            let config = if seeded {
                config::load(&config_path).await?
            } else {
                ActivityConfig::default()
            };
            super::location_store::LocationStore::start(catalog_root, Some(legacy_catalog), config)
                .await
        }
        .await;
        // Until the store opens, the catalog shown is the protected Home. A store
        // that failed to open keeps retrying; only an unreadable seed config
        // (or no worker at all) leaves no store.
        let (location_store, opened) = match started {
            Ok((store, opened)) => (Some(store), opened),
            Err(error) => (None, Err(Failure::new(&error))),
        };
        let (catalog, catalog_failure) = match opened {
            Ok(catalog) => (catalog, None),
            Err(failure) => {
                tracing::warn!(cause = %failure.cause, "city store unavailable");
                (Catalog::protected_home(), Some(failure))
            }
        };
        let readable = location_store
            .as_ref()
            .filter(|_| catalog_failure.is_none());
        // The last readings survive a restart, so a cold start with the provider
        // unreachable still shows them (with their age) until they expire.
        let weather_locations = match readable {
            Some(store) => store.forecasts().await.unwrap_or_else(|error| {
                tracing::warn!(error = %format!("{error:#}"), "stored forecasts unavailable");
                Vec::new()
            }),
            None => Vec::new(),
        };
        let weather_locations = weather::restored(weather_locations, unix_ms());
        let last_known = match readable {
            Some(store) => store.last_location().await.unwrap_or_else(|error| {
                tracing::warn!(error = %format!("{error:#}"), "location log unavailable");
                None
            }),
            None => None,
        };
        let weather = weather_locations
            .iter()
            .find(|weather| weather.home)
            .cloned()
            .unwrap_or_default();
        let service = Arc::new(Self {
            data: RwLock::new(ActivityData {
                agenda_store,
                agenda_snapshot,
                todo_error,
                catalog: Some(catalog),
                catalog_failure,
                weather,
                weather_locations,
                last_known,
                ..ActivityData::default()
            }),
            state,
            config_path,
            todo_path,
            location_store,
            providers: ProviderRegistry::builtins(),
            refresh_guard: Mutex::new(()),
            publication_guard: Mutex::new(()),
            todo_guard: Mutex::new(()),
            todo_sequence: AtomicU64::new(1),
        });
        service.publish_state(None).await;
        service
    }

    async fn open_agenda(
        path: &std::path::Path,
    ) -> Result<(
        super::agenda_store::Store,
        super::agenda_store::model::Snapshot,
    )> {
        let store =
            super::agenda_store::Store::open(path.with_file_name("agenda"), Some(path.to_owned()))
                .await?;
        let snapshot = store.snapshot().await?;
        Ok((store, snapshot))
    }

    // Caller holds todo_guard. Only failed startup is retried, never an
    // uncertain mutation, and successful owners are never silently reopened.
    async fn writable_agenda(&self) -> Result<super::agenda_store::Store> {
        if let Some(store) = &self.data.read().await.agenda_store {
            return Ok(store.clone());
        }
        match Self::open_agenda(&self.todo_path).await {
            Ok((store, snapshot)) => {
                let mut data = self.data.write().await;
                data.agenda_snapshot = Some(snapshot);
                data.agenda_store = Some(store.clone());
                data.todo_error = None;
                Ok(store)
            }
            Err(error) => {
                let message = super::agenda::store_unavailable(&error);
                self.data.write().await.todo_error = Some(message.clone());
                Err(Cause::Unavailable.because(message))
            }
        }
    }

    pub(crate) async fn monitor(self: Arc<Self>) {
        tokio::select! {
            _ = Arc::clone(&self).monitor_sources() => {},
            _ = self.monitor_clock() => {},
        }
    }

    async fn monitor_clock(&self) {
        let mut clock_check = tokio::time::interval(Duration::from_secs(1));
        clock_check.tick().await;
        let mut previous = (chrono::Utc::now(), std::time::Instant::now());
        loop {
            tokio::select! {
                _ = tokio::time::sleep(super::presentation::next_minute(chrono::Utc::now())) => self.publish_clock(chrono::Utc::now()).await,
                _ = clock_check.tick() => {
                    let now = chrono::Utc::now();
                    if clock_shifted(previous.0,previous.1.elapsed(),now) { self.publish_clock(now).await; }
                    previous = (now,std::time::Instant::now());
                }
            }
        }
    }

    async fn publish_clock(&self, now: chrono::DateTime<chrono::Utc>) {
        // Independent of provider I/O; publication shares the existing guard.
        let _publication = self.publication_guard.lock().await;
        let mut state = self.state.read(|s| s.activity.clone()).await;
        super::presentation::update(&mut state, now);
        state.agenda = self.agenda_info_at(now).await;
        self.state.update_activity(state).await;
    }

    async fn monitor_sources(self: Arc<Self>) {
        let mut changes = self
            .state
            .changes(&[crate::stream::TIMEZONE, crate::stream::POWER_SLEEP]);
        // Provider I/O (calendars, forecasts) runs beside this loop: a timezone
        // change must publish now, not after the next forecast timeout.
        self.spawn_refresh();
        let mut refresh = tokio::time::interval(Duration::from_secs(60));
        refresh.tick().await;
        loop {
            tokio::select! {
                _ = refresh.tick() => self.spawn_refresh(),
                stream = changes.next() => {
                    if stream == crate::stream::TIMEZONE {
                        self.record_accepted().await;
                        self.publish_state(None).await;
                        // A new unsaved current location needs its own forecast.
                        if self.current_forecast_missing().await {
                            self.spawn_refresh();
                        }
                    } else {
                        self.publish_clock(chrono::Utc::now()).await;
                    }
                }
            }
        }
    }

    /// Overlapping refreshes are skipped by `refresh` itself.
    fn spawn_refresh(self: &Arc<Self>) {
        let service = Arc::clone(self);
        tokio::spawn(async move { service.refresh().await });
    }

    async fn publish_syncing(&self) {
        let _publication = self.publication_guard.lock().await;
        let mut current = self.state.read(|s| s.activity.clone()).await;
        current.available = true;
        current.syncing = true;
        self.state.update_activity(current).await;
    }

    pub(crate) async fn request_refresh(self: &Arc<Self>) {
        self.publish_syncing().await;
        self.spawn_refresh();
    }

    /// Background refreshes stay silent: only a user-requested refresh
    /// (`request_refresh`) shows `syncing`, which the completed publication clears.
    pub(crate) async fn refresh(&self) {
        let Ok(_guard) = self.refresh_guard.try_lock() else {
            return;
        };

        {
            let _guard = self.todo_guard.lock().await;
            let needs_recovery = self.data.read().await.todo_error.is_some();
            if needs_recovery && let Err(error) = self.writable_agenda().await {
                tracing::warn!(%error, "local todo store recovery failed");
            }
        }
        if self.recover_catalog().await {
            self.publish_state(None).await;
        }

        let config = match config::load(&self.config_path).await {
            Ok(config) => config,
            Err(error) => {
                self.publish_state(Some(error.to_string())).await;
                return;
            }
        };

        let configured_ids = config
            .calendar_sources
            .iter()
            .map(|source| source.id.as_str())
            .collect::<BTreeSet<_>>();
        let (mut imports, mut source_states) = {
            let data = self.data.read().await;
            (data.events_by_source.clone(), data.source_states.clone())
        };
        imports.retain(|id, _| configured_ids.contains(id.as_str()));
        source_states.retain(|id, _| configured_ids.contains(id.as_str()));
        let mut first_error = None;
        let calendar_results = futures::future::join_all(
            config
                .calendar_sources
                .iter()
                .map(|source| async move { (source, self.providers.load(source).await) }),
        )
        .await;
        for (source, result) in calendar_results {
            let error = match result {
                Ok(events) => {
                    imports.insert(source.id.clone(), events);
                    None
                }
                Err(error) => Some(super::agenda::source_error_cause(&format!("{error:#}")).into()),
            };
            first_error = first_error.or_else(|| error.clone());
            let item_count = imports
                .get(&source.id)
                .map_or(0, Vec::len)
                .try_into()
                .unwrap_or(u32::MAX);
            source_states.insert(
                source.id.clone(),
                ActivitySourceState {
                    id: source.id.clone(),
                    name: source.display_name().into(),
                    kind: source.kind.clone(),
                    available: error.is_none(),
                    item_count,
                    error,
                },
            );
        }
        if let Err(error) = self.accept_calendar_imports(imports).await {
            let message =
                format!("Calendar acceptance failed; retained previous import: {error:#}");
            first_error = Some(message.clone());
            let accepted = self.data.read().await;
            for source in source_states.values_mut() {
                source.available = false;
                source.item_count = accepted
                    .events_by_source
                    .get(&source.id)
                    .map_or(0, Vec::len)
                    .try_into()
                    .unwrap_or(u32::MAX);
                source.error = Some(message.clone());
            }
        }
        {
            let mut data = self.data.write().await;
            // Saved cities remain independently owned; calendar refresh never rewrites config.
            data.config = config.clone();
            data.source_states = source_states;
        }
        self.refresh_weather(&config).await;
        self.publish_state(first_error).await;
    }

    async fn refresh_weather(&self, config: &ActivityConfig) {
        let owned = self.forecast_configs().await;
        let locations = owned
            .as_deref()
            .map(std::borrow::Cow::Borrowed)
            .unwrap_or_else(|| config.configured_weather_locations());
        if locations.is_empty() {
            let mut data = self.data.write().await;
            data.weather = WeatherState {
                location: "Local".into(),
                error: Some("Weather is not configured".into()),
                ..WeatherState::default()
            };
            data.weather_locations.clear();
            return;
        }
        let mut cached = self.data.read().await.weather_locations.clone();
        let before = cached.clone();
        let now = unix_ms();
        let forecasts = futures::future::join_all(locations.iter().map(|location| {
            // Config validation guarantees unique IDs. Move each cached forecast
            // into its refresh, while readers retain the last published snapshot.
            // A forecast for another place (a moved current location) is not one.
            let previous = cached
                .iter()
                .position(|weather| {
                    weather.id == location.id
                        && weather.latitude == location.latitude
                        && weather.longitude == location.longitude
                })
                .map(|index| cached.swap_remove(index));
            weather::cached_or_fetch(location, previous, now, async {
                // Service unit fixtures never contact live forecast providers.
                if cfg!(test) {
                    anyhow::bail!("Forecast provider disabled in unit fixture")
                } else {
                    tokio::time::timeout(Duration::from_secs(15), weather::fetch(location))
                        .await
                        .context("Forecast request timed out")?
                }
            })
        }))
        .await;
        let primary = forecasts
            .iter()
            .find(|weather| weather.home)
            .or_else(|| forecasts.first())
            .cloned()
            .unwrap_or_default();
        let fetched = weather::fetched(&before, &forecasts);
        {
            let mut data = self.data.write().await;
            data.weather = primary;
            data.weather_locations = forecasts;
        }
        if let (Some(store), false) = (&self.location_store, fetched.is_empty())
            && let Outcome::NotSaved(failure, _) | Outcome::Unavailable(failure) =
                store.save_forecasts(fetched).await
        {
            tracing::warn!(cause = %failure.cause, "forecast not saved");
        }
    }

    pub(crate) async fn add_city(
        self: &Arc<Self>,
        place: crate::location_place::Place,
        revision: u64,
    ) -> Result<String> {
        let added = self
            .change_catalog(|catalog| catalog.add(place, revision))
            .await;
        self.publish_state(None).await;
        let id = added?;
        self.request_refresh().await;
        Ok(id)
    }
    pub(crate) async fn remove_city(&self, id: &str, revision: u64) -> Result<()> {
        let removed = self
            .change_catalog(|catalog| Ok((catalog.remove(id, revision)?, ())))
            .await;
        if removed.is_ok() {
            self.data
                .write()
                .await
                .weather_locations
                .retain(|w| w.id != id);
        }
        self.publish_state(None).await;
        removed
    }

    /// Why saved cities cannot be changed right now, if they cannot.
    fn catalog_unavailable(&self, data: &ActivityData) -> Option<Failure> {
        data.catalog_failure
            .clone()
            .or_else(|| self.location_store.as_ref()?.unavailable())
    }

    /// While saved cities cannot be changed, try to bring the store back (it
    /// limits how often) and take its catalog. True if it came back.
    async fn recover_catalog(&self) -> bool {
        let Some(store) = &self.location_store else {
            return false;
        };
        if self.catalog_unavailable(&*self.data.read().await).is_none() {
            return false;
        }
        let Ok(catalog) = store.recover().await else {
            return false;
        };
        let mut data = self.data.write().await;
        data.catalog = Some(catalog);
        data.catalog_failure = None;
        true
    }

    /// Change the saved cities and save the result. Whatever happens, the
    /// catalog kept is what the store holds; the caller publishes it.
    async fn change_catalog<T>(
        &self,
        change: impl FnOnce(&Catalog) -> Result<(Catalog, T)>,
    ) -> Result<T> {
        let _guard = self.refresh_guard.lock().await;
        self.recover_catalog().await;
        let (next, value) = {
            let data = self.data.read().await;
            if let Some(failure) = self.catalog_unavailable(&data) {
                return Err(city_not_saved(&failure, Some(Cause::Unavailable)));
            }
            let catalog = data.catalog.as_ref().ok_or_else(no_city_store)?;
            let (next, value) = change(catalog)?;
            if next == *catalog {
                return Ok(value);
            }
            (next, value)
        };
        let Some(store) = &self.location_store else {
            return Err(no_city_store());
        };
        let outcome = store.save_catalog(next.clone()).await;
        let mut data = self.data.write().await;
        let (failure, cause) = match outcome {
            Outcome::Saved => {
                data.catalog = Some(next);
                return Ok(value);
            }
            Outcome::NotSaved(failure, durable) => {
                data.catalog = Some(durable);
                (failure, None)
            }
            // Whether it landed is unknown until the store is back.
            Outcome::Unavailable(failure) => {
                data.catalog_failure = Some(failure.clone());
                (failure, Some(Cause::Unconfirmed))
            }
        };
        Err(city_not_saved(&failure, cause))
    }

    pub(crate) async fn query_range(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
    ) -> Result<ActivityRange> {
        self.query_range_in_timezone(from_unix_ms, to_unix_ms, Local)
            .await
    }

    async fn query_range_in_timezone<T: TimeZone>(
        &self,
        from_unix_ms: i64,
        to_unix_ms: i64,
        timezone: T,
    ) -> Result<ActivityRange> {
        let range = super::day::QueryRange::new(from_unix_ms, to_unix_ms, &timezone)?;
        let data = self.data.read().await;
        let snapshot = data.readable_agenda()?;
        let imported: HashMap<_, _> = data
            .events_by_source
            .values()
            .flatten()
            .map(|event| (super::agenda_adapter::imported_id(event), event))
            .collect();
        let mut items = snapshot.items.clone();
        items.extend(
            imported
                .values()
                .map(|event| super::agenda_adapter::imported(event))
                .collect::<Result<Vec<_>>>()?,
        );
        let today = chrono::Utc::now().with_timezone(&timezone).date_naive();
        let projection = super::agenda_projection::Projection {
            today,
            zone: timezone,
        };
        let catalog = super::agenda::Catalog::new(items, &projection);
        let items = &catalog.items;
        let mut days = std::collections::BTreeMap::new();
        let mut ids = BTreeSet::new();
        for day in std::iter::successors(Some(range.first), |d| d.succ_opt())
            .take_while(|d| *d <= range.last)
        {
            let mut membership = super::model::ActivityDay::default();
            for item in catalog.on_day(day, projection.bounds(day)) {
                ids.insert(item.id.clone());
                match item.kind {
                    super::agenda_store::model::ItemKind::Event => membership.event_ids.push(
                        imported
                            .get(&item.id)
                            .map_or_else(|| item.id.clone(), |event| event.id.clone()),
                    ),
                    super::agenda_store::model::ItemKind::Task => {
                        membership.todo_ids.push(item.id.clone())
                    }
                }
            }
            membership.event_ids.sort();
            membership.todo_ids.sort();
            days.insert(day.to_string(), membership);
        }
        let mut events = items
            .iter()
            .filter(|i| ids.contains(&i.id))
            .filter_map(|i| {
                if let Some(event) = imported.get(&i.id) {
                    Some((*event).clone())
                } else {
                    super::agenda_adapter::legacy_event(i, &projection)
                }
            })
            .collect::<Vec<_>>();
        events.sort_by(chronological);
        let todos = items
            .iter()
            .filter(|i| ids.contains(&i.id))
            .filter_map(super::agenda_adapter::todo)
            .collect::<Vec<_>>();
        let busy_dates = days
            .iter()
            .filter(|(_, day)| !day.event_ids.is_empty() || !day.todo_ids.is_empty())
            .map(|(date, _)| date.clone())
            .collect();
        Ok(ActivityRange {
            from_unix_ms,
            to_unix_ms,
            events,
            todos,
            busy_dates,
            days,
            local_date: today.to_string(),
        })
    }

    async fn publish_state(&self, error: Option<String>) {
        let _publication = self.publication_guard.lock().await;
        let agenda = self.agenda_info().await;
        let data = self.data.read().await;
        let now = unix_ms();
        let events = data.events_by_source.values().flatten();
        let mut next_event = events
            .clone()
            .filter(|event| event.end_unix_ms >= now)
            .min_by_key(|event| event.start_unix_ms)
            .cloned();
        let local_event_count = data.agenda_snapshot.as_ref().map_or(0, |s| {
            s.items
                .iter()
                .filter(|i| i.kind == super::agenda_store::model::ItemKind::Event)
                .count()
        });
        let event_count = events.count().saturating_add(local_event_count);
        if let Some(info) = &agenda
            && let (Ok(today), Ok(zone)) = (
                super::agenda_projection::date(&info.today),
                info.timezone.parse::<chrono_tz::Tz>(),
            )
            && let Some(snapshot) = &data.agenda_snapshot
        {
            let p = super::agenda_projection::Projection { today, zone };
            let local_next = snapshot
                .items
                .iter()
                .filter(|item| {
                    item.kind == super::agenda_store::model::ItemKind::Event
                        && p.membership(&item.schedule).is_some()
                })
                .filter_map(|item| super::agenda_adapter::legacy_event(item, &p))
                .filter(|event| event.end_unix_ms >= now)
                .min_by(chronological);
            next_event = next_event
                .into_iter()
                .chain(local_next)
                .min_by(chronological);
        }
        let sources: Vec<ActivitySourceState> = data
            .config
            .calendar_sources
            .iter()
            .map(|source| {
                data.source_states
                    .get(&source.id)
                    .cloned()
                    .unwrap_or_else(|| ActivitySourceState {
                        id: source.id.clone(),
                        name: source.display_name().into(),
                        kind: source.kind.clone(),
                        ..ActivitySourceState::default()
                    })
            })
            .collect();
        let world_clocks = data
            .config
            .world_clocks
            .iter()
            .filter_map(|clock| clock_now(&clock.timezone, &clock.label).ok())
            .collect();
        let catalog = data.catalog.clone();
        let last_logged = data.last_known.clone();
        let cities_unavailable = self.catalog_unavailable(&data).is_some();
        let error = data.todo_error.clone().or(error).or_else(|| {
            sources
                .iter()
                .find_map(|source: &ActivitySourceState| source.error.clone())
        });
        let mut state = ActivityState {
            available: true,
            syncing: false,
            event_count: event_count.try_into().unwrap_or(u32::MAX),
            incomplete_todo_count: data.incomplete_todo_count(),
            next_event,
            agenda,
            sources,
            world_clocks,
            locations: Vec::new(),
            location_catalog: catalog
                .as_ref()
                .map(|c| bar_api::activity::location::CatalogInfo {
                    revision: c.revision,
                    writable: !cities_unavailable,
                    status: cities_unavailable.then(|| CITIES_UNAVAILABLE.into()),
                }),
            lunar: super::astronomy::lunar(now),
            subsolar: None,
            // Presentation projects astronomy and labels once, in place, after routing.
            weather: data.weather.clone(),
            weather_locations: data.weather_locations.clone(),
            error,
        };
        drop(data);
        let mut local = self.state.read(|s| s.timezone.clone()).await;
        // With the location service unreadable and nothing accepted this run,
        // the log still knows where the user last was.
        let last_known = local.location_error.is_some() && local.accepted_location.is_none();
        if last_known {
            local.accepted_location = last_logged.as_ref().map(|entry| entry.accepted());
            local.location_control = None;
        }
        if let Some(catalog) = catalog {
            state.locations = catalog.project(&state.weather_locations, chrono::Utc::now());
            for location in &mut state.locations {
                location.lunar = state.lunar.clone();
            }
            super::locations::resolve_current(&mut state.locations, &local, chrono::Utc::now());
            if local.location_error.is_some()
                && let Some(row) = state.locations.iter_mut().find(|row| row.current)
            {
                row.location_mode = Some("last_known".into());
            }
            super::locations::attach_current_weather(
                &mut state.locations,
                &state.weather_locations,
            );
        } else {
            state.locations = super::locations::project(&state, &local);
        }
        // Nothing accepted and nothing logged: the user is taken to be at Home.
        super::locations::assume_home(&mut state.locations);
        // The bar's forecast is where the user is, when that is known.
        if let Some(weather) = state
            .locations
            .iter()
            .find(|row| row.current)
            .and_then(|row| row.weather.as_ref())
            .filter(|weather| weather.available)
        {
            state.weather = weather.clone();
        }
        super::presentation::update(&mut state, chrono::Utc::now());
        self.state.update_activity(state).await;
    }

    /// Log the accepted location when it changes. The log stays on this
    /// machine, in the private location store.
    async fn record_accepted(&self) {
        let Some(store) = &self.location_store else {
            return;
        };
        let local = self.state.read(|s| s.timezone.clone()).await;
        let mode = local
            .location_control
            .as_ref()
            .map(|c| if c.manual { "manual" } else { "automatic" });
        let Some(entry) = local
            .accepted_location
            .as_ref()
            .and_then(|fix| super::location_store::LoggedLocation::from_accepted(fix, mode))
        else {
            return;
        };
        let unchanged = self
            .data
            .read()
            .await
            .last_known
            .as_ref()
            .is_some_and(|last| {
                last.accepted_unix_ms == entry.accepted_unix_ms
                    && last.timezone == entry.timezone
                    && last.latitude == entry.latitude
                    && last.longitude == entry.longitude
            });
        if unchanged {
            return;
        }
        match store.record_location(entry.clone()).await {
            Outcome::Saved => self.data.write().await.last_known = Some(entry),
            Outcome::NotSaved(failure, _) | Outcome::Unavailable(failure) => {
                tracing::warn!(cause = %failure.cause, "accepted location not logged");
            }
        }
    }

    /// The forecast set: weather-enabled saved cities, plus the current
    /// location when it resolves to none of them.
    async fn forecast_configs(&self) -> Option<Vec<super::config::WeatherConfig>> {
        let local = self.state.read(|s| s.timezone.clone()).await;
        let data = self.data.read().await;
        let catalog = data.catalog.as_ref()?;
        let now = chrono::Utc::now();
        let mut rows = catalog.project(&[], now);
        super::locations::resolve_current(&mut rows, &local, now);
        let mut configs = catalog.weather_configs();
        configs.extend(super::locations::current_forecast(&rows));
        Some(configs)
    }

    /// Whether the current location needs a forecast that was never fetched.
    async fn current_forecast_missing(&self) -> bool {
        let Some(configs) = self.forecast_configs().await else {
            return false;
        };
        let data = self.data.read().await;
        configs.iter().any(|config| {
            !data.weather_locations.iter().any(|weather| {
                weather.id == config.id
                    && weather.latitude == config.latitude
                    && weather.longitude == config.longitude
            })
        })
    }
}

// Compare civil wall time with monotonic elapsed time. A clock step (or resume
// on systems whose monotonic clock pauses in sleep) must invalidate open views,
// not merely wait for the next pre-step minute timer. No persisted dates change.
fn clock_shifted(
    previous: chrono::DateTime<chrono::Utc>,
    elapsed: Duration,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    let Ok(elapsed) = chrono::Duration::from_std(elapsed) else {
        return true;
    };
    let Some(expected) = previous.checked_add_signed(elapsed) else {
        return true;
    };
    (now - expected).num_milliseconds().unsigned_abs() > 250
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the file with the to-dos from before the store is JSON"
)]
mod tests {
    use tempfile::tempdir;

    use crate::state::StateStore;
    use bar_api::activity::agenda::{ItemKind, NewItem, Schedule};

    use super::ActivityService;

    #[tokio::test]
    async fn clock_publication_preserves_provider_outcomes_and_catalog_identity() {
        use chrono::TimeZone;
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        let mut initial = service.state.read(|s| s.activity.clone()).await;
        initial.error = Some("Provider unavailable".into());
        initial.syncing = true;
        let ids: Vec<_> = initial.locations.iter().map(|l| l.id.clone()).collect();
        let catalog = initial.location_catalog.clone();
        service.state.update_activity(initial).await;
        service
            .publish_clock(chrono::Utc.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap())
            .await;
        let published = service.state.read(|s| s.activity.clone()).await;
        assert_eq!(published.error.as_deref(), Some("Provider unavailable"));
        assert!(published.syncing);
        assert_eq!(published.location_catalog, catalog);
        assert_eq!(
            published
                .locations
                .iter()
                .map(|l| l.id.clone())
                .collect::<Vec<_>>(),
            ids
        );
        assert_eq!(
            published
                .locations
                .iter()
                .find(|l| l.home)
                .unwrap()
                .clock
                .clock_display
                .as_ref()
                .unwrap()
                .time,
            "03:00"
        );
    }
    #[test]
    fn clock_step_detection_ignores_elapsed_time_but_catches_forward_and_backward_steps() {
        let previous = chrono::DateTime::parse_from_rfc3339("2026-10-27T23:59:59Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let elapsed = std::time::Duration::from_secs(2);
        assert!(!super::clock_shifted(
            previous,
            elapsed,
            previous + chrono::Duration::seconds(2)
        ));
        assert!(super::clock_shifted(
            previous,
            elapsed,
            previous + chrono::Duration::days(1)
        ));
        assert!(super::clock_shifted(
            previous,
            elapsed,
            previous - chrono::Duration::hours(1)
        ));
    }
    #[tokio::test]
    async fn actual_resume_stream_republishes_projection_without_provider_or_store_writes() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        service
            .create_todo("Keep endpoint".into(), None, Some("2030-10-30".into()), 0)
            .await
            .unwrap();
        let mut events = service.state.changes(&[crate::stream::ACTIVITY]);
        let monitor = tokio::spawn(std::sync::Arc::clone(&service).monitor_sources());
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                events.next().await;
                if !service.state.read(|s| s.activity.syncing).await {
                    break;
                }
            }
        })
        .await
        .unwrap();
        let before = service.data_snapshot_for_test().await;
        let mut stale = service.state.read(|s| s.activity.clone()).await;
        stale.agenda.as_mut().unwrap().today = "1900-01-01".into();
        service.state.update_activity(stale).await;
        service.state.record_resume().await;
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                events.next().await;
                if service
                    .state
                    .read(|s| s.activity.agenda.as_ref().unwrap().today != "1900-01-01")
                    .await
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        let after = service.data_snapshot_for_test().await;
        assert_eq!(before.catalog_revision, after.catalog_revision);
        assert_eq!(before.items, after.items);
        monitor.abort();
        let _ = monitor.await;
        service.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn explicit_receipt_reconciles_committed_but_unpublished_outcome_and_cache_gaps() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        let store = service.data.read().await.agenda_store.clone().unwrap();
        let item = |title| NewItem::new(ItemKind::Task, title);
        // Simulate a completion lost after durable worker commit, before service
        // publication. Receipt recovery is a read, never mutation replay.
        let committed = store
            .create("unpublished".into(), item("Recovered"))
            .await
            .unwrap();
        assert!(
            service
                .data
                .read()
                .await
                .agenda_snapshot
                .as_ref()
                .unwrap()
                .items
                .is_empty()
        );
        let receipt = service.agenda_receipt("unpublished".into()).await.unwrap();
        assert_eq!(receipt.as_ref(), Some(&committed));
        assert_eq!(
            service
                .data
                .read()
                .await
                .agenda_snapshot
                .as_ref()
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            service
                .state
                .read(|s| s.activity.incomplete_todo_count)
                .await,
            1
        );
        let second = store
            .create("second-unpublished".into(), item("Also recovered"))
            .await
            .unwrap();
        let third = service
            .agenda_create("third".into(), item("Normal mutation"))
            .await
            .unwrap();
        assert!(third.catalog_revision > second.catalog_revision);
        assert_eq!(
            service
                .data
                .read()
                .await
                .agenda_snapshot
                .as_ref()
                .unwrap()
                .items
                .len(),
            3,
            "revision gap reloads complete accepted snapshot"
        );
        assert_eq!(
            service
                .state
                .read(|s| s.activity.incomplete_todo_count)
                .await,
            3
        );
        let completed_id = committed.item.as_ref().unwrap().id.clone();
        service.complete_todo(&completed_id, true).await.unwrap();
        assert_eq!(
            service
                .state
                .read(|s| s.activity.incomplete_todo_count)
                .await,
            2
        );
        let accepted = service.data.read().await.agenda_snapshot.clone().unwrap();
        let historical = service.agenda_receipt("unpublished".into()).await.unwrap();
        assert_eq!(historical.as_ref(), Some(&committed));
        let current = service.data.read().await.agenda_snapshot.clone().unwrap();
        assert_eq!(
            current.items, accepted.items,
            "old receipts cannot roll back completion or other records"
        );
        assert_eq!(current.catalog_revision, accepted.catalog_revision);
        assert_eq!(
            service
                .state
                .read(|s| s.activity.incomplete_todo_count)
                .await,
            2
        );
        service.delete_todo(&second.item.unwrap().id).await.unwrap();
        assert_eq!(
            service
                .state
                .read(|s| s.activity.incomplete_todo_count)
                .await,
            1
        );
        service.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn midnight_timezone_and_resume_refresh_projection_without_stored_endpoint_writes() {
        use chrono::TimeZone;
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                timezone: "UTC".into(),
                ..Default::default()
            })
            .await;
        service
            .create_todo("End only".into(), None, Some("2026-10-30".into()), 0)
            .await
            .unwrap();
        let before = service.data_snapshot_for_test().await;
        assert!(before.items[0].schedule.start_date.is_none());
        service
            .publish_clock(
                chrono::Utc
                    .with_ymd_and_hms(2026, 10, 27, 23, 59, 0)
                    .unwrap(),
            )
            .await;
        assert_eq!(
            service
                .state
                .read(|s| s.activity.agenda.as_ref().unwrap().today.clone())
                .await,
            "2026-10-27"
        );
        service
            .publish_clock(chrono::Utc.with_ymd_and_hms(2026, 10, 28, 0, 0, 0).unwrap())
            .await;
        assert_eq!(
            service
                .state
                .read(|s| s.activity.agenda.as_ref().unwrap().today.clone())
                .await,
            "2026-10-28"
        );
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                timezone: "Asia/Tokyo".into(),
                ..Default::default()
            })
            .await;
        service
            .publish_clock(
                chrono::Utc
                    .with_ymd_and_hms(2026, 10, 28, 23, 30, 0)
                    .unwrap(),
            )
            .await;
        let info = service
            .state
            .read(|s| s.activity.agenda.clone().unwrap())
            .await;
        assert_eq!(info.today, "2026-10-29");
        assert_eq!(info.timezone, "Asia/Tokyo");
        let after = service.data_snapshot_for_test().await;
        assert_eq!(after.catalog_revision, before.catalog_revision);
        assert_eq!(after.items, before.items);
        service.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn city_catalog_survives_bad_config_and_corruption_never_moves_home() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        let mut place = crate::activity::locations::home_place();
        place.name = "Haarlem".into();
        place.latitude = 52.38;
        place.longitude = 4.64;
        let id = service.add_city(place, 1).await.unwrap();
        // The store has one owner: release it as a restart would.
        {
            let _guard = service.refresh_guard.lock().await;
        }
        service.shutdown().await.unwrap();
        std::fs::write(directory.path().join("activity.json"), b"bad-calendar-json").unwrap();
        let reopened = service_in(&directory).await;
        assert!(
            reopened
                .state
                .read(|s| s.activity.locations.iter().any(|c| c.id == id))
                .await
        );
        reopened.remove_city(&id, 2).await.unwrap();
        reopened.shutdown().await.unwrap();
        let database = directory.path().join("locations/locations.db");
        std::fs::write(&database, b"broken").unwrap();
        let _ = std::fs::remove_file(database.with_extension("db-wal"));
        let broken = service_in(&directory).await;
        let snapshot = broken.state.read(|s| s.activity.clone()).await;
        let home = snapshot.locations.iter().find(|c| c.home).unwrap();
        assert_eq!(home.clock.label, "Amsterdam");
        assert_eq!(home.clock.timezone, "Europe/Amsterdam");
        assert!(!snapshot.location_catalog.unwrap().writable);
        assert!(
            broken
                .add_city(crate::activity::locations::home_place(), 1)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn timezone_changes_publish_while_a_provider_refresh_is_stuck() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        // A refresh that cannot finish, as with a provider that never answers.
        let stuck = service.todo_guard.lock().await;
        let monitor = tokio::spawn(std::sync::Arc::clone(&service).monitor_sources());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Amsterdam".into(),
                accepted_location: Some(crate::model::AcceptedLocation {
                    timezone: "Europe/Amsterdam".into(),
                    latitude: 52.37,
                    longitude: 4.9,
                    verified_at: 1.0,
                    source: crate::model::LocationSource::Ip,
                    accuracy_meters: None,
                }),
                ..Default::default()
            })
            .await;
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !service
                .state
                .read(|s| s.activity.locations.iter().any(|l| l.current))
                .await
            {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the timezone event published without waiting for the refresh");
        drop(stuck);
        monitor.abort();
        let _ = monitor.await;
    }

    #[tokio::test]
    async fn an_unreadable_location_service_shows_the_last_logged_location() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        let accepted = crate::model::AcceptedLocation {
            timezone: "Europe/Dublin".into(),
            latitude: 51.8985,
            longitude: -8.4756,
            verified_at: (crate::time::unix_ms_i64() - 3 * 3_600_000) as f64 / 1000.0,
            source: crate::model::LocationSource::Ip,
            accuracy_meters: Some(5_000.0),
        };
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Dublin".into(),
                accepted_location: Some(accepted.clone()),
                ..Default::default()
            })
            .await;
        service.record_accepted().await;
        service.record_accepted().await;
        service.shutdown().await.unwrap();
        // After a restart the authority cannot be read and has said nothing.
        let restarted = service_in(&directory).await;
        restarted
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Dublin".into(),
                location_error: Some("Location service is not running".into()),
                ..Default::default()
            })
            .await;
        restarted.publish_state(None).await;
        let current = restarted
            .state
            .read(|s| s.activity.locations.iter().find(|l| l.current).cloned())
            .await
            .expect("the last known location is shown");
        assert_eq!(current.latitude, accepted.latitude);
        assert_eq!(current.location_mode.as_deref(), Some("last_known"));
        let detail = current.location_detail.unwrap();
        assert!(detail.starts_with("Last known · IP estimate"), "{detail}");
        assert!(detail.ends_with("3 h ago"), "{detail}");
        let store = restarted.location_store.clone().unwrap();
        restarted.shutdown().await.unwrap();
        drop(store);
        // The log itself survives restarts.
        let (store, _) = crate::activity::location_store::LocationStore::open(
            directory.path().join("locations"),
            None,
            crate::activity::config::ActivityConfig::default(),
        )
        .await
        .unwrap();
        assert!(store.last_location().await.unwrap().is_some());
    }

    #[tokio::test]
    async fn an_unknown_location_is_assumed_to_be_home() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        // No accepted location, nothing logged, and the authority unreadable.
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Dublin".into(),
                location_error: Some("Location service is not running".into()),
                ..Default::default()
            })
            .await;
        service.publish_state(None).await;
        let current = service
            .state
            .read(|s| s.activity.locations.iter().find(|l| l.current).cloned())
            .await
            .expect("Home stands in for an unknown location");
        assert!(current.home);
        assert_eq!(current.location_mode.as_deref(), Some("assumed"));
        assert_eq!(
            current.location_detail.as_deref(),
            Some("Assumed at Home · current location not known")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn the_last_forecast_survives_a_restart_until_it_expires() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        let store = service.location_store.clone().unwrap();
        let now = crate::time::unix_ms_i64();
        let reading = |updated: i64| crate::activity::model::WeatherState {
            id: crate::activity::catalog::HOME.into(),
            home: true,
            available: true,
            timezone: "Europe/Amsterdam".into(),
            latitude: 52.3676,
            longitude: 4.9041,
            temperature_c: 7.5,
            updated_unix_ms: updated,
            ..Default::default()
        };
        assert_eq!(
            store.save_forecasts(vec![reading(now - 600_000)]).await,
            crate::activity::location_store::Outcome::Saved
        );
        service.shutdown().await.unwrap();
        // The provider is unreachable in unit fixtures: this is a cold start.
        let restarted = service_in(&directory).await;
        let weather = restarted.state.read(|s| s.activity.weather.clone()).await;
        assert!(weather.available);
        assert_eq!(weather.temperature_c, 7.5);
        assert_eq!(weather.updated_unix_ms, now - 600_000);
        let home = restarted
            .state
            .read(|s| s.activity.locations.iter().find(|l| l.home).cloned())
            .await
            .unwrap();
        assert_eq!(home.weather.unwrap().temperature_c, 7.5);
        let store = restarted.location_store.clone().unwrap();
        assert_eq!(
            store
                .save_forecasts(vec![reading(now - 7 * 3_600_000)])
                .await,
            crate::activity::location_store::Outcome::Saved
        );
        restarted.shutdown().await.unwrap();
        let expired = service_in(&directory).await;
        assert!(!expired.state.read(|s| s.activity.weather.available).await);
        expired.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unsaved_current_location_is_forecast_and_leads_the_bar() {
        use crate::activity::locations::CURRENT;
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Dublin".into(),
                accepted_location: Some(crate::model::AcceptedLocation {
                    timezone: "Europe/Dublin".into(),
                    latitude: 51.8985,
                    longitude: -8.4756,
                    verified_at: 1.0,
                    source: crate::model::LocationSource::Ip,
                    accuracy_meters: Some(5_000.0),
                }),
                ..Default::default()
            })
            .await;
        assert!(service.current_forecast_missing().await);
        let configs = service.forecast_configs().await.unwrap();
        assert_eq!(configs.len(), 2, "Home and the current location");
        service
            .refresh_weather(&crate::activity::config::ActivityConfig::default())
            .await;
        assert!(!service.current_forecast_missing().await, "attempted once");
        service.publish_state(None).await;
        let activity = service.state.read(|s| s.activity.clone()).await;
        let current = activity.locations.iter().find(|l| l.current).unwrap();
        assert_eq!(current.id, CURRENT);
        assert!(current.has_weather);
        assert!(
            activity.weather.home,
            "Home while the current forecast is unavailable"
        );
        // Once it has a reading, the bar follows the current location.
        {
            let mut data = service.data.write().await;
            let weather = data
                .weather_locations
                .iter_mut()
                .find(|w| w.id == CURRENT)
                .unwrap();
            weather.available = true;
            weather.temperature_c = 11.0;
        }
        service.publish_state(None).await;
        let activity = service.state.read(|s| s.activity.clone()).await;
        assert_eq!(activity.weather.id, CURRENT);
        assert_eq!(activity.weather.temperature_c, 11.0);
    }

    async fn service_in(directory: &tempfile::TempDir) -> std::sync::Arc<ActivityService> {
        ActivityService::with_paths(
            StateStore::default(),
            directory.path().join("activity.json"),
            directory.path().join("todos.json"),
        )
        .await
    }

    #[tokio::test]
    async fn only_user_requested_refreshes_publish_syncing() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        service.refresh().await;
        let revision = || {
            service.state.read(|s| {
                (
                    s.publications[crate::stream::ACTIVITY].revision,
                    s.activity.syncing,
                )
            })
        };
        let (before, _) = revision().await;
        service.refresh().await;
        let (after, syncing) = revision().await;
        assert!(!syncing);
        assert!(
            after - before <= 1,
            "a background refresh must not publish syncing on and off ({before} -> {after})"
        );

        service.request_refresh().await;
        assert!(revision().await.1, "a requested refresh shows progress");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while revision().await.1 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn failed_todo_storage_blocks_mutations_and_recovers_without_data_loss() {
        for unreadable in [false, true] {
            let directory = tempdir().unwrap();
            let path = directory.path().join("todos.json");
            let original = b"[{\"id\":\"recoverable-task\",\"title\":\"Important\"}";
            if unreadable {
                // A directory gives a deterministic read error even as root.
                std::fs::create_dir(&path).unwrap();
            } else {
                std::fs::write(&path, original).unwrap();
            }
            let service = service_in(&directory).await;
            let state = &service.state;
            assert!(state.snapshot().await.activity.error.is_some());
            assert!(
                service
                    .create_todo("New".into(), None, None, 0)
                    .await
                    .is_err()
            );
            assert!(
                service
                    .complete_todo("recoverable-task", true)
                    .await
                    .is_err()
            );
            assert!(service.delete_todo("recoverable-task").await.is_err());
            service.refresh().await;
            assert!(state.snapshot().await.activity.error.is_some());
            if unreadable {
                assert!(path.is_dir());
                std::fs::remove_dir(&path).unwrap();
            } else {
                assert_eq!(std::fs::read(&path).unwrap(), original);
            }

            let recovered = serde_json::json!([{
                "id": "recoverable-task", "source_id": "local", "title": "Important",
                "completed": false, "priority": 0, "due_unix_ms": null, "due_date": null,
                "created_unix_ms": 1, "completed_unix_ms": null
            }]);
            std::fs::write(&path, recovered.to_string()).unwrap();
            if unreadable {
                service.refresh().await; // Automatic recovery, without restart.
                assert!(state.snapshot().await.activity.error.is_none());
            }
            // Mutation also retries a failed load and preserves recovered data.
            service
                .create_todo("New".into(), None, None, 0)
                .await
                .unwrap();
            let store = service.data.read().await.agenda_store.clone().unwrap();
            let stored = store.snapshot().await.unwrap();
            assert_eq!(stored.items.len(), 2);
            assert!(stored.items.iter().any(|i| i.id == "recoverable-task"));
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                recovered.to_string()
            );
            assert!(state.snapshot().await.activity.error.is_none());

            // A failed database owner never publishes an unconfirmed mutation.
            let before = state.snapshot().await.activity;
            let accepted = service.data.read().await.agenda_snapshot.clone().unwrap();
            store.shutdown().await.unwrap();
            assert!(
                service
                    .create_todo("Lost".into(), None, None, 0)
                    .await
                    .is_err()
            );
            assert!(
                service
                    .complete_todo("recoverable-task", true)
                    .await
                    .is_err()
            );
            assert!(service.delete_todo("recoverable-task").await.is_err());
            let current = service.data.read().await.agenda_snapshot.clone().unwrap();
            assert_eq!(current.items, accepted.items);
            assert_eq!(current.catalog_revision, accepted.catalog_revision);
            assert_eq!(state.snapshot().await.activity, before);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                recovered.to_string()
            );
        }
    }

    #[tokio::test]
    async fn date_only_queries_use_local_half_open_days_including_dst_and_partial_days() {
        use chrono::{DateTime, TimeZone};
        let directory = tempdir().unwrap();
        let config = directory.path().join("activity.json");
        let todos = directory.path().join("new/todos.json");
        let service =
            ActivityService::with_paths(StateStore::default(), config.clone(), todos.clone()).await;
        let todo = service
            .create_todo("Keep me".into(), None, None, 3)
            .await
            .unwrap();
        service
            .data
            .read()
            .await
            .agenda_store
            .as_ref()
            .unwrap()
            .shutdown()
            .await
            .unwrap();
        drop(service);
        let service = ActivityService::with_paths(StateStore::default(), config, todos).await;
        // Unscheduled records persist but are list-only, never a calendar day.
        assert!(service.query_range(0, 1).await.unwrap().todos.is_empty());
        assert_eq!(
            service
                .data
                .read()
                .await
                .agenda_snapshot
                .as_ref()
                .unwrap()
                .items
                .iter()
                .filter_map(crate::activity::agenda_adapter::todo)
                .collect::<Vec<_>>(),
            vec![todo.clone()]
        );
        assert!(
            service
                .complete_todo(&todo.id, true)
                .await
                .unwrap()
                .completed
        );
        service.delete_todo(&todo.id).await.unwrap();
        assert!(service.query_range(0, 1).await.unwrap().todos.is_empty());
        const MAX_RANGE_MS: i64 = 370 * 24 * 60 * 60 * 1_000;
        for (from, to) in [
            (10, 10),
            (i64::MIN, i64::MAX),
            (i64::MIN, 0),
            (0, MAX_RANGE_MS + 1),
        ] {
            assert!(service.query_range(from, to).await.is_err());
        }
        assert!(service.query_range(0, MAX_RANGE_MS).await.is_ok());
        for (zone, from, to, date) in [
            (
                chrono_tz::Africa::Johannesburg,
                "2026-01-20T00:00:00+02:00",
                "2026-01-21T00:00:00+02:00",
                "2026-01-20",
            ),
            (
                chrono_tz::America::New_York,
                "2026-01-20T00:00:00-05:00",
                "2026-01-21T00:00:00-05:00",
                "2026-01-20",
            ),
            (
                chrono_tz::UTC,
                "2026-01-20T09:00:00Z",
                "2026-01-20T10:00:00Z",
                "2026-01-20",
            ),
            (
                chrono_tz::Europe::Berlin,
                "2026-03-29T00:00:00+01:00",
                "2026-03-30T00:00:00+02:00",
                "2026-03-29",
            ),
            (
                chrono_tz::Europe::Berlin,
                "2026-10-25T00:00:00+02:00",
                "2026-10-26T00:00:00+01:00",
                "2026-10-25",
            ),
        ] {
            let from = DateTime::parse_from_rfc3339(from)
                .unwrap()
                .timestamp_millis();
            let to = DateTime::parse_from_rfc3339(to).unwrap().timestamp_millis();
            let first = zone.timestamp_millis_opt(from).unwrap().date_naive();
            let last = zone.timestamp_millis_opt(to - 1).unwrap().date_naive();
            let mut ids = Vec::new();
            for day in [
                first.pred_opt().unwrap().to_string(),
                date.into(),
                last.succ_opt().unwrap().to_string(),
            ] {
                ids.push(
                    service
                        .agenda_create(
                            format!("day-{zone}-{day}"),
                            NewItem {
                                schedule: Schedule {
                                    start_date: Some(day.clone()),
                                    end_date: Some(day.clone()),
                                    ..Default::default()
                                },
                                ..NewItem::new(ItemKind::Task, day)
                            },
                        )
                        .await
                        .unwrap()
                        .item
                        .unwrap()
                        .id,
                );
            }
            let range = service
                .query_range_in_timezone(from, to, zone)
                .await
                .unwrap();
            assert_eq!(range.todos.len(), 1, "{zone}: {date}");
            assert_eq!(range.todos[0].id, ids[1]);
            for id in ids {
                service.delete_todo(&id).await.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn refreshes_multiple_local_calendar_sources() {
        let directory = tempdir().unwrap();
        let first = directory.path().join("first.ics");
        let second = directory.path().join("second.ics");
        let now = chrono::Utc::now();
        let today = now.date_naive();
        let first_date = today + chrono::Days::new(2);
        let second_date = today + chrono::Days::new(7);
        let end_date = second_date.succ_opt().unwrap();
        tokio::fs::write(
            &first,
            format!(concat!(
                "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:first\nSUMMARY:First\nDTSTART:{date}T090000Z\nDTEND:{date}T100000Z\nEND:VEVENT\n",
                "BEGIN:VEVENT\nUID:expired\nSUMMARY:Expired\nDTSTART:{expired_start}\nDTEND:{expired_end}\nEND:VEVENT\n",
                "BEGIN:VEVENT\nUID:ongoing\nSUMMARY:Ongoing\nDTSTART:{ongoing_start}\nDTEND:{ongoing_end}\nEND:VEVENT\nEND:VCALENDAR\n"
            ), date = first_date.format("%Y%m%d"),
               expired_start = (now - chrono::Duration::hours(2)).format("%Y%m%dT%H%M%SZ"),
               expired_end = (now - chrono::Duration::hours(1)).format("%Y%m%dT%H%M%SZ"),
               ongoing_start = (now - chrono::Duration::minutes(30)).format("%Y%m%dT%H%M%SZ"),
               ongoing_end = (now + chrono::Duration::hours(1)).format("%Y%m%dT%H%M%SZ")),
        )
        .await
        .unwrap();
        tokio::fs::write(
            &second,
            format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:second\nSUMMARY:Second\nDTSTART;VALUE=DATE:{}\nDTEND;VALUE=DATE:{}\nEND:VEVENT\nEND:VCALENDAR\n", second_date.format("%Y%m%d"), end_date.format("%Y%m%d")),
        )
        .await
        .unwrap();
        let config_path = directory.path().join("activity.json");
        tokio::fs::write(
            &config_path,
            format!(
                r##"{{"calendar_sources":[{{"id":"one","kind":"ics-file","path":"{}"}},{{"id":"two","kind":"ics-file","path":"{}"}}],"world_clocks":[{{"timezone":"Etc/UTC"}},{{"timezone":"Etc/UTC","label":"Home"}}]}}"##,
                first.display(),
                second.display()
            ),
        )
        .await
        .unwrap();
        let state = StateStore::default();
        let service = ActivityService::with_paths(
            state.clone(),
            config_path,
            directory.path().join("todos.json"),
        )
        .await;
        service.refresh().await;
        let snapshot = state.snapshot().await.activity;
        assert_eq!(snapshot.event_count, 4);
        assert_eq!(snapshot.world_clocks.len(), 2);
        assert_eq!(snapshot.world_clocks[0].city, "UTC");
        assert_eq!(snapshot.world_clocks[0].label, "UTC");
        assert_eq!(snapshot.world_clocks[0].abbreviation, "UTC");
        assert_eq!(snapshot.world_clocks[0].utc_offset_seconds, 0);
        assert_eq!(snapshot.world_clocks[1].label, "Home");
        assert_eq!(snapshot.next_event.as_ref().unwrap().title, "Ongoing");
        assert!(
            snapshot.lunar.is_some(),
            "lunar metadata does not require weather"
        );
        assert!(!snapshot.weather.available);
        assert!(snapshot.weather.solar_noon.is_none());
        assert_eq!(snapshot.sources.len(), 2);
        assert!(snapshot.sources.iter().all(|source| source.available));
        let range = service
            .query_range_in_timezone(
                first_date
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_millis(),
                end_date
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_millis(),
                chrono_tz::UTC,
            )
            .await
            .unwrap();
        assert_eq!(range.events.len(), 2);
        assert_eq!(
            range.busy_dates,
            vec![first_date.to_string(), second_date.to_string()]
        );

        // A partial write must retain the source's last good data, report its
        // failure independently, and recover when the file is valid again.
        tokio::fs::write(&first, "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:first\n")
            .await
            .unwrap();
        service.refresh().await;
        let failed = state.snapshot().await.activity;
        assert_eq!(failed.event_count, 4);
        assert!(
            failed.lunar.is_some(),
            "provider failures do not remove lunar metadata"
        );
        assert!(!failed.sources[0].available);
        assert!(failed.sources[0].error.is_some());
        assert!(failed.sources[1].available);
        assert_eq!(
            service
                .query_range(range.from_unix_ms, range.to_unix_ms)
                .await
                .unwrap()
                .events,
            range.events
        );

        tokio::fs::write(&first, "BEGIN:VCALENDAR\nEND:VCALENDAR\n")
            .await
            .unwrap();
        service.refresh().await;
        let recovered = state.snapshot().await.activity;
        assert_eq!(recovered.event_count, 1);
        assert!(recovered.sources[0].available);
        assert!(recovered.error.is_none());
    }
}

/// Saved cities when the store fails a write. `Disk` tests fail Turso's real
/// WAL I/O (its syscall backend with the next write or fsync failing);
/// `faults::arm` tests use the store's hook points.
#[cfg(test)]
mod store_recovery_tests {
    use super::{ActivityService, CITIES_UNAVAILABLE};
    use crate::{
        activity::{
            catalog::HOME,
            location_store::{
                LocationStore, Outcome,
                faults::{self, Disk, Fault, Wal},
            },
            model::WeatherState,
        },
        location_place::Place,
        state::StateStore,
    };
    use bar_api::activity::location::CatalogInfo;
    use std::{path::PathBuf, sync::Arc};
    use tempfile::{TempDir, tempdir};

    const DISK_FULL: &str = "City not saved: the disk is full. Free some space and try again.";
    const STORAGE_ERROR: &str = "City not saved: storage error. Try again.";

    async fn service_in(directory: &TempDir) -> Arc<ActivityService> {
        ActivityService::in_dir(StateStore::default(), directory.path()).await
    }

    fn root(directory: &TempDir) -> PathBuf {
        directory.path().join("locations")
    }

    fn place(name: &str, latitude: f64, longitude: f64) -> Place {
        Place {
            name: name.into(),
            latitude,
            longitude,
            ..crate::activity::locations::home_place()
        }
    }

    fn haarlem() -> Place {
        place("Haarlem", 52.38, 4.64)
    }

    fn utrecht() -> Place {
        place("Utrecht", 52.09, 5.12)
    }

    async fn published(service: &ActivityService) -> CatalogInfo {
        service
            .state
            .read(|s| s.activity.location_catalog.clone())
            .await
            .unwrap()
    }

    fn writable(revision: u64) -> CatalogInfo {
        CatalogInfo {
            revision,
            writable: true,
            status: None,
        }
    }

    fn unavailable(revision: u64) -> CatalogInfo {
        CatalogInfo {
            revision,
            writable: false,
            status: Some(CITIES_UNAVAILABLE.into()),
        }
    }

    async fn city_ids(service: &ActivityService) -> Vec<String> {
        let catalog = service.data.read().await.catalog.clone().unwrap();
        catalog.cities.into_iter().map(|city| city.id).collect()
    }

    fn store(service: &ActivityService) -> LocationStore {
        service.location_store.clone().unwrap()
    }

    /// The service's catalog is the one the store holds.
    async fn assert_durable(service: &ActivityService) {
        assert_eq!(
            Some(store(service).catalog().await.unwrap()),
            service.data.read().await.catalog.clone()
        );
    }

    async fn forecast_lost_to_a_full_disk(service: &ActivityService) {
        let reading = WeatherState {
            id: HOME.into(),
            home: true,
            updated_unix_ms: crate::time::unix_ms_i64(),
            ..Default::default()
        };
        match store(service).save_forecasts(vec![reading]).await {
            Outcome::NotSaved(failure, _) => assert!(failure.disk_full, "{}", failure.cause),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_forecast_save_lost_to_a_full_disk_leaves_add_city_working() {
        // Real, as on 2026-12-21: the forecast's WAL write fails with ENOSPC.
        let directory = tempdir().unwrap();
        let disk = Disk::install(&root(&directory));
        let service = service_in(&directory).await;
        disk.fail_next(Wal::NoSpace);
        forecast_lost_to_a_full_disk(&service).await;
        assert!(!disk.pending(), "the forecast reached the WAL");
        // Unit fixtures never fetch forecasts, so the forecast above went to the
        // store directly; the location log is written by the service itself.
        service
            .state
            .update_timezone(crate::model::TimezoneState {
                available: true,
                timezone: "Europe/Dublin".into(),
                accepted_location: Some(crate::model::AcceptedLocation {
                    timezone: "Europe/Dublin".into(),
                    latitude: 53.35,
                    longitude: -6.26,
                    verified_at: 1.0,
                    source: crate::model::LocationSource::Ip,
                    accuracy_meters: None,
                }),
                ..Default::default()
            })
            .await;
        disk.fail_next(Wal::NoSpace);
        service.record_accepted().await;
        assert!(!disk.pending(), "the location log reached the WAL");
        assert_eq!(service.data.read().await.last_known, None, "not logged");
        service.publish_state(None).await;
        assert_eq!(published(&service).await, writable(1));
        let id = service.add_city(haarlem(), 1).await.unwrap();
        assert_eq!(published(&service).await, writable(2));
        assert!(city_ids(&service).await.contains(&id));
        assert_durable(&service).await;

        // Hook: the forecast's COMMIT never runs.
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        faults::arm(&root(&directory), Fault::LostCommit);
        forecast_lost_to_a_full_disk(&service).await;
        let id = service.add_city(haarlem(), 1).await.unwrap();
        assert_eq!(published(&service).await, writable(2));
        assert!(city_ids(&service).await.contains(&id));
    }

    #[tokio::test]
    async fn a_lost_city_commit_is_not_saved_and_the_next_add_takes_the_next_revision() {
        for real in [true, false] {
            let directory = tempdir().unwrap();
            let disk = real.then(|| Disk::install(&root(&directory)));
            let service = service_in(&directory).await;
            match &disk {
                Some(disk) => disk.fail_next(Wal::NoSpace),
                None => faults::arm(&root(&directory), Fault::LostCommit),
            }
            let error = service.add_city(haarlem(), 1).await.unwrap_err();
            assert_eq!(error.to_string(), DISK_FULL);
            assert!(disk.is_none_or(|disk| !disk.pending()));
            assert_eq!(published(&service).await, writable(1), "real: {real}");
            assert_eq!(city_ids(&service).await, [HOME]);
            assert_durable(&service).await;
            let id = service.add_city(haarlem(), 1).await.unwrap();
            assert_eq!(id, "city:1");
            assert_eq!(published(&service).await, writable(2));
            assert_eq!(city_ids(&service).await, [HOME, "city:1"]);
            assert_durable(&service).await;
            // Validation and stale-revision messages are as they were.
            assert_eq!(
                service
                    .add_city(utrecht(), 1)
                    .await
                    .unwrap_err()
                    .to_string(),
                "City list changed; refresh before saving"
            );
        }
    }

    #[tokio::test]
    async fn a_city_commit_that_landed_but_reported_failure_is_saved() {
        for real in [true, false] {
            let directory = tempdir().unwrap();
            let disk = real.then(|| Disk::install(&root(&directory)));
            let service = service_in(&directory).await;
            match &disk {
                Some(disk) => disk.fail_next(Wal::SyncFails),
                None => faults::arm(&root(&directory), Fault::LandedCommit),
            }
            let id = service.add_city(haarlem(), 1).await.unwrap();
            assert!(disk.is_none_or(|disk| !disk.pending()));
            assert_eq!(published(&service).await, writable(2), "real: {real}");
            assert!(city_ids(&service).await.contains(&id));
            assert_durable(&service).await;
        }
    }

    #[tokio::test]
    async fn a_store_that_cannot_reopen_says_so_and_comes_back_on_the_refresh_tick() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        faults::arm(&root(&directory), Fault::LostCommit);
        faults::arm(&root(&directory), Fault::Reopen);
        let error = service.add_city(haarlem(), 1).await.unwrap_err();
        assert_eq!(error.to_string(), STORAGE_ERROR);
        assert_eq!(published(&service).await, unavailable(1));
        let activity = service.state.read(|s| s.activity.clone()).await;
        assert_eq!(
            activity.location_catalog.unwrap().status.as_deref(),
            Some(CITIES_UNAVAILABLE)
        );
        assert_eq!(activity.error, None, "the cause is not shown");
        // A reopen would succeed now: these show that none is tried within
        // ten seconds of the last.
        assert_eq!(
            service
                .add_city(haarlem(), 1)
                .await
                .unwrap_err()
                .to_string(),
            STORAGE_ERROR
        );
        service.refresh().await;
        assert_eq!(published(&service).await, unavailable(1));
        store(&service).expire_retry().await;
        service.refresh().await;
        assert_eq!(published(&service).await, writable(1));
        let activity = service.state.read(|s| s.activity.clone()).await;
        assert_eq!(activity.location_catalog.unwrap().status, None);
        service.add_city(haarlem(), 1).await.unwrap();
        assert_eq!(published(&service).await, writable(2));
    }

    #[tokio::test]
    async fn a_resync_shows_a_save_that_landed_and_still_refuses_a_stale_revision() {
        let directory = tempdir().unwrap();
        let service = service_in(&directory).await;
        faults::arm(&root(&directory), Fault::LandedCommit);
        faults::arm(&root(&directory), Fault::Reopen);
        let error = service.add_city(haarlem(), 1).await.unwrap_err();
        assert_eq!(error.to_string(), STORAGE_ERROR);
        // Whether it landed is unknown, so nothing may change meanwhile.
        assert_eq!(published(&service).await, unavailable(1));
        store(&service).expire_retry().await;
        service.refresh().await;
        assert_eq!(published(&service).await, writable(2), "it had landed");
        assert_eq!(city_ids(&service).await, [HOME, "city:1"]);
        assert_eq!(
            service
                .add_city(utrecht(), 1)
                .await
                .unwrap_err()
                .to_string(),
            "City list changed; refresh before saving"
        );
        assert_eq!(service.add_city(utrecht(), 2).await.unwrap(), "city:2");
        assert_eq!(published(&service).await, writable(3));
    }

    #[tokio::test]
    async fn a_store_that_fails_to_open_at_startup_recovers() {
        let directory = tempdir().unwrap();
        // Real: the previous owner still holds the store when this one starts.
        let (previous, home) = LocationStore::open(root(&directory), None, Default::default())
            .await
            .unwrap();
        let service = service_in(&directory).await;
        assert_eq!(published(&service).await, unavailable(1));
        assert_eq!(city_ids(&service).await, [HOME], "the protected Home");
        assert_eq!(
            service
                .add_city(haarlem(), 1)
                .await
                .unwrap_err()
                .to_string(),
            STORAGE_ERROR
        );
        let (saved, _) = home.add(utrecht(), 1).unwrap();
        assert_eq!(previous.save_catalog(saved).await, Outcome::Saved);
        previous.shutdown().await.unwrap();
        store(&service).expire_retry().await;
        service.refresh().await;
        assert_eq!(published(&service).await, writable(2));
        assert_eq!(city_ids(&service).await, [HOME, "city:1"]);
        assert_eq!(service.add_city(haarlem(), 2).await.unwrap(), "city:2");
        assert_durable(&service).await;
    }
}
