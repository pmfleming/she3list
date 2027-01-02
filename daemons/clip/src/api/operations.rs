//! Bounded owner registry. Backend snapshots, not broadcast payloads, are truth.
use crate::{
    backend::{BackendError, BackendErrorKind, BackendResult},
    model::{OperationResult, OperationStatus},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

pub(super) const RETENTION: Duration = Duration::from_secs(clip_api::OPERATION_RETENTION_SECONDS);
const MAX_ACTIVE: usize = 64;
const MAX_OWNER_ACTIVE: usize = 16;
const MAX_RECORDS: usize = clip_api::MAX_OPERATIONS;

pub(super) struct Record {
    pub owner: String,
    /// Its `revision` counts the states that were recorded here.
    pub operation: OperationResult,
    pub updated: Instant,
}
impl Record {
    pub fn active(&self) -> bool {
        self.operation.status == OperationStatus::Started
    }

    /// Whether this is another state than the one before.
    pub fn becomes(&mut self, mut current: OperationResult) -> bool {
        current.revision = self.operation.revision;
        if self.operation == current {
            return false;
        }
        current.revision += 1;
        self.operation = current;
        self.updated = Instant::now();
        true
    }
}

#[derive(Default)]
pub(super) struct Book {
    pub records: HashMap<String, Record>,
    pending: HashMap<String, String>,
}

pub(super) struct Reservation {
    book: Weak<Mutex<Book>>,
    id: String,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(book) = self.book.upgrade() {
            lock(&book).pending.remove(&self.id);
        }
    }
}

/// Records are plain data, so the book stays usable after a panic elsewhere.
pub(super) fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Book {
    pub fn prune(&mut self) {
        self.records
            .retain(|_, record| record.active() || record.updated.elapsed() < RETENTION);
    }

    pub fn reserve(book: &Arc<Mutex<Self>>, owner: &str) -> BackendResult<Reservation> {
        let mut state = lock(book);
        state.prune();
        let mut active = state.pending.len();
        let mut own = state.pending.values().filter(|it| *it == owner).count();
        for record in state.records.values().filter(|record| record.active()) {
            active += 1;
            own += usize::from(record.owner == owner);
        }
        if active >= MAX_ACTIVE || own >= MAX_OWNER_ACTIVE {
            return Err(BackendError::new(
                BackendErrorKind::Busy,
                "Too many active clipboard operations",
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        state.pending.insert(id.clone(), owner.to_owned());
        Ok(Reservation {
            book: Arc::downgrade(book),
            id,
        })
    }

    pub fn register(&mut self, operation: OperationResult, owner: String) {
        self.prune();
        if self.records.len() >= MAX_RECORDS
            && let Some(id) = self
                .records
                .iter()
                .filter(|(_, record)| !record.active())
                .min_by_key(|(_, record)| record.updated)
                .map(|(id, _)| id.clone())
        {
            self.records.remove(&id);
        }
        self.records.insert(
            operation.id.clone(),
            Record {
                owner,
                operation,
                updated: Instant::now(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{OperationKind, completed};

    #[test]
    fn admission_retention_and_abandoned_reservations_are_bounded() {
        let book = Arc::new(Mutex::new(Book::default()));
        let mut reservations = Vec::new();
        for owner in ["a", "b", "c", "d"] {
            reservations
                .extend((0..MAX_OWNER_ACTIVE).map(|_| Book::reserve(&book, owner).unwrap()));
            let refused = Book::reserve(&book, owner).err().unwrap();
            assert_eq!(refused.kind, BackendErrorKind::Busy);
        }
        assert!(Book::reserve(&book, "e").is_err());
        drop(reservations);
        assert!(book.lock().unwrap().pending.is_empty());
        let mut state = book.lock().unwrap();
        for _ in 0..300 {
            state.register(completed(OperationKind::Wipe, "done"), "a".into());
        }
        assert_eq!(state.records.len(), MAX_RECORDS);
        let active = state.records.values_mut().next().unwrap();
        active.operation.status = OperationStatus::Started;
        for record in state.records.values_mut() {
            record.updated = Instant::now() - RETENTION;
        }
        state.prune();
        assert_eq!(state.records.len(), 1);
        assert!(state.records.values().all(Record::active));
        drop(state);
        let _pending: Vec<_> = (1..MAX_OWNER_ACTIVE)
            .map(|_| Book::reserve(&book, "a").unwrap())
            .collect();
        assert!(Book::reserve(&book, "a").is_err());
        assert!(Book::reserve(&book, "b").is_ok());
    }

    #[test]
    fn every_state_has_a_higher_number_and_the_same_one_none() {
        let begun = completed(OperationKind::Screenshot, "begun");
        let mut record = Record {
            owner: "a".into(),
            operation: begun.clone(),
            updated: Instant::now(),
        };
        assert!(!record.becomes(begun.clone()));
        let done = OperationResult {
            message: "done".into(),
            ..begun
        };
        assert!(record.becomes(done.clone()));
        assert_eq!(record.operation.revision, 2);
        assert!(!record.becomes(done));
    }
}
