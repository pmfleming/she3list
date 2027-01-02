//! What is under way, for everybody who watches it.
use crate::time;
use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::watch;
use update_api::overview::UpdateState;

/// The number of the history is 0 until somebody has looked, and never after that.
#[derive(Debug)]
pub struct StateStore {
    told: watch::Sender<UpdateState>,
    looks: AtomicU64,
    /// The look that was told last.
    last_look: Mutex<u64>,
}

impl Default for StateStore {
    fn default() -> Self {
        Self {
            told: watch::Sender::new(UpdateState::default()),
            looks: AtomicU64::new(0),
            last_look: Mutex::new(0),
        }
    }
}

/// One look at what root has written down. Two can go on at one time.
pub struct Look(u64);

impl StateStore {
    pub fn subscribe(&self) -> watch::Receiver<UpdateState> {
        self.told.subscribe()
    }

    pub fn is_known(&self) -> bool {
        self.told.borrow().history != 0
    }

    /// The last one that was read. It may be a little old.
    pub fn last(&self) -> UpdateState {
        self.told.borrow().clone()
    }

    pub fn look(&self) -> Look {
        Look(self.looks.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// Tells what `look` has found, unless a later one was quicker: what that found stays.
    pub fn found(&self, Look(look): Look, state: UpdateState) -> UpdateState {
        let last = self.last_look.lock();
        let mut last = last.unwrap_or_else(PoisonError::into_inner);
        if look < *last {
            return self.last();
        }
        *last = look;
        self.publish(state)
    }

    /// Tells it, when it is another one, and gives it back with the number of the history.
    pub fn publish(&self, mut state: UpdateState) -> UpdateState {
        self.told.send_if_modified(|last| {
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
        self.told.send_if_modified(|last| {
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
    fn what_an_earlier_look_finds_does_not_replace_what_a_later_one_has_found() {
        let store = StateStore::default();
        let (early, late) = (store.look(), store.look());
        let state = |awaits_restart| UpdateState {
            awaits_restart,
            ..UpdateState::default()
        };
        assert!(store.found(late, state(true)).awaits_restart);
        assert!(store.found(early, state(false)).awaits_restart);
        assert!(store.last().awaits_restart);
        assert!(!store.found(store.look(), state(false)).awaits_restart);
    }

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
