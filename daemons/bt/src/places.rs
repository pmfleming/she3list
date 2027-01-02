//! How much may go on at once.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use shelllist_daemon_core::OperationLimits;

/// The taken places of each owner.
type Taken = Arc<Mutex<HashMap<String, usize>>>;

/// So many for everybody together, and so many for each owner.
pub(crate) struct Places {
    limits: OperationLimits,
    taken: Taken,
}

/// Is free again when this is dropped.
pub(crate) struct Place {
    owner: String,
    taken: Taken,
}

fn locked(taken: &Taken) -> MutexGuard<'_, HashMap<String, usize>> {
    taken.lock().unwrap_or_else(|p| p.into_inner())
}

impl Places {
    pub(crate) fn new(total: usize, per_owner: usize) -> Self {
        Self {
            limits: OperationLimits { total, per_owner },
            taken: Taken::default(),
        }
    }

    /// `None`: there is none left, for this owner or for anybody.
    pub(crate) fn take(&self, owner: &str) -> Option<Place> {
        let mut taken = locked(&self.taken);
        let of_all: usize = taken.values().sum();
        let of_one = taken.get(owner).copied().unwrap_or_default();
        if of_all >= self.limits.total || of_one >= self.limits.per_owner {
            tracing::warn!(of_all, of_one, "too much at once; nothing more is begun");
            return None;
        }
        taken.insert(owner.to_owned(), of_one + 1);
        Some(Place {
            owner: owner.to_owned(),
            taken: Arc::clone(&self.taken),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = locked(&self.taken);
        if let Some(count) = taken.get_mut(&self.owner) {
            *count -= 1;
            if *count == 0 {
                taken.remove(&self.owner);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_taken_once_and_free_again() {
        let places = Places::new(3, 2);
        let first = places.take("one").unwrap();
        let _second = places.take("one").unwrap();
        assert!(places.take("one").is_none());
        let third = places.take("two").unwrap();
        assert!(places.take("two").is_none(), "there are three");
        drop(first);
        let _fourth = places.take("one").unwrap();
        drop(third);
        assert!(places.take("one").is_none());
        let _fifth = places.take("three").unwrap();
        assert_eq!(locked(&places.taken).len(), 2, "one is remembered for ever");
    }
}
