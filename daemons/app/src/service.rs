use std::{
    collections::HashMap,
    future::Future,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use app_api::kept::Kept;
use shelllist_daemon_core::{
    field_name,
    persistence::Persistence,
    socket::{FieldName, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{refuse, say};
use tokio::{
    sync::{Mutex, Notify, RwLock, Semaphore, broadcast, watch},
    time,
};

use crate::{
    catalog::{Catalog, CatalogEntry},
    config::Config,
    history::{History, now_milliseconds},
    hyprland::Snapshot,
    model::{
        ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
    },
    persistence::Databases,
    rates::{ACTIVE_READING, BACKGROUND_READING, DEMAND, Rate},
    resources::{ResourceSampler, ResourceSnapshot},
    settings::{ApplicationSettings, SettingsStore},
};

#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the compositor daemon lends workspaces in JSON, until it has left that (job 7), and the journal of the launches is JSON until it is in the store (job 12)"
)]
mod action;
#[cfg(feature = "benchmarks")]
pub(crate) mod benchmarks;
mod catalog_watch;
mod energy_labels;
mod identity;
#[expect(
    clippy::disallowed_methods,
    reason = "the journal of the launches, a file that only this daemon reads, is JSON until it is in the store (job 12)"
)]
mod operations;
mod persistence;
pub(crate) mod query;
mod service_units;
mod software;
mod watcher;
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the compositor daemon lends workspaces in JSON, until it has left that (job 7), and the journal of the launches is JSON until it is in the store (job 12)"
)]
mod workspaces;
use operations::OperationRegistry;

pub use app_api::params::{
    ApplicationAction, EnergyOverviewParams, ExecuteParams, QueryParams, ResourceHistoryParams,
    UpdateSettingsParams,
};
use app_api::refusals::{NotBegun, NotChanged};
use identity::{group_windows, resolve_target};
use query::{combined_revision, page, target_revision};

/// A parameter that does not go together with another one.
fn against(field: FieldName, other: FieldName, sentence: &'static str) -> anyhow::Error {
    let rule = Rule::Against { other };
    refuse(Refused::<NotChanged>::Invalid { field, rule }, sentence)
}

fn installed<'a>(catalog: &'a Catalog, id: &str) -> anyhow::Result<&'a CatalogEntry> {
    let missing = || {
        say(
            NotChanged::NotInstalled,
            "application is no longer available",
        )
    };
    catalog.by_id(id).ok_or_else(missing)
}

/// One that has a desktop entry of its own, and is not only something to launch.
fn desktop_application<'a>(catalog: &'a Catalog, id: &str) -> anyhow::Result<&'a CatalogEntry> {
    let entry = installed(catalog, id)?;
    anyhow::ensure!(
        !entry.launch_only,
        say(
            NotChanged::NotForThis,
            "the preference requires a desktop application"
        )
    );
    Ok(entry)
}

/// One more in its part for every change. As long as the daemon runs, no number that is made
/// of them falls or comes back, so nobody takes two changes for none, also if the second one
/// takes back the first.
///
/// This holds within one life of the daemon and not beyond. Whoever watches loses his
/// connection with it and reads everything again after that, whatever number he finds. They
/// begin at the time of the start, so that the next daemon hardly ever tells a number of the
/// one before it. But the clock may be set back, so nobody can rely on that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateRevision {
    catalog: u64,
    windows: u64,
    settings: u64,
    runtime: u64,
}

impl StateRevision {
    fn beginning(at_ms: u64) -> Self {
        Self {
            catalog: at_ms,
            windows: at_ms,
            settings: 0,
            runtime: 0,
        }
    }

    /// The entries, their preferences and what runs. A sum of numbers that only grow is
    /// another one after every change of any of them.
    pub(crate) fn applications(self) -> u64 {
        self.software() + self.runtime
    }

    pub(crate) fn windows(self) -> u64 {
        self.windows
    }

    /// The entries and their preferences.
    pub(crate) fn software(self) -> u64 {
        self.catalog + self.settings
    }
}

/// Tell that a part of the state has changed. The change is made by then, and nothing is
/// awaited in between, so nobody who goes away can keep it to himself.
fn tell(changes: &watch::Sender<StateRevision>, part: fn(&mut StateRevision) -> &mut u64) {
    changes.send_modify(|now| *part(now) += 1);
}

pub struct ApplicationService {
    catalog: RwLock<Arc<Catalog>>,
    windows: RwLock<Arc<Snapshot>>,
    resources: RwLock<Arc<ResourceSnapshot>>,
    // Bound non-cancellable query projection jobs, including abandoned callers.
    // The framework's request admission separately bounds asynchronous waiters.
    query_slots: Arc<Semaphore>,
    ownership: Arc<StdMutex<crate::ownership::Ownership>>,
    ownership_refresh: Arc<Mutex<()>>,
    databases: Databases,
    persistence_changes: watch::Sender<Kept>,
    history_question: persistence::HistoryQuestions,
    history: Arc<Mutex<History>>,
    // When several are needed, acquire software before settings, and settings before
    // resources. Tokio's fair RwLocks can deadlock even readers when writers queue
    // between acquisitions.
    settings: Arc<RwLock<Arc<SettingsStore>>>,
    /// Held while preferences change in the database, or are read from it. Whoever only
    /// reads them from memory never waits for it. The number is the opening of the
    /// database that they were read from, see [`crate::persistence::Storage::opening`].
    settings_updates: Arc<Mutex<u64>>,
    software: Arc<Mutex<Option<crate::software::Cache>>>,
    // Serializes the questions to the update daemon without blocking readers of the cache.
    software_refresh: Mutex<()>,
    software_revision: Arc<AtomicU64>,
    state_changes: watch::Sender<StateRevision>,
    operation_changes: broadcast::Sender<OperationResult>,
    operations: Mutex<OperationRegistry>,
    launch_journal: Mutex<workspaces::LaunchJournal>,
    launch_locks: StdMutex<HashMap<String, std::sync::Weak<Mutex<()>>>>,
    resource_sampling: StdMutex<ResourceSamplingPolicy>,
    resource_demand_changed: Notify,
    /// The number of the last reading, for those who watch: they are its receivers.
    resource_readings: watch::Sender<u64>,
    resumes: watch::Sender<u64>,
    stopping: AtomicBool,
    stop: watch::Sender<bool>,
    compositor_failure: watch::Sender<Option<shelllist_hyprland::IpcError>>,
    background_tasks: StdMutex<Vec<tokio::task::JoinHandle<()>>>,
    shutdown_lock: Mutex<()>,
    request_gate: RwLock<()>,
}

impl ApplicationService {
    pub async fn new(config: Config) -> anyhow::Result<Arc<Self>> {
        // The launcher starts with or without its databases, and does not wait for a slow
        // one. An ordinary one is open before the catalog is read.
        let databases = Databases::start(config.store);
        let catalog = tokio::task::spawn_blocking(Catalog::load).await?;
        databases.preferences.opened(OPENING_WAIT).await;
        let software = crate::software::Cache::new(config.runtime_dir.as_deref());
        let service =
            Self::build_with_catalog(config.runtime_dir, databases, Some(software), catalog);
        service.settle_persistence().await;
        service.start_trackers();
        Ok(service)
    }

    /// Without live trackers and without a database.
    #[cfg(test)]
    fn build() -> Arc<Self> {
        Self::build_with(Databases::start(None))
    }

    /// Frozen synthetic input for transport boundary qualification, without live trackers.
    #[cfg(test)]
    pub(crate) async fn with_fixture_catalog(catalog: Catalog) -> Arc<Self> {
        let service = Self::build();
        *service.catalog.write().await = Arc::new(catalog);
        service
    }

    #[cfg(test)]
    fn build_with(databases: Databases) -> Arc<Self> {
        Self::build_with_catalog(None, databases, None, Catalog::default())
    }

    fn build_with_catalog(
        runtime_dir: Option<std::path::PathBuf>,
        databases: Databases,
        software: Option<crate::software::Cache>,
        catalog: Catalog,
    ) -> Arc<Self> {
        let beginning = StateRevision::beginning(now_milliseconds());
        let state_changes = watch::channel(beginning).0;
        let (operation_changes, _) = broadcast::channel(64);
        let (stop, _) = watch::channel(false);
        Arc::new(Self {
            catalog: RwLock::new(Arc::new(catalog)),
            windows: RwLock::new(Arc::new(Snapshot::default())),
            resources: RwLock::new(Arc::new(ResourceSnapshot::default())),
            query_slots: Arc::new(Semaphore::new(2)),
            ownership: Arc::default(),
            ownership_refresh: Arc::default(),
            persistence_changes: watch::channel(Kept {
                databases: persistence::state(&databases),
                history: None,
            })
            .0,
            history_question: persistence::HistoryQuestions::default(),
            history: Arc::new(Mutex::new(History::new(Arc::clone(&databases.history)))),
            databases,
            settings: Arc::default(),
            settings_updates: Arc::default(),
            software: Arc::new(Mutex::new(software)),
            software_refresh: Mutex::new(()),
            software_revision: Arc::new(AtomicU64::new(0)),
            state_changes,
            operation_changes,
            operations: Mutex::new(OperationRegistry::default()),
            launch_journal: Mutex::new(workspaces::LaunchJournal::in_directory(runtime_dir)),
            launch_locks: StdMutex::new(HashMap::new()),
            resource_sampling: StdMutex::new(ResourceSamplingPolicy::default()),
            resource_demand_changed: Notify::new(),
            resource_readings: watch::channel(0).0,
            resumes: watch::channel(0).0,
            stopping: AtomicBool::new(false),
            stop,
            compositor_failure: watch::channel(None).0,
            background_tasks: StdMutex::new(Vec::new()),
            shutdown_lock: Mutex::new(()),
            request_gate: RwLock::new(()),
        })
    }

    fn start_trackers(self: &Arc<Self>) {
        let service = self;
        let tasks = vec![
            tokio::spawn(until_shutdown(
                shelllist_daemon_tokio::monitor_resumes(service.resumes.clone()),
                service.stop.subscribe(),
            )),
            tokio::spawn(until_shutdown(
                watcher::track_state(Arc::downgrade(service)),
                service.stop.subscribe(),
            )),
            tokio::spawn(track_resources(Arc::downgrade(service))),
            tokio::spawn(until_shutdown(
                software::track(Arc::downgrade(service)),
                service.stop.subscribe(),
            )),
            tokio::spawn(until_shutdown(
                persistence::track(Arc::downgrade(service)),
                service.stop.subscribe(),
            )),
            tokio::spawn(until_shutdown(
                Arc::clone(&service.databases.history).answer_unasked(),
                service.stop.subscribe(),
            )),
            tokio::spawn(until_shutdown(
                service_units::track(Arc::downgrade(service)),
                service.stop.subscribe(),
            )),
        ];
        *service
            .background_tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = tasks;
    }

    pub(crate) async fn request_permit(
        &self,
    ) -> anyhow::Result<tokio::sync::RwLockReadGuard<'_, ()>> {
        let permit = self.request_gate.read().await;
        anyhow::ensure!(
            !self.stopping.load(Ordering::Acquire),
            "application service is shutting down"
        );
        Ok(permit)
    }

    pub(crate) fn compositor_failed(&self, error: shelllist_hyprland::IpcError) {
        self.compositor_failure.send_if_modified(|current| {
            if current.is_some() {
                false
            } else {
                *current = Some(error);
                true
            }
        });
    }

    pub(crate) async fn compositor_failure(&self) -> anyhow::Error {
        let mut errors = self.compositor_failure.subscribe();
        loop {
            if let Some(error) = errors.borrow_and_update().clone() {
                return error.into();
            }
            if errors.changed().await.is_err() {
                return anyhow::anyhow!("compositor failure channel closed");
            }
        }
    }

    pub async fn shutdown(&self) {
        let _shutdown = self.shutdown_lock.lock().await;
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop.send_replace(true);
        // Finish already admitted API calls before cancelling their operations.
        let _requests = self.request_gate.write().await;
        self.cancel_all_operations().await;
        let tasks = std::mem::take(
            &mut *self
                .background_tasks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for task in tasks {
            if let Err(error) = task.await {
                tracing::warn!(%error, "background task failed during shutdown");
            }
        }
        self.save_everything().await;
    }

    pub async fn refresh(&self) {
        self.refresh_catalog().await;
        self.refresh_windows().await;
    }

    pub async fn revision(&self) -> u64 {
        let catalog = self.catalog.read().await;
        let windows = self.windows.read().await;
        let settings = self.settings.read().await;
        combined_revision(
            &catalog,
            &windows,
            settings.revision,
            self.resources.read().await.runtime_revision() ^ self.ownership_snapshot().revision(),
        ) ^ self.software_revision.load(Ordering::Acquire)
    }

    /// The numbers after the last change.
    pub fn subscribe_state(&self) -> watch::Receiver<StateRevision> {
        self.state_changes.subscribe()
    }

    pub fn subscribe_operations(&self) -> broadcast::Receiver<OperationResult> {
        self.operation_changes.subscribe()
    }

    async fn refresh_catalog(&self) {
        let next = Arc::new(
            tokio::task::spawn_blocking(Catalog::load)
                .await
                .unwrap_or_default(),
        );
        let changed = next.revision != self.catalog.read().await.revision;
        if changed {
            *self.catalog.write().await = next;
            tell(&self.state_changes, |now| &mut now.catalog);
        }
    }

    async fn refresh_windows(&self) -> bool {
        let next = Arc::new(Snapshot::load().await);
        let available = next.available;
        let current = self.windows.read().await;
        let changed = next.available != current.available || next.revision != current.revision;
        drop(current);
        if changed {
            *self.windows.write().await = next;
            tell(&self.state_changes, |now| &mut now.windows);
        }
        available
    }

    fn ownership_snapshot(&self) -> Arc<crate::ownership::Snapshot> {
        self.ownership
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot()
    }

    async fn refresh_ownership(&self) {
        let refresh = Arc::clone(&self.ownership_refresh).lock_owned().await;
        self.update_ownership(refresh).await;
    }

    /// Anchor services recovered from the user manager. Already known claims
    /// need no procfs scan; new ones are reconciled immediately.
    async fn claim_services(&self, claims: Vec<(String, crate::process::Identity)>) {
        if claims.is_empty() {
            return;
        }
        let refresh = Arc::clone(&self.ownership_refresh).lock_owned().await;
        let added = self
            .ownership
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .claim(claims);
        if added {
            self.update_ownership(refresh).await;
        }
    }

    async fn update_ownership(&self, refresh: tokio::sync::OwnedMutexGuard<()>) {
        let catalog = Arc::clone(&*self.catalog.read().await);
        let ownership = Arc::clone(&self.ownership);
        let changes = self.state_changes.clone();
        let reconciled = tokio::task::spawn_blocking(move || {
            // Retain serialization even if the async caller is cancelled while
            // procfs is being read: an older scan must not erase a newer claim.
            let _refresh = refresh;
            let processes = crate::ownership::processes();
            let changed = ownership
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .reconcile(&catalog, &processes);
            if changed {
                tell(&changes, |now| &mut now.runtime);
            }
        });
        if let Err(error) = reconciled.await {
            tracing::warn!(%error, "the owners of processes could not be looked at");
        }
    }

    pub async fn query(&self, params: QueryParams) -> anyhow::Result<ApplicationPage> {
        self.mark_resource_demand();
        // Keep identity/category fields and their persisted software record on
        // the same immutable view even if settings change during this query.
        let (software, catalog, settings) = self.software_view().await?;
        let slot = Arc::clone(&self.query_slots).acquire_owned().await?;
        let windows = Arc::clone(&*self.windows.read().await);
        let ownership = self.ownership_snapshot();
        let resources = Arc::clone(&*self.resources.read().await);
        // Procfs ownership fallback, ranking and resource projection can be costly.
        // Immutable snapshots release all state locks before entering the worker.
        Ok(tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let grouped = group_windows(&catalog, &windows, &ownership);
            let mut page = page(
                &catalog,
                &windows,
                &resources,
                &settings,
                &params,
                grouped,
                ownership.revision(),
            );
            page.revision ^= software.revision;
            for app in &mut page.applications {
                app.software = software
                    .entries
                    .iter()
                    .find(|r| r.id == app.identity.id)
                    .cloned();
            }
            page
        })
        .await?)
    }

    pub async fn update_settings(
        &self,
        params: UpdateSettingsParams,
    ) -> anyhow::Result<(ApplicationSettings, Option<bool>)> {
        if let Some(enabled) = params.autostart {
            let other = if params.category.is_some() {
                Some(field_name!("category"))
            } else {
                params
                    .new_workspace
                    .is_some()
                    .then_some(field_name!("new_workspace"))
            };
            if let Some(other) = other {
                return Err(against(
                    field_name!("autostart"),
                    other,
                    "autostart must be updated separately from workspace preferences",
                ));
            }
            let update = Arc::clone(&self.settings_updates).lock_owned().await;
            let catalog = Arc::clone(&*self.catalog.read().await);
            let entry = desktop_application(&catalog, &params.target_id)?;
            let source = entry.desktop_path().to_owned();
            let settings = self
                .settings
                .read()
                .await
                .for_application(&params.target_id)
                .cloned()
                .unwrap_or_default();
            tokio::task::spawn_blocking(move || {
                let _update = update;
                crate::autostart::set(&params.target_id, &source, enabled)
            })
            .await??;
            self.refresh_catalog().await;
            return Ok((settings, Some(enabled)));
        }
        let catalog = Arc::clone(&*self.catalog.read().await);
        let entry = installed(&catalog, &params.target_id)?;
        if params.new_workspace.is_some() {
            desktop_application(&catalog, &params.target_id)?;
        }
        let autostart = entry.autostart;
        let settings = self
            .store_preference(params.target_id, params.category, params.new_workspace)
            .await?;
        Ok((settings, autostart))
    }

    pub async fn resource_history(
        &self,
        params: ResourceHistoryParams,
    ) -> anyhow::Result<ApplicationResourceHistory> {
        self.mark_resource_demand();
        self.databases.history.opened(ASKED_WAIT).await;
        // A caller that goes away in the middle of a write leaves it to the next one.
        let page = self
            .history
            .lock()
            .await
            .query_window(
                &params.target_id,
                params.since_ms,
                params.until_ms,
                params.cursor.as_ref(),
                params.limit,
            )
            .await?;
        Ok(ApplicationResourceHistory {
            target_id: params.target_id,
            summary: page.summary,
            points: page.points,
            has_more: page.has_more,
            next_cursor: page.next_cursor,
        })
    }

    pub async fn energy_overview(
        &self,
        params: EnergyOverviewParams,
    ) -> anyhow::Result<ApplicationEnergyOverview> {
        self.mark_resource_demand();
        self.databases.history.opened(ASKED_WAIT).await;
        let until_ms = now_milliseconds();
        let since_ms = params.since_ms.min(until_ms);
        let mut history = self.history.lock().await;
        let totals = history.energy_totals(since_ms, until_ms).await?;
        drop(history);
        Ok(energy_labels::overview(
            totals,
            &*self.catalog.read().await,
            since_ms,
            until_ms,
            params.limit,
        ))
    }

    fn mark_resource_demand(&self) {
        self.resource_sampling
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .mark_demand(Instant::now());
        self.resource_demand_changed.notify_one();
    }

    /// Somebody watches the usage for as long as they keep this. They hear of every
    /// reading.
    pub(crate) fn watch_resources(&self) -> watch::Receiver<u64> {
        let readings = self.resource_readings.subscribe();
        self.resource_demand_changed.notify_one();
        readings
    }

    fn recording_rate(&self) -> Rate {
        if self.resource_readings.receiver_count() > 0 {
            Rate::Watched
        } else {
            Rate::Background
        }
    }

    fn resource_sample_interval(&self, now: Instant) -> Duration {
        if self.recording_rate() == Rate::Watched {
            return ACTIVE_READING;
        }
        self.resource_sampling
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .interval(now)
    }

    // Snapshot acquisition stays with the service's locks, not in action code.
    async fn prepare_action(
        &self,
        params: ExecuteParams,
    ) -> anyhow::Result<action::PreparedAction> {
        let windows = Arc::clone(&*self.windows.read().await);
        let catalog = Arc::clone(&*self.catalog.read().await);
        // Preserve settings-before-resources lock order during revision validation.
        let settings = self.settings.read().await;
        self.validate_action_revision(&params, &catalog, &windows, &settings)
            .await?;
        let preferences = settings.for_application(&params.target_id).cloned();
        drop(settings);
        let preferred_workspace = preferences
            .as_ref()
            .and_then(ApplicationSettings::workspace);
        action::PreparedAction::new(catalog, params, preferred_workspace)
            .capture(preferences.as_ref())
            .await
    }

    async fn validate_action_revision(
        &self,
        params: &ExecuteParams,
        catalog: &Catalog,
        windows: &Snapshot,
        settings: &SettingsStore,
    ) -> anyhow::Result<()> {
        let Some(expected) = params.expected_revision else {
            return Ok(());
        };
        let ownership = self.ownership_snapshot();
        let grouped = group_windows(catalog, windows, &ownership);
        let target = target_revision(
            &params.target_id,
            catalog.by_id(&params.target_id),
            grouped.get(&params.target_id).map_or(&[], Vec::as_slice),
            settings.for_application(&params.target_id),
            windows.available,
        );
        // Legacy page-wide tokens remain valid; row tokens ignore unrelated activity.
        let global = combined_revision(
            catalog,
            windows,
            settings.revision,
            self.resources.read().await.runtime_revision() ^ ownership.revision(),
        ) ^ self.software_revision.load(Ordering::Acquire);
        if expected != target && expected != global {
            return Err(say(
                NotBegun::Changed,
                "application state changed; refresh and retry",
            ));
        }
        Ok(())
    }

    fn launch_lock(&self, target_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self
            .launch_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(target_id).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(target_id.to_owned(), Arc::downgrade(&lock));
        lock
    }
}

/// How long the start waits for a database that is being opened.
const OPENING_WAIT: Duration = Duration::from_secs(1);
/// How long somebody waits for a database that is being opened if only the database can do
/// what they ask for: the past, and a change of a preference.
const ASKED_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 10 });
/// How long the end may take: after a write with an unknown outcome the database is opened
/// again, and what is queued is finished.
const CLOSING_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
struct ResourceSamplingPolicy {
    active_until: Option<Instant>,
}

impl ResourceSamplingPolicy {
    fn mark_demand(&mut self, now: Instant) {
        self.active_until = Some(now + DEMAND);
    }

    fn interval(&self, now: Instant) -> Duration {
        if self.active_until.is_some_and(|deadline| now < deadline) {
            ACTIVE_READING
        } else {
            BACKGROUND_READING
        }
    }
}

async fn track_resources(service: std::sync::Weak<ApplicationService>) {
    let mut sampler = ResourceSampler::default();
    let mut last_sample = None;
    let Some(initial) = service.upgrade() else {
        return;
    };
    let mut resumes = initial.resumes.subscribe();
    let mut resume_generation = *resumes.borrow_and_update();
    drop(initial);
    while let Some(service) = service
        .upgrade()
        .filter(|s| !s.stopping.load(Ordering::Acquire))
    {
        if !resource_sample_due(&service, last_sample, &mut resumes).await {
            continue;
        }
        let generation = *resumes.borrow_and_update();
        if generation != resume_generation {
            sampler.reset_after_resume();
            resume_generation = generation;
        }
        sample_resources(&service, &mut sampler).await;
        last_sample = Some(Instant::now());
    }
}

async fn resource_sample_due(
    service: &ApplicationService,
    last_sample: Option<Instant>,
    resumes: &mut watch::Receiver<u64>,
) -> bool {
    let now = Instant::now();
    let deadline = last_sample.map_or(now, |last| last + service.resource_sample_interval(now));
    if now >= deadline {
        return true;
    }
    let mut stop = service.stop.subscribe();
    tokio::select! {
        () = wait_for_stop(&mut stop) => false,
        () = time::sleep_until(time::Instant::from_std(deadline)) => true,
        () = service.resource_demand_changed.notified() => false,
        _ = resumes.changed(), if resumes.has_changed().is_ok() => true,
    }
}

async fn wait_for_stop(stop: &mut watch::Receiver<bool>) {
    while !*stop.borrow_and_update() {
        if stop.changed().await.is_err() {
            return;
        }
    }
}

async fn until_shutdown(task: impl Future<Output = ()>, mut stop: watch::Receiver<bool>) {
    tokio::select! {
        () = task => {},
        () = wait_for_stop(&mut stop) => {},
    }
}

async fn sample_resources(service: &ApplicationService, sampler: &mut ResourceSampler) {
    let refresh = Arc::clone(&service.ownership_refresh).lock_owned().await;
    let windows = Arc::clone(&*service.windows.read().await);
    let catalog = Arc::clone(&*service.catalog.read().await);
    let ownership = Arc::clone(&service.ownership);
    let changes = service.state_changes.clone();
    let started = Instant::now();
    let mut owned_sampler = std::mem::take(sampler);
    let sampled = tokio::task::spawn_blocking(move || {
        // One procfs pass serves both ownership reconciliation and sampling.
        // Hold the ownership gate only until this scan has been reconciled:
        // an older scan must not erase a claim remembered after it was taken.
        let scan = owned_sampler.scan();
        let ownership = {
            let _refresh = refresh;
            let mut ownership = ownership
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if ownership.reconcile(&catalog, &scan.ownership_processes()) {
                tell(&changes, |now| &mut now.runtime);
            }
            ownership.snapshot()
        };
        let mut roots: HashMap<String, Vec<u32>> = HashMap::new();
        for window in &windows.clients {
            roots
                .entry(resolve_target(&catalog, window, &ownership).into_owned())
                .or_default()
                .push(window.pid);
        }
        let snapshot = owned_sampler.sample_scanned(&roots, &catalog, &ownership, scan);
        let samples: Vec<_> = snapshot
            .target_roots()
            .iter()
            .map(|(id, pids)| {
                let usage = snapshot.usage_for_target(id, pids.iter().copied());
                (id.clone(), usage)
            })
            .collect();
        (owned_sampler, snapshot, samples)
    })
    .await;
    let Ok((next_sampler, snapshot, samples)) = sampled else {
        tracing::warn!("application resource sampler task failed");
        return;
    };
    *sampler = next_sampler;
    let sample_milliseconds = started.elapsed().as_millis();
    tracing::debug!(
        active_applications = snapshot.target_roots().len(),
        sample_milliseconds,
        "application resources sampled"
    );
    let recorded = service
        .history
        .lock()
        .await
        .record_batch(
            snapshot.ended_ms(),
            snapshot.interval_seconds(),
            service.recording_rate(),
            samples.iter().map(|(id, usage)| (id.as_str(), usage)),
        )
        .await;
    if let Err(error) = recorded {
        tracing::warn!(%error, "resource history sample could not be committed");
    }
    let snapshot = Arc::new(snapshot);
    let mut resources = service.resources.write().await;
    let changed = resources.runtime_revision() != snapshot.runtime_revision();
    *resources = snapshot;
    drop(resources);
    service
        .resource_readings
        .send_modify(|reading| *reading += 1);
    if changed {
        tell(&service.state_changes, |now| &mut now.runtime);
    }
}

#[cfg(test)]
mod persistence_tests;
#[cfg(test)]
mod shutdown_tests;
#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
mod tests;
