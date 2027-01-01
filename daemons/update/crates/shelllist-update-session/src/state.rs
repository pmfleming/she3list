//! What is under way, for everybody who watches it.
use crate::time;
use tokio::sync::watch;
use update_api::overview::UpdateState;

/// The number of the history is 0 until somebody has looked, and never after that.
#[derive(Debug)]
pub struct StateStore(watch::Sender<UpdateState>);

impl Default for StateStore {
    fn default() -> Self {
        Self(watch::Sender::new(UpdateState::default()))
    }
}

impl StateStore {
    pub fn subscribe(&self) -> watch::Receiver<UpdateState> {
        self.0.subscribe()
    }

    pub fn is_known(&self) -> bool {
        self.0.borrow().history != 0
    }

    /// The last one that was read. It may be a little old.
    pub fn last(&self) -> UpdateState {
        self.0.borrow().clone()
    }

    /// Tells it, when it is another one, and gives it back with the number of the history.
    pub fn publish(&self, mut state: UpdateState) -> UpdateState {
        self.0.send_if_modified(|last| {
            state.history = match last.history {
                // The daemon was started again, and the history may be another one.
                0 => time::unix_ms().max(1),
                known => known,
            };
            let changed = *last != state;
            last.clone_from(&state);
            changed
        });
        state
    }

    /// The history is another one. Before anybody has looked there is nothing to tell.
    pub fn history_changed(&self) {
        self.0.send_if_modified(|last| {
            let known = last.history != 0;
            last.history += u64::from(known);
            known
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_state_or_another_history_is_told() {
        let store = StateStore::default();
        let mut states = store.subscribe();
        let told = |states: &mut watch::Receiver<UpdateState>| {
            let told = states.has_changed().unwrap();
            states.mark_unchanged();
            told
        };
        store.history_changed();
        assert!(!told(&mut states) && !store.is_known());
        let state = UpdateState {
            available: true,
            history: 7,
            ..UpdateState::default()
        };
        let first = store.publish(state.clone());
        assert!(told(&mut states) && store.is_known());
        assert_ne!(first.history, 7, "the number belongs to the store");
        store.publish(state.clone());
        assert!(!told(&mut states), "it is the same one");
        store.history_changed();
        assert!(told(&mut states));
        let next = store.publish(state);
        assert!(!told(&mut states));
        assert_eq!(next.history, first.history + 1);
        assert_eq!(store.last(), next);
    }
}
