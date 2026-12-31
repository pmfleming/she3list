#![doc = include_str!("../README.md")]
//!
//! ## Where things are
//!
//! `store-logic` decides; `engine` talks to Turso; `session` opens and
//! recovers the file together with other processes; `writer` is the one thread
//! that writes; `handle` is what a service holds.

mod config;
mod container;
mod engine;
mod error;
mod faults;
mod files;
mod guard;
mod handle;
mod health;
mod import;
mod live;
mod namespaces;
mod session;
mod shared;
mod snapshots;
mod statement;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod writer;

pub use config::{Migration, ReadOnly, Registration, StoreConfig, TableLimit};
pub use error::{ImportError, ReadError, Unavailable, Why, WriteError};
pub use handle::{Namespace, Reader, Ready, Transaction};
pub use health::{NamespaceHealth, StoreHealth};
pub use import::{Import, ImportTable, Imported};
pub use session::RecoveryRecord;
pub use shared::{Counts, Written};
pub use snapshots::SnapshotRecord;
pub use statement::{Row, Statement};
pub use store_logic::{
    lifecycle::{Refusal, State, Trouble, Waiting},
    queue::{Limits, Overflow},
};
pub use turso::Value;

use shared::Shared;
use std::{
    sync::{Arc, atomic::{AtomicUsize, Ordering}},
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, oneshot};

/// This process's access to the project database. Clones share one writer; when
/// the last one is dropped the writer finishes what is queued and stops.
pub struct Store {
    shared: Arc<Shared>,
    owners: Arc<AtomicUsize>,
}

impl Clone for Store {
    fn clone(&self) -> Self {
        self.owners.fetch_add(1, Ordering::Relaxed);
        Self {
            shared: Arc::clone(&self.shared),
            owners: Arc::clone(&self.owners),
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.owners.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.stop(Duration::from_secs(5));
        }
    }
}

impl Store {
    /// Start the writer and return at once. This cannot fail and does not wait
    /// for the database: whatever is wrong shows in the namespaces' states.
    pub fn start(config: StoreConfig, namespaces: Vec<Registration>) -> Self {
        let shared = Arc::new(Shared::new(config, namespaces));
        let writer = writer::Writer::new(Arc::clone(&shared));
        let started = std::thread::Builder::new()
            .name("store-writer".into())
            .spawn(move || writer.run());
        if let Err(error) = started {
            tracing::error!(%error, "no thread for the store's writer");
            shared.file_closed(Waiting::Unavailable, &format!("no writer thread: {error}"));
            shared.attend(|inner| inner.stopped = true);
        }
        Self {
            shared,
            owners: Arc::new(AtomicUsize::new(1)),
        }
    }

    /// The handle of a namespace this process registered.
    pub fn namespace(&self, name: &str) -> Namespace {
        let index = self
            .shared
            .inner()
            .slots
            .iter()
            .position(|slot| slot.registration.name == name);
        Namespace {
            shared: Arc::clone(&self.shared),
            index,
        }
    }

    /// Read a namespace that this or any other process writes.
    pub fn reader(&self, wanted: ReadOnly) -> Reader {
        Reader {
            shared: Arc::clone(&self.shared),
            wanted: Arc::new(wanted),
            reads: Arc::new(Semaphore::new(1)),
        }
    }

    /// Take a snapshot now and verify it.
    pub async fn snapshot(&self) -> SnapshotRecord {
        let (request, answer) = oneshot::channel();
        self.shared
            .attend(|inner| inner.snapshot_requests.push(request));
        let limit = self.shared.config.open_wait.saturating_mul(2);
        match tokio::time::timeout(limit, answer).await {
            Ok(Ok(record)) => record,
            Ok(Err(_)) | Err(_) => SnapshotRecord {
                attempted_ms: files::now_ms(),
                result: Err("the database is not open".into()),
            },
        }
    }

    /// Ask every process to close the database, so that the first one to have
    /// it alone checks it and, if it is damaged, restores a snapshot.
    pub fn request_recovery(&self, reason: &str) -> std::io::Result<()> {
        session::raise_marker(&self.shared.layout, reason)?;
        self.shared.attend(|_| {});
        Ok(())
    }

    pub fn health(&self) -> StoreHealth {
        health::of(&self.shared)
    }

    fn stop(&self, limit: Duration) {
        self.shared
            .attend(|inner| inner.stop_by = Some(Instant::now() + limit));
    }

    /// Finish what is queued, for at most `limit`, then close the database.
    /// Returns whether everything has ended.
    pub async fn shutdown(self, limit: Duration) -> bool {
        self.stop(limit);
        let mut changes = self.shared.changes.subscribe();
        let ended = async {
            while !self.shared.inner().stopped {
                if changes.changed().await.is_err() {
                    break;
                }
            }
        };
        // Closing itself takes a moment more than the queue.
        tokio::time::timeout(limit + Duration::from_secs(5), ended)
            .await
            .is_ok()
    }
}
