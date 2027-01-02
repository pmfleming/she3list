//! What is told without being asked for.
use std::{sync::Arc, time::Duration};

use clip_api::{
    clipboard::{HistoryChanged, Operation},
    refusals::NoOperation,
};
use futures_util::stream;
use shelllist_daemon_core::socket::{Answer, Never, Refused};
use shelllist_daemon_tokio::frames::States;
use tokio::sync::broadcast::error::RecvError;

use super::ClipDaemon;
use crate::api::ApiService;

/// Used only for backends that cannot signal changes (test fakes).
const HISTORY_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Safety net for a storage worker that dies without completing a write.
const HISTORY_HEARTBEAT: Duration = Duration::from_secs(30);

impl ClipDaemon {
    /// Every watch begins with a look of its own. Nobody else looks while nobody watches.
    pub(super) async fn history_states(&self) -> Answer<States<HistoryChanged>, Never> {
        let states = self.api.watch_history();
        // Why there is none is in the state.
        let _ = self.api.observe_history().await;
        States::of(states)
    }

    /// An operation from how it is now to its end. One that is over has a state too, and
    /// nothing after it.
    pub(super) fn steps(&self, id: &str, owner: &str) -> Answer<States<Operation>, NoOperation> {
        let steps = self.api.operation_steps();
        let first = self.api.operation(id, owner).map_err(Refused::Said)?;
        let (api, owner) = (Arc::clone(&self.api), owner.to_owned());
        let begun = (api, owner, steps, first.clone());
        let later = stream::unfold(begun, |(api, owner, mut steps, last)| async move {
            while !last.status.is_over() {
                let next = match steps.recv().await {
                    Ok(next) => next,
                    // The channel has the steps of all operations. What was lost here may be
                    // about others, so look.
                    Err(RecvError::Lagged(_)) => api.operation(&last.id, &owner).ok()?,
                    Err(RecvError::Closed) => return None,
                };
                if next.id == last.id && next.revision > last.revision {
                    return Some((next.clone(), (api, owner, steps, next)));
                }
            }
            None
        });
        States::new(&first, later)
    }
}

/// Looks whenever something was written.
pub(super) async fn observe_history(api: Arc<ApiService>) {
    // The daemon is the only writer, so storage tells us when the revision may
    // have changed; an idle history costs no queries.
    let mut changes = api.history_changes();
    let mut open = true;
    loop {
        match changes.as_mut() {
            Some(changes) if open => {
                let changed = tokio::time::timeout(HISTORY_HEARTBEAT, changes.changed()).await;
                open = !matches!(changed, Ok(Err(_)));
            }
            Some(_) => tokio::time::sleep(HISTORY_HEARTBEAT).await,
            None => tokio::time::sleep(HISTORY_POLL_INTERVAL).await,
        }
        if api.history_is_watched() {
            let _ = api.observe_history().await;
        }
    }
}
