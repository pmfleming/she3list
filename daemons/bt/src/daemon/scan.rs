use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bt_api::{
    model::Snapshot,
    params::ScanParams,
    replies::{ErrorCode, Refusal, ScanReply},
    requests::{Active, ScanEvent, event, stage},
};
use tokio::{
    sync::{Mutex, broadcast},
    task::JoinHandle,
};

use crate::{
    api::{self, Answer},
    backend::BluetoothBackend,
};

/// The daemon searches for at least a second and at most a minute.
const TIMEOUT_MS: std::ops::RangeInclusive<u64> = 1_000..=60_000;

struct ScanTask {
    handle: JoinHandle<()>,
    owner: String,
    adapter_keys: Vec<String>,
    event: ScanEvent,
}

#[derive(Clone)]
pub(super) struct ScanCoordinator {
    backend: Arc<dyn BluetoothBackend>,
    sequence: Arc<AtomicU64>,
    tasks: Arc<Mutex<HashMap<String, ScanTask>>>,
    transition: Arc<Mutex<()>>,
    events: broadcast::Sender<ScanEvent>,
}

impl ScanCoordinator {
    pub(super) fn new(backend: Arc<dyn BluetoothBackend>) -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            backend,
            sequence: Arc::new(AtomicU64::new(1)),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            transition: Arc::new(Mutex::new(())),
            events,
        }
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<ScanEvent> {
        self.events.subscribe()
    }

    pub(super) async fn snapshot(&self) -> Active<ScanEvent> {
        let tasks = self.tasks.lock().await;
        let active = tasks.values().map(|task| task.event.clone()).collect();
        Active { active }
    }

    #[cfg(test)]
    pub(super) async fn contains(&self, request_id: &str) -> bool {
        self.tasks.lock().await.contains_key(request_id)
    }

    pub(super) async fn is_owned_by(&self, request_id: &str, owner: &str) -> bool {
        self.tasks
            .lock()
            .await
            .get(request_id)
            .is_some_and(|task| task.owner == owner)
    }

    pub(super) async fn start(&self, params: ScanParams, owner: &str) -> Answer<ScanReply> {
        let (adapter_key, timeout_ms) = match params {
            ScanParams::Start {
                adapter_key,
                timeout_ms,
            } => (
                adapter_key,
                timeout_ms.clamp(*TIMEOUT_MS.start(), *TIMEOUT_MS.end()),
            ),
            ScanParams::Stop { request_id } => {
                return self.stop_owned(request_id.as_deref(), owner).await;
            }
        };
        tracing::info!(?adapter_key, timeout_ms, "Bluetooth scan requested");
        let _transition = self.transition.lock().await;
        let snapshot = match self
            .backend
            .set_scanning(adapter_key.as_deref(), true)
            .await
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(?adapter_key, error = %error, error_chain = %format!("{error:#}"), "Bluetooth scan failed to start");
                return Err(Refusal::new(
                    ErrorCode::ScanStartFailed,
                    format!("{error:#}"),
                ));
            }
        };
        let snapshot = Arc::new(snapshot);
        let adapter_keys = powered_adapter_keys(&snapshot, adapter_key.as_deref());
        if adapter_keys.is_empty() {
            tracing::warn!(
                ?adapter_key,
                "Bluetooth scan did not enter discovery on a powered adapter"
            );
            if let Err(error) = self
                .backend
                .set_scanning(adapter_key.as_deref(), false)
                .await
            {
                tracing::warn!(%error, "could not roll back an unconfirmed Bluetooth scan start");
            }
            return Err(Refusal::new(
                ErrorCode::ScanStartFailed,
                "Bluetooth discovery did not start on a powered adapter",
            ));
        }
        let request_id = format!("scan-{}", self.sequence.fetch_add(1, Ordering::Relaxed));
        tracing::info!(%request_id, ?adapter_key, timeout_ms, "Bluetooth scan started");
        let running = ScanEvent {
            event: event::STARTED.into(),
            request_id: request_id.clone(),
            adapter_key: adapter_key.clone(),
            state: stage::RUNNING.into(),
            timeout_ms: Some(timeout_ms),
            snapshot: Some(Arc::clone(&snapshot)),
            error: None,
        };
        let handle = self.spawn_timeout(request_id.clone(), adapter_key, timeout_ms);
        self.tasks.lock().await.insert(
            request_id,
            ScanTask {
                handle,
                owner: owner.to_owned(),
                adapter_keys,
                event: running.clone(),
            },
        );
        let _ = self.events.send(running.clone());
        Ok(ScanReply::Started {
            scan: Box::new(running),
            snapshot,
        })
    }

    fn spawn_timeout(
        &self,
        task_id: String,
        task_adapter: Option<String>,
        timeout_ms: u64,
    ) -> JoinHandle<()> {
        let tasks = Arc::clone(&self.tasks);
        let backend = Arc::clone(&self.backend);
        let transition = Arc::clone(&self.transition);
        let events = self.events.clone();
        crate::task::spawn("scan-timeout", async move {
            tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            // Taking the adapter consumes the right to publish a terminal event.
            let mut terminal_adapter = Some(task_adapter);
            loop {
                let _transition = transition.lock().await;
                let (selected, adapters) = select_scans(&*tasks.lock().await, Some(&task_id), None);
                if selected.is_empty() {
                    return;
                }
                let result = crate::task::catch(
                    "Bluetooth scan completion",
                    stop_adapters(&backend, &adapters),
                )
                .await;
                let completed = result.is_ok();
                if completed {
                    tasks.lock().await.remove(&task_id);
                    tracing::info!(%task_id, "Bluetooth scan cleanup succeeded");
                }
                if let Some(adapter) = terminal_adapter.take() {
                    let _ = events.send(terminal_event(task_id.clone(), adapter, result));
                }
                if completed {
                    return;
                }
                tracing::warn!(%task_id, "Bluetooth scan cleanup is retrying");
                drop(_transition);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
    }

    /// Ends the waiting for the searches that still run. The backend ends the searches.
    pub(super) async fn shutdown(&self) {
        let running = std::mem::take(&mut *self.tasks.lock().await);
        for task in running.into_values() {
            task.handle.abort();
            let _ = task.handle.await;
        }
    }

    pub(super) async fn stop_owner(&self, owner: &str) {
        let request_ids = self
            .tasks
            .lock()
            .await
            .iter()
            .filter(|(_, task)| task.owner == owner)
            .map(|(request_id, _)| request_id.clone())
            .collect::<Vec<_>>();
        for request_id in request_ids {
            if self.stop(Some(&request_id)).await.is_err() {
                tracing::warn!(%owner, %request_id, "could not release scan after its D-Bus owner disappeared");
            }
        }
    }

    pub(super) async fn stop(&self, request_id: Option<&str>) -> Answer<ScanReply> {
        self.stop_selected(request_id, None).await
    }

    pub(super) async fn stop_owned(
        &self,
        request_id: Option<&str>,
        owner: &str,
    ) -> Answer<ScanReply> {
        self.stop_selected(request_id, Some(owner)).await
    }

    async fn stop_selected(
        &self,
        request_id: Option<&str>,
        owner: Option<&str>,
    ) -> Answer<ScanReply> {
        let _transition = self.transition.lock().await;
        let (selected_ids, adapters_to_stop) =
            select_scans(&*self.tasks.lock().await, request_id, owner);
        if selected_ids.is_empty() {
            tracing::warn!(
                ?request_id,
                "Bluetooth scan stop did not match an active scan"
            );
            return Err(Refusal::new(
                ErrorCode::RequestNotFound,
                "No matching scan is active",
            ));
        }
        tracing::info!(
            ?request_id,
            count = selected_ids.len(),
            "stopping Bluetooth scan sessions"
        );
        let last_snapshot = match stop_adapters(&self.backend, &adapters_to_stop).await {
            Ok(snapshot) => Arc::new(snapshot),
            Err(error) => {
                tracing::warn!(%error, error_chain = %format!("{error:#}"), "could not stop Bluetooth discovery");
                return Err(Refusal::new(
                    ErrorCode::ScanStopFailed,
                    format!("{error:#}"),
                ));
            }
        };
        let removed = {
            let mut tasks = self.tasks.lock().await;
            selected_ids
                .iter()
                .filter_map(|id| tasks.remove(id))
                .collect::<Vec<_>>()
        };
        for task in removed {
            task.handle.abort();
            let mut terminal = task.event;
            terminal.event = event::CANCELLED.into();
            terminal.state = event::CANCELLED.into();
            terminal.timeout_ms = None;
            terminal.snapshot = Some(Arc::clone(&last_snapshot));
            let _ = self.events.send(terminal);
        }
        Ok(ScanReply::Stopped {
            stopped: request_id.map(str::to_owned),
            snapshot: last_snapshot,
        })
    }
}

// Both explicit stops and timeout cleanup preserve adapters leased by other scans.
// Deduplicate borrowed adapter keys before allocating the owned stop list.
fn select_scans(
    tasks: &HashMap<String, ScanTask>,
    request_id: Option<&str>,
    owner: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    let mut ids = Vec::new();
    let mut retained = HashSet::new();
    let mut adapters = HashSet::new();
    for (id, task) in tasks {
        if request_id.is_none_or(|requested| requested == id)
            && owner.is_none_or(|owner| task.owner == owner)
        {
            ids.push(id.clone());
            adapters.extend(&task.adapter_keys);
        } else {
            retained.extend(&task.adapter_keys);
        }
    }
    let mut adapters = adapters
        .difference(&retained)
        .map(|key| (*key).clone())
        .collect::<Vec<_>>();
    adapters.sort(); // Stable ordering also makes the first backend failure deterministic.
    (ids, adapters)
}

fn terminal_event(
    request_id: String,
    adapter_key: Option<String>,
    result: anyhow::Result<Snapshot>,
) -> ScanEvent {
    let (snapshot, error, state) = match result {
        Ok(snapshot) => {
            tracing::info!(%request_id, "Bluetooth scan completed");
            (Some(Arc::new(snapshot)), None, event::COMPLETED)
        }
        Err(error) => {
            tracing::warn!(%request_id, error = %error, error_chain = %format!("{error:#}"), "Bluetooth scan completion failed");
            (None, Some(api::failure(&error)), event::FAILED)
        }
    };
    ScanEvent {
        event: state.into(),
        request_id,
        adapter_key,
        state: state.into(),
        timeout_ms: None,
        snapshot,
        error,
    }
}

fn powered_adapter_keys(snapshot: &Snapshot, requested: Option<&str>) -> Vec<String> {
    snapshot
        .adapters
        .iter()
        .filter(|adapter| {
            adapter.powered && adapter.discovering && requested.is_none_or(|key| adapter.key == key)
        })
        .map(|adapter| adapter.key.clone())
        .collect()
}

async fn stop_adapters(
    backend: &Arc<dyn BluetoothBackend>,
    adapter_keys: &[String],
) -> anyhow::Result<Snapshot> {
    let mut result = Ok(None);
    for adapter_key in adapter_keys {
        // Attempt every adapter, preserving the first error or the last snapshot.
        let current = backend.set_scanning(Some(adapter_key), false).await;
        result = result.and(current.map(Some));
    }
    match result? {
        Some(snapshot) => Ok(snapshot),
        None => backend.snapshot().await,
    }
}
