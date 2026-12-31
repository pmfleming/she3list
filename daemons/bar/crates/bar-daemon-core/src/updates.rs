//! Compatibility transport to the independent update owner. No storage access.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use crate::{model::UpdateState, state::StateStore};
use anyhow::Result;
pub(crate) use shelllist_update_session::client::open;

const RETRY_INITIAL: Duration = Duration::from_secs(2);
const RETRY_MAXIMUM: Duration = Duration::from_secs(60);

pub(crate) async fn refresh_default(store: &StateStore) -> Result<UpdateState> {
    let value = shelllist_update_session::client::refresh().await?;
    store.update_updates(value.clone()).await;
    Ok(value)
}

pub(crate) async fn monitor(store: StateStore) {
    // Halved so the first retry after an absence still waits RETRY_INITIAL.
    let mut delay = RETRY_INITIAL / 2;
    loop {
        let connected = AtomicBool::new(false);
        let result = shelllist_update_session::client::watch(|value| {
            connected.store(true, Ordering::Relaxed);
            let store = store.clone();
            async move { store.replace_updates(value).await }
        })
        .await;
        // The error state deduplicates, so an absent owner does not republish
        // UPDATES on every retry; only real transitions reach subscribers.
        store
            .update_updates(UpdateState {
                error: Some(
                    result
                        .err()
                        .map_or_else(|| "Update service disconnected".into(), |e| e.to_string()),
                ),
                ..Default::default()
            })
            .await;
        delay = next_delay(delay, connected.load(Ordering::Relaxed));
        tokio::time::sleep(delay).await;
    }
}

/// Back off while the owner stays absent; retry promptly after a session
/// that did connect, since owner replacement is the common reason it ended.
fn next_delay(previous: Duration, connected: bool) -> Duration {
    if connected {
        RETRY_INITIAL
    } else {
        (previous * 2).min(RETRY_MAXIMUM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_backs_off_while_absent_and_resets_after_a_connection() {
        let mut delay = RETRY_INITIAL;
        let mut seen = Vec::new();
        for _ in 0..7 {
            delay = next_delay(delay, false);
            seen.push(delay.as_secs());
        }
        assert_eq!(seen, [4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(next_delay(RETRY_MAXIMUM, true), RETRY_INITIAL);
    }

    async fn revision(store: &StateStore) -> u64 {
        store
            .read(|s| s.publications[crate::protocol::stream::UPDATES].revision)
            .await
    }

    #[tokio::test]
    async fn a_changed_signal_publishes_updates_exactly_once() {
        let store = StateStore::default();
        let start = revision(&store).await;
        let value = UpdateState {
            error: Some("changed".into()),
            ..Default::default()
        };
        store.replace_updates(value.clone()).await;
        assert_eq!(
            revision(&store).await,
            start + 1,
            "one publication per signal"
        );
        // An unchanged value still publishes: history may have changed.
        store.replace_updates(value).await;
        assert_eq!(revision(&store).await, start + 2);
    }

    #[tokio::test]
    async fn a_repeated_absence_error_does_not_republish() {
        let store = StateStore::default();
        let absent = UpdateState {
            error: Some("Update service disconnected".into()),
            ..Default::default()
        };
        store.update_updates(absent.clone()).await;
        let after_first = revision(&store).await;
        store.update_updates(absent).await;
        assert_eq!(revision(&store).await, after_first);
    }
}
