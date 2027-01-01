//! How many calls there may be at once: in all, of one method, and of one caller.
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use shelllist_daemon_core::MethodPolicy;

#[derive(Default)]
struct Taken {
    all: usize,
    methods: HashMap<u16, usize>,
    callers: HashMap<Arc<str>, usize>,
}

/// The places of one listener.
pub(super) struct Places {
    most: usize,
    taken: Mutex<Taken>,
}

/// One place, free again when this is dropped. The work has it and the answer that was not
/// written yet, so that a caller who does not read cannot pile up answers.
pub(super) struct Place {
    places: Arc<Places>,
    method: u16,
    caller: Arc<str>,
}

impl Places {
    pub(super) fn new(most: usize) -> Arc<Self> {
        Arc::new(Self {
            most,
            taken: Mutex::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` when one of the three has no more room.
    pub(super) fn take(
        self: &Arc<Self>,
        method: u16,
        caller: &Arc<str>,
        policy: &MethodPolicy,
    ) -> Option<Place> {
        let mut taken = self.lock();
        let of_method = taken.methods.get(&method).copied().unwrap_or(0);
        let of_caller = taken.callers.get(caller).copied().unwrap_or(0);
        if taken.all >= self.most
            || of_method >= policy.max_in_flight
            || of_caller >= policy.max_owner_in_flight
        {
            return None;
        }
        taken.all += 1;
        taken.methods.insert(method, of_method + 1);
        taken.callers.insert(caller.clone(), of_caller + 1);
        Some(Place {
            places: self.clone(),
            method,
            caller: caller.clone(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        fn release<K: Hash + Eq>(counts: &mut HashMap<K, usize>, key: &K) {
            if let Some(count) = counts.get_mut(key) {
                *count -= 1;
                if *count == 0 {
                    counts.remove(key);
                }
            }
        }
        let mut taken = self.places.lock();
        taken.all -= 1;
        release(&mut taken.methods, &self.method);
        release(&mut taken.callers, &self.caller);
    }
}

#[cfg(test)]
mod tests {
    use super::Places;
    use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

    #[test]
    fn each_of_the_three_limits_holds_and_a_place_is_free_again() {
        let policy = MethodPolicy {
            max_in_flight: 3,
            max_owner_in_flight: 2,
            ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::Public, "test")
        };
        let places = Places::new(4);
        let [a, b, c] = ["a", "b", "c"].map(Into::into);
        let first = places.take(1, &a, &policy).unwrap();
        let _second = places.take(1, &a, &policy).unwrap();
        assert!(places.take(2, &a, &policy).is_none(), "of this caller");
        let _third = places.take(1, &b, &policy).unwrap();
        assert!(places.take(1, &c, &policy).is_none(), "of this method");
        let _fourth = places.take(2, &b, &policy).unwrap();
        assert!(places.take(3, &c, &policy).is_none(), "in all");
        drop(first);
        drop(places.take(1, &a, &policy).unwrap());
        assert_eq!(places.lock().all, 3);
    }
}
