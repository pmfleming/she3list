//! Searches for devices. Each belongs to the connection that began it, and an adapter searches
//! as long as one of them needs it.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use bt_api::{
    MAX_ENDED_OPERATIONS, OPERATION_RETENTION_SECONDS,
    model::Snapshot,
    params::StartScan,
    refusals::{NoRequest, NoScan, Trouble},
    requests::{MOST_SEARCHES, MOST_SEARCHES_OF_ONE, Scan, ScanState, ScansStopped},
};
use shelllist_daemon_core::{
    RecentResults,
    socket::{Answer, NotDone, Refused},
};
use shelllist_daemon_tokio::frames::refusal;
use tokio::{sync::watch, task::JoinHandle};

use crate::{
    backend::{BluetoothBackend, fault, said_as},
    board::Board,
    places::{Place, Places},
};

/// The daemon searches for at least a second and at most a minute.
const TIMEOUT_MS: std::ops::RangeInclusive<u64> = 1_000..=60_000;
const RETENTION: Duration = Duration::from_secs(OPERATION_RETENTION_SECONDS);
/// Between two times that BlueZ is asked to end a search.
const AGAIN: Duration = Duration::from_secs(2);

struct Searching {
    worker: JoinHandle<()>,
    owner: String,
    adapter_keys: Vec<String>,
    scan: Scan,
    /// Its watches end when this is dropped. `None`: it has its end, and BlueZ still searches.
    steps: Option<watch::Sender<Scan>>,
    _place: Place,
}

struct State {
    active: HashMap<String, Searching>,
    /// Nobody sends into these any more, but what was sent last is still there.
    ended: RecentResults<watch::Receiver<Scan>>,
}

#[derive(Clone)]
pub(super) struct ScanCoordinator(Arc<Inner>);

struct Inner {
    backend: Arc<dyn BluetoothBackend>,
    sequence: AtomicU64,
    places: Places,
    state: Mutex<State>,
    transition: tokio::sync::Mutex<()>,
    /// Of everybody, and without the snapshots.
    board: Board<Scan>,
}

impl ScanCoordinator {
    pub(super) fn new(backend: Arc<dyn BluetoothBackend>) -> Self {
        Self(Arc::new(Inner {
            backend,
            sequence: AtomicU64::new(1),
            places: Places::new(MOST_SEARCHES, MOST_SEARCHES_OF_ONE),
            state: Mutex::new(State {
                active: HashMap::new(),
                ended: RecentResults::new(MAX_ENDED_OPERATIONS, Some(RETENTION)),
            }),
            transition: tokio::sync::Mutex::default(),
            board: Board::default(),
        }))
    }

    pub(super) fn watch(&self) -> watch::Receiver<Vec<Scan>> {
        self.0.board.watch()
    }

    pub(super) fn list(&self) -> Vec<Scan> {
        self.0.board.list()
    }

    /// Whether the daemon still has to do with it.
    #[cfg(test)]
    pub(super) fn contains(&self, request_id: &str) -> bool {
        self.0.state().active.contains_key(request_id)
    }

    /// One search from how it is now to its end, also if it is over.
    pub(super) fn follow(
        &self,
        request_id: &str,
        owner: &str,
    ) -> Answer<watch::Receiver<Scan>, NoRequest> {
        let mut state = self.0.state();
        let active = state.active.get(request_id);
        let active = active.filter(|it| it.owner == owner);
        let steps = active.and_then(|it| it.steps.as_ref());
        let steps = match steps {
            Some(steps) => Some(steps.subscribe()),
            None => state.ended.get_owned(request_id, Some(owner)).cloned(),
        };
        steps.ok_or(Refused::Said(NoRequest::NotKnown))
    }

    pub(super) async fn start(&self, params: StartScan, owner: &str) -> Answer<Scan, NoScan> {
        let StartScan {
            adapter_key,
            timeout_ms,
        } = params;
        let timeout_ms = timeout_ms.clamp(*TIMEOUT_MS.start(), *TIMEOUT_MS.end());
        let adapter = adapter_key.as_deref();
        tracing::info!(?adapter, timeout_ms, "Bluetooth scan requested");
        // BlueZ does not count them: an adapter that searches already is not asked again.
        let place = self.0.places.take(owner);
        let place = place.ok_or(Refused::NotDone(NotDone::Busy))?;
        let _transition = self.0.transition.lock().await;
        let started = self.0.backend.set_scanning(adapter, true).await;
        let snapshot = started.map_err(|error| {
            tracing::warn!(?adapter, error = %format!("{error:#}"), "Bluetooth scan failed to start");
            said_as(refusal::<Trouble>(error), NoScan::Said)
        })?;
        let adapter_keys = searching_adapters(&snapshot, adapter);
        if adapter_keys.is_empty() {
            tracing::warn!(
                ?adapter,
                "no powered adapter searches after the start of a scan"
            );
            if let Err(error) = self.0.backend.set_scanning(adapter, false).await {
                tracing::warn!(%error, "could not roll back an unconfirmed Bluetooth scan start");
            }
            return Err(Refused::Said(NoScan::NotSearching));
        }
        let number = self.0.sequence.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("scan-{number}");
        tracing::info!(%request_id, ?adapter, timeout_ms, "Bluetooth scan started");
        let scan = Scan {
            request_id: request_id.clone(),
            adapter_key,
            timeout_ms,
            state: ScanState::Searching,
            snapshot: Some(Arc::new(snapshot)),
        };
        let mut state = self.0.state();
        // It waits for `state`, and so finds itself there.
        let (inner, id) = (Arc::clone(&self.0), request_id.clone());
        let worker = crate::task::spawn("scan-timeout", async move {
            tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            inner.time_is_up(&id).await;
        });
        let searching = Searching {
            worker,
            owner: owner.to_owned(),
            adapter_keys,
            scan: scan.clone(),
            steps: Some(watch::Sender::new(scan.clone())),
            _place: place,
        };
        state.active.insert(request_id, searching);
        self.0.show(&scan);
        Ok(scan)
    }

    /// Ends the waiting for the searches that still run. The backend ends the searches.
    pub(super) async fn shutdown(&self) {
        let running = std::mem::take(&mut self.0.state().active);
        for search in running.into_values() {
            search.worker.abort();
            let _ = search.worker.await;
        }
    }

    pub(super) async fn stop_owner(&self, owner: &str) {
        let ids: Vec<_> = {
            let state = self.0.state();
            let owned = state.active.iter().filter(|(_, it)| it.owner == owner);
            owned.map(|(id, _)| id.clone()).collect()
        };
        for id in ids {
            if self.stop(Some(&id), owner).await.is_err() {
                tracing::warn!(request_id = %id, "could not end a scan whose caller has gone");
            }
        }
    }

    /// Gives the searches as they ended: that one, or all of this caller.
    pub(super) async fn stop(
        &self,
        request_id: Option<&str>,
        owner: &str,
    ) -> Answer<ScansStopped, NoRequest> {
        let _transition = self.0.transition.lock().await;
        let (selected, adapters) = select(&self.0.state().active, |id, search| {
            search.owner == owner && request_id.is_none_or(|requested| requested == id)
        });
        if selected.is_empty() {
            tracing::warn!(?request_id, "no scan to stop");
            return Err(Refused::Said(NoRequest::NotKnown));
        }
        tracing::info!(
            ?request_id,
            count = selected.len(),
            "stopping Bluetooth scans"
        );
        let stopped = stop_adapters(&self.0.backend, &adapters).await;
        let snapshot = Arc::new(stopped.map_err(refusal)?);
        let mut state = self.0.state();
        let mut ended = Vec::new();
        for id in &selected {
            if let Some(search) = state.active.remove(id) {
                search.worker.abort();
                let after = Some(Arc::clone(&snapshot));
                let scan = self.0.end(&mut state, search, ScanState::Cancelled, after);
                ended.push(Scan {
                    snapshot: None,
                    ..scan
                });
            }
        }
        Ok(ScansStopped {
            scans: ended,
            after: snapshot,
        })
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn show(&self, scan: &Scan) {
        self.board.put(Scan {
            snapshot: None,
            ..scan.clone()
        });
    }

    /// Gives a search its end, unless it has one already, and says how it ended.
    fn end(
        &self,
        state: &mut State,
        mut search: Searching,
        how: ScanState,
        after: Option<Arc<Snapshot>>,
    ) -> Scan {
        self.say_the_end(state, &mut search, how, after);
        search.scan
    }

    fn say_the_end(
        &self,
        state: &mut State,
        search: &mut Searching,
        how: ScanState,
        after: Option<Arc<Snapshot>>,
    ) {
        let Some(steps) = search.steps.take() else {
            return;
        };
        search.scan.state = how;
        search.scan.snapshot = after;
        steps.send_replace(search.scan.clone());
        let (id, owner) = (search.scan.request_id.clone(), search.owner.clone());
        state.ended.record(id, Some(owner), steps.subscribe());
        self.show(&search.scan);
    }

    /// Ends a search, and tries again until BlueZ does that. The first time counts for whoever
    /// watches.
    async fn time_is_up(&self, request_id: &str) {
        loop {
            {
                let _transition = self.transition.lock().await;
                let (selected, adapters) = select(&self.state().active, |id, _| id == request_id);
                if selected.is_empty() {
                    return;
                }
                let stopped = stop_adapters(&self.backend, &adapters);
                let stopped = crate::task::catch("Bluetooth scan completion", stopped).await;
                let mut state = self.state();
                let Some(mut search) = state.active.remove(request_id) else {
                    return;
                };
                match stopped {
                    Ok(snapshot) => {
                        tracing::info!(%request_id, "Bluetooth scan completed");
                        let after = Some(Arc::new(snapshot));
                        self.end(&mut state, search, ScanState::Completed, after);
                        return;
                    }
                    Err(error) => {
                        tracing::warn!(%request_id, error = %format!("{error:#}"), "BlueZ did not end a scan; trying again");
                        if search.steps.is_some() {
                            let how = ScanState::Failed(fault(error));
                            self.say_the_end(&mut state, &mut search, how, None);
                        }
                        state.active.insert(request_id.to_owned(), search);
                    }
                }
            }
            tokio::time::sleep(AGAIN).await;
        }
    }
}

// Both explicit stops and timeout cleanup preserve adapters leased by other scans.
fn select(
    searches: &HashMap<String, Searching>,
    chosen: impl Fn(&str, &Searching) -> bool,
) -> (Vec<String>, Vec<String>) {
    let mut ids = Vec::new();
    let mut retained = HashSet::new();
    let mut adapters = HashSet::new();
    for (id, search) in searches {
        if chosen(id, search) {
            ids.push(id.clone());
            adapters.extend(&search.adapter_keys);
        } else {
            retained.extend(&search.adapter_keys);
        }
    }
    let adapters = adapters.difference(&retained);
    let mut adapters: Vec<_> = adapters.map(|key| (*key).clone()).collect();
    // Stable ordering also makes the first backend failure deterministic.
    adapters.sort();
    ids.sort();
    (ids, adapters)
}

fn searching_adapters(snapshot: &Snapshot, requested: Option<&str>) -> Vec<String> {
    let adapters = snapshot.adapters.iter().filter(|adapter| {
        adapter.powered && adapter.discovering && requested.is_none_or(|key| adapter.key == key)
    });
    adapters.map(|adapter| adapter.key.clone()).collect()
}

async fn stop_adapters(
    backend: &Arc<dyn BluetoothBackend>,
    adapter_keys: &[String],
) -> Result<Snapshot> {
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
