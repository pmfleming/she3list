//! How much may go on at once.
//!
//! The last quarter of the places is for owners that have none yet. So a few that take all they
//! may have cannot shut out the next one: that would take as many owners as there are places in
//! that quarter. An owner is a program with all its connections, or a device that sends files.
//! Every caller is of the same user, who can always start more programs.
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

    /// `None`: there is none left for this owner.
    pub(crate) fn take(&self, owner: &str) -> Option<Place> {
        let mut taken = locked(&self.taken);
        let of_all: usize = taken.values().sum();
        let of_one = taken.get(owner).copied().unwrap_or_default();
        let for_newcomers = if of_one == 0 {
            0
        } else {
            self.limits.total / 4
        };
        if of_all + for_newcomers >= self.limits.total || of_one >= self.limits.per_owner {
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

#[cfg(test)]
impl Places {
    pub(crate) fn taken(&self) -> usize {
        locked(&self.taken).values().sum()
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
    fn nobody_is_shut_out_by_a_few() {
        let places = Places::new(16, 6);
        let take = |owner: &str| {
            let taken: Vec<_> = std::iter::from_fn(|| places.take(owner)).collect();
            taken
        };
        let (first, second, third) = (take("one"), take("two"), take("three"));
        assert_eq!((first.len(), second.len(), third.len()), (6, 6, 1));
        let more: Vec<_> = ["four", "five", "six"].map(take).into();
        assert!(more.iter().all(|it| it.len() == 1));
        assert!(places.take("seven").is_none(), "there are sixteen");
        drop(first);
        assert_eq!(take("three").len(), 2, "up to the last quarter");
    }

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
