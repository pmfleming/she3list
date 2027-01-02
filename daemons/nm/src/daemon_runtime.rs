use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use nm_api::events::ConnectProgress;
use nm_api::replies::Observed;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::application::{Application, BackgroundScanScheduler, ScanRequest};
use crate::discovery::{ServiceQuery, resolve_services};
use crate::error::{DomainError, ErrorCode, ErrorOperation, ErrorSource, err_chain, recover_lock};
use crate::generated::{CONTROL_QUEUE_CAPACITY, WORK_QUEUE_CAPACITY, WORKER_COUNT};
use crate::model::{DiscoverySnapshot, NetworkHealthEvent};
use crate::nm::Nm;

mod admission;
mod health_feedback;
mod lanes;
mod operations;
mod shared;
use admission::ConnectAttempts;
pub(crate) use admission::{ConnectAttemptGuard, ConnectAttemptKey};
use health_feedback::HealthFeedback;
use lanes::BlockingLane;
use operations::{Cancelled, Operations};
pub(crate) use operations::{End, Operation, Progress, next_request_id};
pub(crate) use shared::SharedPayloadDemand;
use shared::{Control, Shared};

type Job = Box<dyn FnOnce(&Nm) + Send + 'static>;

const FAST_WORKER_COUNT: usize = 1;
const READ_WORKER_COUNT: usize = 4;
const RUNTIME_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// Events of `network.health` that a watch may be behind before it is told that it missed some.
const HEALTH_BACKLOG: usize = 64;

pub(crate) struct DaemonRuntime {
    nm: Arc<Nm>,
    tokio: tokio::runtime::Handle,
    work: BlockingLane,
    fast_work: BlockingLane,
    read_work: BlockingLane,
    control: mpsc::Sender<Control>,
    shared: Shared,
    health: broadcast::Sender<Arc<NetworkHealthEvent>>,
    health_feedback: Mutex<HealthFeedback>,
    operations: Arc<Operations>,
    connect_attempts: ConnectAttempts,
    status_observations: crate::daemon_status::observation::StatusObservations,
    cache_refresh_pending: AtomicBool,
    portal_ledger: crate::portal::PortalLedger,
}

impl DaemonRuntime {
    pub(crate) fn config(&self) -> &crate::Config {
        self.nm.config()
    }

    pub(crate) fn with_portal_ledger<T>(
        &self,
        action: impl FnOnce(&mut crate::portal::ledger::Ledger) -> Result<T>,
    ) -> Result<T> {
        let path = self.config().portal_ledger.as_deref();
        self.portal_ledger.with(path, action)
    }

    pub(crate) fn start(nm: Nm, tokio: tokio::runtime::Handle) -> Result<Arc<Self>> {
        let nm = Arc::new(nm);
        // start() runs off the async executor. Absence is supported; the owner
        // watcher primes a new scope when NM appears.
        let _ = nm.scoped();
        let work = BlockingLane::start(&tokio, "work", WORK_QUEUE_CAPACITY, WORKER_COUNT);
        let fast_work =
            BlockingLane::start(&tokio, "fast-work", WORK_QUEUE_CAPACITY, FAST_WORKER_COUNT);
        let read_work =
            BlockingLane::start(&tokio, "read-work", WORK_QUEUE_CAPACITY, READ_WORKER_COUNT);
        let (control_tx, control_rx) = mpsc::channel(CONTROL_QUEUE_CAPACITY);

        let runtime = Arc::new(Self {
            nm,
            tokio: tokio.clone(),
            work,
            fast_work,
            read_work,
            control: control_tx,
            shared: Shared::default(),
            health: broadcast::channel(HEALTH_BACKLOG).0,
            health_feedback: Mutex::default(),
            operations: Arc::default(),
            connect_attempts: ConnectAttempts::default(),
            status_observations: Default::default(),
            cache_refresh_pending: AtomicBool::new(false),
            portal_ledger: Default::default(),
        });
        tokio.spawn(shared::run(Arc::downgrade(&runtime), control_rx));
        let control = runtime.control.clone();
        let event_runtime = Arc::downgrade(&runtime);
        runtime.nm.subscribe_events(Arc::new(move |change| {
            let scope = event_runtime
                .upgrade()
                .map_or(SharedPayloadDemand::ALL, |runtime| {
                    runtime.network_change_scope(change)
                });
            let _ = control.try_send(Control::NetworkChanged(scope));
        }));
        let health_runtime = Arc::downgrade(&runtime);
        runtime.nm.subscribe_health(Arc::new(move |signal| {
            let Some(runtime) = health_runtime.upgrade() else {
                return;
            };
            if signal.subject == crate::nm::HealthSubject::Device
                && signal.state == crate::nm::NM_DEVICE_STATE_ACTIVATED
            {
                runtime.replace_silent_dns(Some(signal.path.clone()));
            }
            runtime.publish_health(signal);
        }));
        // A network that came up before this daemon sent its signal already.
        runtime.replace_silent_dns(None);
        Ok(runtime)
    }

    /// Give a Wi-Fi link working DNS when its own servers never reply, then let
    /// NetworkManager look again: only now can it see a sign-in page. This waits
    /// on the network, so it stays off the bounded request lanes.
    fn replace_silent_dns(&self, device: Option<String>) {
        let nm = Arc::clone(&self.nm);
        self.tokio.spawn_blocking(move || {
            let result = nm.scoped().and_then(|nm| {
                let devices = match device {
                    Some(device) => vec![device],
                    None => nm.wifi_device_paths()?,
                };
                for device in devices {
                    if nm.replace_silent_dns(&device)?.is_some() {
                        nm.connectivity_check()?;
                    }
                }
                Ok(())
            });
            if let Err(error) = result {
                tracing::debug!(error = %crate::error::err_chain(&error), "could not check the network's DNS servers");
            }
        });
    }

    pub(crate) fn network_manager_connection(&self) -> crate::sync_dbus::Connection {
        self.nm.connection()
    }

    pub(crate) fn refresh_network_manager_scope(&self) -> Result<()> {
        self.nm.scoped()?.ensure_current_owner()?;
        let _ = self
            .control
            .try_send(Control::NetworkChanged(SharedPayloadDemand::ALL));
        Ok(())
    }

    pub(crate) fn network_manager_owner_changed(&self, owner: Option<&str>) {
        self.nm.invalidate_owner_state(owner);
        self.invalidate_status();
        self.operations.cancel_unless_with(owner);
        // Do not enqueue a disconnect against the replacement owner. Existing
        // workers retain their old endpoint for any cleanup they need to attempt.
        let _ = self
            .control
            .try_send(Control::NetworkChanged(SharedPayloadDemand::ALL));
    }

    pub(crate) fn operations(&self) -> &Operations {
        &self.operations
    }

    pub(crate) fn shared(&self) -> &Shared {
        &self.shared
    }

    /// Reads anew what is watched. A watch begins with what is there after this.
    pub(crate) async fn refresh_shared(&self) {
        let (reply, done) = oneshot::channel();
        if self.control.send(Control::Refresh(reply)).await.is_ok() {
            let _ = done.await;
        }
    }

    pub(crate) fn watch_health(&self) -> broadcast::Receiver<Arc<NetworkHealthEvent>> {
        self.health.subscribe()
    }

    /// Finds out what the signal means, only while somebody watches.
    fn publish_health(&self, signal: crate::nm::HealthSignal) {
        if self.health.receiver_count() == 0 {
            return;
        }
        let health = self.health.clone();
        let queued = self.submit_on_lane(
            &self.fast_work,
            ErrorOperation::Status,
            Box::new(move |nm| match nm.network_health_event(&signal) {
                Ok(event) => {
                    let _ = health.send(Arc::new(event));
                }
                Err(error) => tracing::warn!(error = %err_chain(&error), "could not describe a NetworkManager health transition"),
            }),
        );
        if let Err(error) = queued {
            tracing::warn!(error = %err_chain(&error), "could not queue a NetworkManager health transition");
        }
    }

    /// An event as `owner` is to hear it: what its own connect causes, and what it heard just
    /// now, is no news to the person.
    pub(crate) fn health_for(&self, owner: &str, event: &NetworkHealthEvent) -> NetworkHealthEvent {
        let connecting = self.operations.is_connecting(owner);
        recover_lock(&self.health_feedback, "health feedback").project(
            owner,
            event,
            connecting,
            Instant::now(),
        )
    }

    /// Asks a connect to end that had its time, and never says that it has: only its work
    /// knows when it let go of everything.
    fn expire_connect(&self, request_id: &str) {
        let Some(cancelled) = self.operations.expire(request_id) else {
            return;
        };
        tracing::warn!(%request_id, "Wi-Fi operation deadline reached; awaiting cancellation acknowledgement");
        self.nm.wake_waiters();
        self.abort_cancelled_connect(request_id, &cancelled);
    }

    pub(crate) async fn shutdown(&self) {
        self.operations.cancel_all();
        self.nm.wake_waiters();

        let (reply, stopped) = oneshot::channel();
        if self.control.send(Control::Shutdown(reply)).await.is_ok() {
            let _ = tokio::time::timeout(RUNTIME_SHUTDOWN_TIMEOUT, stopped).await;
        }
        tokio::join!(
            self.work.shutdown(),
            self.fast_work.shutdown(),
            self.read_work.shutdown()
        );
    }

    pub(crate) fn call_status(self: &Arc<Self>) -> Result<Observed> {
        let runtime = Arc::clone(self);
        self.read_work
            .call(ErrorOperation::Status, move || runtime.observe_status())
    }

    fn observe_status(&self) -> Result<Observed> {
        self.status_observations.observe(|| {
            let nm = self.nm.scoped()?;
            let application = Application::new(&nm);
            let status = application.status_snapshot()?;
            application.persist_status(&status);
            nm.ensure_current_owner()?;
            Ok(status)
        })
    }

    fn invalidate_status(&self) {
        self.status_observations.invalidate();
    }

    /// Invalidate the status only for a change it can show, and name the shared
    /// payloads the change may have altered.
    fn network_change_scope(&self, change: &crate::nm::NetworkChange) -> SharedPayloadDemand {
        use crate::nm::NetworkChange;
        let scope = match change {
            NetworkChange::Any => SharedPayloadDemand::ALL,
            NetworkChange::Networks => SharedPayloadDemand::NETWORKS,
            NetworkChange::AccessPoint(path) => SharedPayloadDemand {
                status: self.status_observations.shows_access_point(path),
                ..SharedPayloadDemand::NETWORKS
            },
        };
        if scope.status {
            self.invalidate_status();
        }
        scope
    }

    pub(crate) fn call<T>(
        &self,
        operation: ErrorOperation,
        task: impl FnOnce(&Nm) -> Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        self.call_on_lane(&self.fast_work, operation, task)
    }

    /// Bounded long-running work must not occupy the single fast mutation worker.
    pub(crate) fn call_work<T>(
        &self,
        operation: ErrorOperation,
        task: impl FnOnce(&Nm) -> Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        self.call_on_lane(&self.work, operation, task)
    }

    pub(crate) fn call_read<T>(
        &self,
        operation: ErrorOperation,
        task: impl FnOnce(&Nm) -> Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        self.call_on_lane(&self.read_work, operation, task)
    }

    /// Asks the resolver of the system. NetworkManager has no part in it and need not run.
    pub(crate) fn discover_services(&self, query: ServiceQuery) -> Result<DiscoverySnapshot> {
        let bus = self.nm.connection().inner().clone();
        self.read_work.call(ErrorOperation::Discovery, move || {
            // A worker has the timers of Tokio, so what is asked ends with its deadline.
            futures::executor::block_on(resolve_services(bus, &query))
        })
    }

    fn call_on_lane<T>(
        &self,
        lane: &BlockingLane,
        operation: ErrorOperation,
        task: impl FnOnce(&Nm) -> Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        let nm = self.nm.scoped()?;
        lane.call(operation, move || {
            let result = task(&nm)?;
            nm.ensure_current_owner()?;
            Ok(result)
        })
    }

    pub(crate) fn begin_connect_attempt(
        self: &Arc<Self>,
        attempt: ConnectAttemptKey,
    ) -> Result<ConnectAttemptGuard> {
        self.connect_attempts.begin(attempt)
    }

    /// Begins an operation: `work` runs later, and tells how it goes. Gives its name.
    pub(crate) fn begin<S: Progress>(
        &self,
        prefix: &str,
        owner: &str,
        first: S,
        work: impl FnOnce(&Nm, &Operation<S>) + Send + 'static,
    ) -> Result<String> {
        self.start_to(prefix, owner, None, first, work)
    }

    /// As [`Self::begin`], and it ends when it takes too long.
    pub(crate) fn start_connect(
        self: &Arc<Self>,
        owner: &str,
        ssid: Vec<u8>,
        first: ConnectProgress,
        work: impl FnOnce(&Nm, &Operation<ConnectProgress>) + Send + 'static,
    ) -> Result<String> {
        let request_id = self.start_to("connect", owner, Some(ssid), first, work)?;
        let runtime = Arc::downgrade(self);
        let id = request_id.clone();
        self.tokio.spawn(async move {
            tokio::time::sleep(crate::generated::CONNECT_OPERATION_TIMEOUT).await;
            if let Some(runtime) = runtime.upgrade() {
                runtime.expire_connect(&id);
            }
        });
        Ok(request_id)
    }

    fn start_to<S: Progress>(
        &self,
        prefix: &str,
        owner: &str,
        ssid: Option<Vec<u8>>,
        first: S,
        work: impl FnOnce(&Nm, &Operation<S>) + Send + 'static,
    ) -> Result<String> {
        let nm = self.nm.scoped()?;
        let operation = self
            .operations
            .begin(prefix, owner, ssid, Arc::clone(&nm), first);
        let request_id = operation.id().to_owned();
        self.work.try_submit(
            S::OPERATION,
            Box::new(move || {
                if nm.ensure_current_owner().is_err() {
                    operation.lose();
                }
                work(&nm, &operation);
            }),
        )?;
        Ok(request_id)
    }

    pub(crate) fn cancel_connects_for_ssid(
        &self,
        forget_request_id: &str,
        ssid: &[u8],
    ) -> Vec<String> {
        let request_ids = self.operations.cancel_connects_to(ssid);
        if !request_ids.is_empty() {
            tracing::info!(
                request_id = forget_request_id,
                connect_request_ids = ?request_ids,
                requests = request_ids.len(),
                "cancelling in-flight Wi-Fi connections before forget"
            );
            self.nm.wake_waiters();
        }
        request_ids
    }

    pub(crate) fn wait_for_operations(&self, ids: &[String], timeout: Duration) -> Vec<String> {
        self.operations.wait_for(ids, timeout)
    }

    /// Whether there was something to cancel: an operation of this owner that is not over.
    pub(crate) fn cancel(&self, request_id: &str, owner: &str) -> bool {
        let Some(cancelled) = self.operations.cancel(request_id, owner) else {
            return false;
        };
        self.nm.wake_waiters();
        self.abort_cancelled_connect(request_id, &cancelled);
        true
    }

    fn abort_cancelled_connect(&self, request_id: &str, cancelled: &Cancelled) {
        let Some(ssid) = &cancelled.connecting_to else {
            return;
        };
        let (ssid, nm) = (Arc::clone(ssid), Arc::clone(&cancelled.nm));
        if let Err(error) = self.submit_activation_abort(request_id.to_string(), ssid, nm) {
            tracing::warn!(error = %err_chain(&error), "could not queue activation abort");
        }
    }

    fn submit_activation_abort(
        &self,
        request_id: String,
        target_ssid: Arc<[u8]>,
        nm: Arc<Nm>,
    ) -> Result<()> {
        self.fast_work.try_submit(
            ErrorOperation::Disconnect,
            Box::new(move || {
                log_activation_abort(
                    &request_id,
                    nm.ensure_current_owner().and_then(|()| {
                        Application::new(&nm).disconnect_wifi_for_ssid(&target_ssid)
                    }),
                )
            }),
        )
    }

    /// Ends what was begun on a connection that is gone.
    pub(crate) fn drop_owner(&self, owner: &str) {
        let cancelled = self.operations.cancel_all_of(owner);
        if !cancelled.is_empty() {
            self.nm.wake_waiters();
        }
        for (request_id, operation) in &cancelled {
            self.abort_cancelled_connect(request_id, operation);
        }
        recover_lock(&self.health_feedback, "health feedback").drop_owner(owner);
    }

    fn schedule_cache_refresh(self: &Arc<Self>, timeout: Duration) {
        if self
            .cache_refresh_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            tracing::debug!(
                trigger = "cache-refresh",
                disposition = "coalesced",
                "coalesced duplicate daemon cache refresh"
            );
            return;
        }
        tracing::info!(
            trigger = "cache-refresh",
            disposition = "started",
            timeout_ms = timeout.as_millis(),
            "scheduled background Wi-Fi cache refresh"
        );
        let runtime = Arc::downgrade(self);
        let submit = self.submit_on_lane(
            &self.work,
            ErrorOperation::Scan,
            Box::new(move |nm| {
                let result = Application::new(nm).scan(
                    ScanRequest {
                        timeout,
                        strict: false,
                        cache: true,
                        ifname: None,
                        ssids: Vec::new(),
                    },
                    None,
                    |_| {},
                );
                if let Err(error) = result {
                    tracing::warn!(error = %crate::error::err_chain(&error), "daemon cache refresh failed");
                }
                if let Some(runtime) = runtime.upgrade() {
                    runtime
                        .cache_refresh_pending
                        .store(false, Ordering::Release);
                }
            }),
        );
        if let Err(error) = submit {
            self.cache_refresh_pending.store(false, Ordering::Release);
            tracing::warn!(error = %crate::error::err_chain(&error), "could not queue daemon cache refresh");
        }
    }

    fn submit_on_lane(
        &self,
        lane: &BlockingLane,
        operation: ErrorOperation,
        job: Job,
    ) -> Result<()> {
        // Also called where signals of NetworkManager arrive. Never make blocking D-Bus
        // calls there; the lifecycle worker primes this scope.
        let nm = self.nm.cached_scope().ok_or_else(|| {
            DomainError::new(
                ErrorCode::NetworkmanagerUnavailable,
                operation,
                ErrorSource::NetworkManager,
                "NetworkManager is unavailable",
            )
        })?;
        lane.try_submit(operation, Box::new(move || job(&nm)))
    }
}

impl BackgroundScanScheduler for Arc<DaemonRuntime> {
    fn schedule_scan(&self, timeout: Duration) {
        self.schedule_cache_refresh(timeout);
    }
}

fn log_activation_abort(request_id: &str, result: Result<crate::model::DisconnectResult>) {
    match result {
        Ok(result) if result.status == crate::model::DisconnectStatus::Disconnected => {
            tracing::info!(%request_id, message = %result.message, "aborted NetworkManager activation after cancellation")
        }
        Ok(result) => {
            tracing::info!(%request_id, message = %result.message, "skipped activation abort after cancelled target stopped matching")
        }
        Err(error) => {
            tracing::warn!(%request_id, error = %crate::error::err_chain(&error), "failed to abort NetworkManager activation after cancellation")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use nm_api::clock::Revision;
    use nm_api::events::{ConnectProgress, ConnectStep, HotspotProgress};
    use nm_api::replies::RequestStatus;

    use super::DaemonRuntime;
    use crate::test_support::messages::{
        connect_begun, connect_failed, connect_succeeded, connect_verifying,
    };
    use crate::test_support::workflows::FakeNm;

    #[test]
    fn only_changes_the_status_can_show_invalidate_it() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::only_changes_the_status_can_show_invalidate_it"
            ),
            || {
                use super::SharedPayloadDemand;
                use crate::nm::NetworkChange;
                use crate::test_support::workflows::Outcome;
                const SHOWN: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";
                const OTHER: &str = "/org/freedesktop/NetworkManager/AccessPoint/2";
                let fake = FakeNm::new([], false)?;
                fake.state.lock().unwrap().current = Some(Outcome::Connected);
                let runtime =
                    super::DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let status = runtime.call_status()?;
                let shown = status.status().and_then(|it| it.access_point.as_ref());
                assert_eq!(shown.unwrap().path, SHOWN);
                let generation = || runtime.status_observations.generation();
                let before = generation();
                for (change, scope) in [
                    (NetworkChange::Networks, SharedPayloadDemand::NETWORKS),
                    (
                        NetworkChange::AccessPoint(OTHER.into()),
                        SharedPayloadDemand::NETWORKS,
                    ),
                ] {
                    assert_eq!(runtime.network_change_scope(&change), scope);
                }
                assert_eq!(generation(), before);
                assert_eq!(
                    runtime.network_change_scope(&NetworkChange::AccessPoint(SHOWN.into())),
                    SharedPayloadDemand {
                        status: true,
                        ..SharedPayloadDemand::NETWORKS
                    }
                );
                assert_eq!(generation(), before + 1);
                assert_eq!(
                    runtime.network_change_scope(&NetworkChange::Any),
                    SharedPayloadDemand::ALL
                );
                assert_eq!(generation(), before + 2);
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                Ok(())
            },
        )
    }

    #[test]
    fn long_work_does_not_block_fast_mutations() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(module_path!(), "::long_work_does_not_block_fast_mutations"),
            || {
                use crate::error::ErrorOperation;
                let fake = FakeNm::new([], false)?;
                let runtime =
                    super::DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let (entered, started) = mpsc::channel();
                let (release, wait) = mpsc::channel();
                let slow_runtime = Arc::clone(&runtime);
                let slow = std::thread::spawn(move || {
                    slow_runtime.call_work(ErrorOperation::ProfileOperation, move |_| {
                        entered.send(())?;
                        wait.recv_timeout(Duration::from_secs(5))?;
                        Ok(())
                    })
                });
                started.recv_timeout(Duration::from_secs(2))?;
                let (done, finished) = mpsc::channel();
                let fast_runtime = Arc::clone(&runtime);
                let fast = std::thread::spawn(move || {
                    done.send(fast_runtime.call(ErrorOperation::ProfileOperation, |_| Ok(())))
                        .unwrap();
                });
                let result = finished.recv_timeout(Duration::from_secs(2));
                release.send(())?;
                slow.join().unwrap()?;
                fast.join().unwrap();
                result??;
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                Ok(())
            },
        )
    }

    #[test]
    fn a_deadline_asks_a_connect_to_end_and_does_not_say_that_it_has() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::a_deadline_asks_a_connect_to_end_and_does_not_say_that_it_has"
            ),
            || {
                let fake = FakeNm::new([], false)?;
                let runtime = DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let status = |id: &str, owner| runtime.operations().status(id, owner);
                let (late, now) = mpsc::channel::<ConnectStep>();
                let id = runtime.start_connect(
                    "owner",
                    vec![],
                    connect_begun(),
                    move |_, operation| {
                        operation.step(connect_verifying());
                        operation.step(now.recv_timeout(Duration::from_secs(5)).unwrap());
                    },
                )?;
                wait_until(|| {
                    matches!(
                        status(&id, "owner"),
                        RequestStatus::Running { revision, last: Some(last), .. }
                            if revision.get() == 2
                                && last.revision == revision
                                && last.step == connect_verifying()
                    )
                });
                assert_eq!(status(&id, "other"), RequestStatus::Unknown);
                assert!(
                    runtime
                        .operations()
                        .told::<ConnectProgress>(&id, "other")
                        .is_none()
                );
                assert!(!runtime.cancel(&id, "other"));
                runtime.expire_connect(&id);
                assert!(matches!(
                    status(&id, "owner"),
                    RequestStatus::Running {
                        timed_out: true,
                        cancellation_requested: true,
                        ..
                    }
                ));
                // The deadline was first, so this link may open no sign-in page.
                late.send(connect_succeeded())?;
                wait_until(|| matches!(status(&id, "owner"), RequestStatus::Finished { .. }));
                let RequestStatus::Finished { revision, outcome } = status(&id, "owner") else {
                    unreachable!("it was seen just now")
                };
                assert_eq!((revision.get(), outcome.revision), (3, revision));
                assert_eq!(outcome.step, ConnectStep::Cancelled { timed_out: true });

                // The end can come before the work has let go of everything. A deadline or a
                // cancellation after it must not take the link away that stands now.
                let (release, wait) = mpsc::channel::<()>();
                let (looked, cancelled) = mpsc::channel();
                let done = runtime.start_connect(
                    "owner",
                    vec![],
                    connect_begun(),
                    move |_, operation| {
                        operation.step(connect_succeeded());
                        let _ = wait.recv_timeout(Duration::from_secs(5));
                        let _ = looked.send(operation.cancellation().load(Ordering::Acquire));
                    },
                )?;
                wait_until(|| matches!(status(&done, "owner"), RequestStatus::Finished { .. }));
                runtime.expire_connect(&done);
                assert!(!runtime.cancel(&done, "owner"));
                runtime.drop_owner("owner");
                assert_eq!(status(&done, "owner"), RequestStatus::Unknown);
                release.send(())?;
                assert!(!cancelled.recv()?);
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                let closed =
                    runtime.begin("scan", "owner", Arc::new(HotspotProgress::Preparing), {
                        |_, _| panic!("a closed lane ran an operation")
                    });
                assert!(closed.is_err());
                assert!(runtime.operations.is_empty());
                Ok(())
            },
        )
    }

    #[test]
    fn what_is_told_of_a_connect_never_goes_back_and_ends_once() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::what_is_told_of_a_connect_never_goes_back_and_ends_once"
            ),
            || {
                let fake = FakeNm::new([], false)?;
                let runtime = DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let attempt = || super::ConnectAttemptKey::new("fixture".into(), b"", false);
                let admission = runtime.begin_connect_attempt(attempt())?;
                let begin = || {
                    let (operations, nm) = (&runtime.operations, runtime.nm.scoped()?);
                    anyhow::Ok(operations.begin("connect", "owner", None, nm, connect_begun()))
                };
                let operation = begin()?;
                let id = operation.id().to_owned();
                let status = |runtime: &DaemonRuntime| runtime.operations().status(&id, "owner");
                assert!(matches!(
                    status(&runtime),
                    RequestStatus::Running { revision, last: Some(last), .. }
                        if revision == Revision::FIRST && last.step == ConnectStep::Accepted
                ));
                std::thread::scope(|scope| {
                    for _ in 0..4 {
                        scope.spawn(|| {
                            let (mut before, mut finished) = (Revision::FIRST, false);
                            for _ in 0..300 {
                                let (revision, over) = match status(&runtime) {
                                    RequestStatus::Running { revision, last, .. } => {
                                        assert_eq!(last.unwrap().revision, revision);
                                        (revision, false)
                                    }
                                    RequestStatus::Finished { revision, outcome } => {
                                        assert_eq!(outcome.revision, revision);
                                        (revision, true)
                                    }
                                    RequestStatus::Unknown => panic!("it was begun"),
                                };
                                assert!(revision >= before && (over || !finished));
                                (before, finished) = (revision, over);
                                std::thread::yield_now();
                            }
                        });
                    }
                    for _ in 0..100 {
                        assert!(operation.step(connect_verifying()).is_some());
                    }
                    let end = operation.step(connect_failed()).unwrap();
                    assert_eq!(end.revision.get(), 102);
                });
                let end = status(&runtime);
                assert!(matches!(
                    &end,
                    RequestStatus::Finished { revision, outcome }
                        if revision.get() == 102 && outcome.step == connect_failed()
                ));
                assert_eq!(operation.step(connect_succeeded()), None);
                assert_eq!(operation.step(connect_verifying()), None);
                assert_eq!(status(&runtime), end, "an end does not change");
                assert!(!runtime.cancel(&id, "owner"));
                assert!(!operation.cancellation().load(Ordering::Acquire));
                // Another attempt waits for this one to let go, and not for what is told.
                assert!(runtime.begin_connect_attempt(attempt()).is_err());
                drop(admission);
                assert!(runtime.begin_connect_attempt(attempt()).is_ok());

                drop(operation);
                assert_eq!(status(&runtime), end, "it can still be asked about");
                runtime.operations.forget_all();
                assert_eq!(status(&runtime), RequestStatus::Unknown);

                // One that broke off told no end, and does not run either.
                let broken = begin()?;
                let id = broken.id().to_owned();
                let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _broken = broken;
                    panic!("the work broke");
                }));
                assert!(broke.is_err());
                let after = runtime.operations().status(&id, "owner");
                assert_eq!(after, RequestStatus::Unknown);
                assert!(fake.state.lock().unwrap().activations.is_empty());
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                Ok(())
            },
        )
    }

    /// A person, the time limit and a NetworkManager that goes away can all ask a connect to
    /// end. The first of them is told, while it lets go and as its end.
    #[test]
    fn whoever_asked_first_is_the_end_of_a_connect() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::whoever_asked_first_is_the_end_of_a_connect"
            ),
            || {
                type Ask = fn(&DaemonRuntime, &str);
                let person: Ask = |runtime, id| assert!(runtime.cancel(id, "owner"));
                let time: Ask = |runtime, id| {
                    runtime.operations().expire(id);
                };
                let gone: Ask = |runtime, _| runtime.operations().cancel_unless_with(None);
                let cancelled = |timed_out| ConnectStep::Cancelled { timed_out };
                let fake = FakeNm::new([], false)?;
                let runtime = DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let mut wrong = Vec::new();
                for (first, others, asked, end) in [
                    (person, [time, gone], (true, false), cancelled(false)),
                    (person, [gone, time], (true, false), cancelled(false)),
                    (time, [person, gone], (true, true), cancelled(true)),
                    (time, [gone, person], (true, true), cancelled(true)),
                    (gone, [person, time], (false, false), ConnectStep::Lost),
                    (gone, [time, person], (false, false), ConnectStep::Lost),
                ] {
                    let (release, wait) = mpsc::channel::<()>();
                    let id = runtime.start_connect(
                        "owner",
                        vec![],
                        connect_begun(),
                        move |_, operation| {
                            operation.step(connect_verifying());
                            let _ = wait.recv_timeout(Duration::from_secs(5));
                            operation.step(connect_failed());
                        },
                    )?;
                    let status = || runtime.operations().status(&id, "owner");
                    wait_until(
                        || matches!(status(), RequestStatus::Running { revision, .. } if revision.get() == 2),
                    );
                    let mut flags = Vec::new();
                    for ask in [first].into_iter().chain(others) {
                        ask(&runtime, &id);
                        let RequestStatus::Running {
                            cancellation_requested,
                            timed_out,
                            ..
                        } = status()
                        else {
                            panic!("{:?}", status())
                        };
                        flags.push((cancellation_requested, timed_out));
                    }
                    release.send(())?;
                    wait_until(|| matches!(status(), RequestStatus::Finished { .. }));
                    let RequestStatus::Finished { outcome, .. } = status() else {
                        unreachable!("it was seen just now")
                    };
                    let told = (flags, outcome.step);
                    if told != (vec![asked; 3], end.clone()) {
                        wrong.push(format!("{told:?} instead of {asked:?}, {end:?}"));
                    }
                }
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                assert!(wrong.is_empty(), "{wrong:#?}");
                Ok(())
            },
        )
    }

    /// Nobody tells so much. If it came to that, a success that could not be told were none.
    #[test]
    fn a_connect_without_revisions_for_more_has_failed() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::a_connect_without_revisions_for_more_has_failed"
            ),
            || {
                let fake = FakeNm::new([], false)?;
                let last_but_one = || ConnectProgress {
                    revision: Revision::new(Revision::MAX.get() - 1).unwrap(),
                    ..connect_begun()
                };
                let (operation, told) = fake.operation(last_but_one())?;
                let end = operation.step(connect_verifying()).unwrap();
                assert_eq!(end.revision, Revision::MAX);
                assert!(matches!(end.step, ConnectStep::Failed(_)), "{end:?}");
                // What it does is given up as well.
                assert!(operation.cancellation().load(Ordering::Acquire));
                assert_eq!(operation.step(connect_succeeded()), None);
                assert_eq!(*told.borrow(), end);

                // For its end there is always one.
                let (operation, _told) = fake.operation(last_but_one())?;
                let end = operation.step(connect_succeeded()).unwrap();
                assert_eq!(end.revision, Revision::MAX);
                assert_eq!(end.step, connect_succeeded());
                Ok(())
            },
        )
    }

    #[test]
    fn the_end_of_a_connection_ends_what_it_began_and_nothing_else() -> anyhow::Result<()> {
        crate::test_support::workflows::isolated(
            concat!(
                module_path!(),
                "::the_end_of_a_connection_ends_what_it_began_and_nothing_else"
            ),
            || {
                let fake = FakeNm::new([], false)?;
                let runtime = DaemonRuntime::start(fake.nm, tokio::runtime::Handle::current())?;
                let begin = |owner| {
                    let (operations, nm) = (&runtime.operations, runtime.nm.scoped()?);
                    anyhow::Ok(operations.begin("connect", owner, None, nm, connect_begun()))
                };
                let (gone, stays) = (begin("gone")?, begin("stays")?);
                let cancelled = |operation: &super::Operation<ConnectProgress>| {
                    operation.cancellation().load(Ordering::Acquire)
                };
                runtime.drop_owner("gone");
                assert!(cancelled(&gone) && !cancelled(&stays));
                // Until its work has let go, whoever forgets the network waits for it.
                let id = gone.id().to_owned();
                let ids = std::slice::from_ref(&id);
                assert_eq!(runtime.wait_for_operations(ids, Duration::ZERO), ids);
                drop(gone);
                assert!(
                    runtime
                        .wait_for_operations(ids, Duration::from_secs(5))
                        .is_empty()
                );
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                assert!(cancelled(&stays));
                Ok(())
            },
        )
    }

    fn wait_until(is_so: impl Fn() -> bool) {
        for _ in 0..500 {
            if is_so() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it never became so");
    }
}
