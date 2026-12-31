use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};

pub(crate) use shelllist_daemon_tokio::{TaskGroup, catch_task as catch, spawn_named as spawn};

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
