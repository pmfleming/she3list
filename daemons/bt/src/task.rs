use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock, Weak},
    time::Duration,
};

use tokio::{
    sync::watch,
    task::{JoinError, JoinSet},
};

pub(crate) use shelllist_daemon_tokio::{TaskGroup, catch_task as catch, spawn_named as spawn};

/// Whether the daemon stops. What it does for a caller at that moment ends there, as it
/// would with the process.
#[derive(Clone, Default)]
pub(crate) struct Stopping(Arc<watch::Sender<bool>>);

impl Stopping {
    /// For work that the end of the daemon waits for. Nothing once the stop has begun.
    pub(crate) fn enter(&self) -> Option<impl Sized + use<>> {
        let place = self.0.subscribe();
        let stops = *place.borrow();
        (!stops).then_some(place)
    }

    /// Does `work`, or as much of it as is done when the daemon stops.
    pub(crate) async fn unless<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = self.begun() => None,
            done = work => Some(done),
        }
    }

    pub(crate) fn begin(&self) {
        self.0.send_replace(true);
    }

    /// Returns when the stop begins.
    pub(crate) async fn begun(&self) {
        let _ = self.0.subscribe().wait_for(|stopping| *stopping).await;
    }

    /// Returns when all work has ended. More of it does not begin.
    pub(crate) async fn stop(&self) {
        self.begin();
        self.0.closed().await;
    }
}

/// Waits for the end of `what`, and leaves it if that does not come within `limit`: a stop
/// of the daemon waits for nothing without a limit.
pub(crate) async fn within<T>(
    limit: Duration,
    what: &str,
    end: impl Future<Output = T>,
) -> Option<T> {
    let ended = tokio::time::timeout(limit, end).await;
    if ended.is_err() {
        tracing::warn!(
            ?limit,
            "{what} did not end in time; bt-daemon stops without it"
        );
    }
    ended.ok()
}

/// Tasks that end by themselves, and get the time to do so when the daemon stops.
#[derive(Default)]
pub(crate) struct Finishing(Mutex<Tasks>);

#[derive(Default)]
struct Tasks {
    closed: bool,
    running: JoinSet<()>,
}

impl Finishing {
    fn tasks(&self) -> MutexGuard<'_, Tasks> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks();
        while let Some(ended) = tasks.running.try_join_next() {
            report(ended);
        }
        if !tasks.closed {
            tasks.running.spawn(task);
        }
    }

    /// Waits for the tasks that run, and ends those that need longer than `limit`.
    pub(crate) async fn finish(&self, limit: Duration) {
        let mut running = {
            let mut tasks = self.tasks();
            tasks.closed = true;
            std::mem::take(&mut tasks.running)
        };
        let finished = async {
            while let Some(ended) = running.join_next().await {
                report(ended);
            }
        };
        let _ = tokio::time::timeout(limit, finished).await;
        running.shutdown().await;
    }
}

fn report(ended: Result<(), JoinError>) {
    if let Err(error) = ended {
        tracing::error!(%error, "background task did not finish");
    }
}

/// Device serialization also covers resume policy and native audio operations.
pub(crate) fn device_gate(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    mutation_gate(&format!("device:{key}"))
}

/// Serialize submitted adapter settings, including legacy single-setting requests.
pub(crate) fn adapter_gate(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    mutation_gate(&format!("adapter:{key}"))
}

fn mutation_gate(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    static GATES: OnceLock<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let mut gates = GATES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    gates.retain(|_, gate| gate.strong_count() > 0);
    if let Some(gate) = gates.get(key).and_then(Weak::upgrade) {
        return gate;
    }
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    gates.insert(key.to_owned(), Arc::downgrade(&gate));
    gate
}

/// Completes one change notification: `false` once the sender is gone,
/// otherwise waits `delay` and drains the burst that arrived meanwhile.
/// A lagged receiver still observed a change.
pub(crate) async fn settle_changes(
    received: Result<(), tokio::sync::broadcast::error::RecvError>,
    receiver: &mut tokio::sync::broadcast::Receiver<()>,
    delay: std::time::Duration,
) -> bool {
    if matches!(
        received,
        Err(tokio::sync::broadcast::error::RecvError::Closed)
    ) {
        return false;
    }
    tokio::time::sleep(delay).await;
    while receiver.try_recv().is_ok() {}
    true
}

/// Waits for the next coalesced change; `false` once the sender is gone.
pub(crate) async fn next_change(
    receiver: &mut tokio::sync::broadcast::Receiver<()>,
    delay: std::time::Duration,
) -> bool {
    let received = receiver.recv().await;
    settle_changes(received, receiver, delay).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use tokio::sync::broadcast;

    /// The end waits for what has begun, and nothing more begins.
    #[tokio::test]
    async fn a_stop_waits_for_what_has_entered() {
        let stopping = super::Stopping::default();
        let inside = stopping.enter().expect("nothing stops yet");
        let mut stop = std::pin::pin!(stopping.stop());
        assert!(futures::poll!(&mut stop).is_pending());
        assert!(stopping.enter().is_none());
        drop(inside);
        stop.await;
    }

    #[tokio::test(start_paused = true)]
    async fn changes_coalesce_bursts_survive_lag_and_stop_when_closed() {
        let (sender, mut receiver) = broadcast::channel(2);
        for _ in 0..4 {
            sender.send(()).unwrap();
        }
        // Lagged still means "changed"; the burst is drained in one step.
        assert!(super::next_change(&mut receiver, Duration::from_millis(80)).await);
        assert!(receiver.try_recv().is_err());
        sender.send(()).unwrap();
        drop(sender);
        assert!(super::next_change(&mut receiver, Duration::ZERO).await);
        assert!(!super::next_change(&mut receiver, Duration::ZERO).await);
    }
}
