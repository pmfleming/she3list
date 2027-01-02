#![doc = include_str!("../README.md")]
//!
//! ## Where things are
//!
//! `store-logic` decides; `engine` talks to Turso; `files` knows the names of
//! both layouts; `session` opens and recovers a file, alone or together with
//! other processes; `turns` keeps those apart; `writer` is the one thread that
//! writes to a file; `handle` is what a service holds.

mod choice;
mod config;
mod container;
mod directory;
mod engine;
mod error;
mod faults;
mod files;
mod guard;
mod handle;
mod health;
mod live;
mod namespaces;
mod session;
mod shared;
mod snapshots;
mod statement;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod turns;
mod writer;
mod written;

pub use choice::{Broken, NotDone, Problem};
pub use config::{Migration, ReadOnly, Registration, StoreConfig, TableLimit};
pub use error::{ReadError, Unavailable, Why, WriteError};
pub use handle::{Namespace, Reader, Ready, Transaction};
pub use health::{FileHealth, NamespaceHealth, SetAsideLog, StoreHealth};
pub use session::RecoveryRecord;
pub use shared::{Counts, Written};
pub use snapshots::SnapshotRecord;
pub use statement::{Row, Statement};
pub use store_logic::{
    directory::Files,
    lifecycle::{Refusal, State, Trouble, Waiting},
    queue::{Limits, Overflow},
    recovery::{Copies, Request},
};
pub use turso::Value;

use shared::Shared;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, oneshot};

/// This process's access to the project database. Clones share one writer for
/// each file; when the last one is dropped the writers finish what is queued and
/// stop.
pub struct Store {
    config: StoreConfig,
    /// One for each file that this process uses.
    parts: Arc<[Arc<Shared>]>,
    owners: Arc<AtomicUsize>,
}

impl Clone for Store {
    fn clone(&self) -> Self {
        self.owners.fetch_add(1, Ordering::Relaxed);
        Self {
            config: self.config.clone(),
            parts: Arc::clone(&self.parts),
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
        let parts = shared::divide(&config, namespaces);
        for shared in &parts {
            let writer = writer::Writer::new(Arc::clone(shared));
            let started = std::thread::Builder::new()
                .name("store-writer".into())
                .spawn(move || writer.run());
            if let Err(error) = started {
                tracing::error!(%error, "no thread for the store's writer");
                shared.file_closed(Waiting::Unavailable, &format!("no writer thread: {error}"));
                shared.attend(|inner| inner.stopped = true);
            }
        }
        Self {
            config,
            parts: parts.into(),
            owners: Arc::new(AtomicUsize::new(1)),
        }
    }

    /// The file a registered namespace is in, and its place there.
    fn place(&self, name: &str) -> Option<(Arc<Shared>, usize)> {
        self.parts.iter().find_map(|shared| {
            let inner = shared.inner();
            let mut slots = inner.slots.iter();
            let index = slots.position(|slot| slot.registration.name == name)?;
            Some((Arc::clone(shared), index))
        })
    }

    /// The handle of a namespace this process registered.
    pub fn namespace(&self, name: &str) -> Namespace {
        Namespace {
            place: self.place(name),
        }
    }

    /// Read a namespace that this or any other process writes. If every
    /// namespace has a file of its own, only this process's own can be read; the
    /// data of another has to be asked for at the process that writes it.
    pub fn reader(&self, wanted: ReadOnly) -> Reader {
        let shared = match self.config.files {
            Files::Shared => self.parts.first().map(Arc::clone),
            Files::PerNamespace => self.place(wanted.name).map(|(shared, _)| shared),
        };
        Reader {
            shared,
            wanted: Arc::new(wanted),
            reads: Arc::new(Semaphore::new(1)),
        }
    }

    /// Take a snapshot now and verify it. If every namespace has a file of its
    /// own, take one of each file that this process writes, and answer with one
    /// that failed, if any did; [`StoreHealth::files`] has all of them. Those
    /// that take none are left out ([`Registration::copies`]).
    pub async fn snapshot(&self) -> SnapshotRecord {
        let failed = |why: &str| SnapshotRecord {
            attempted_ms: files::now_ms(),
            result: Err(why.into()),
        };
        let mut answers = Vec::with_capacity(self.parts.len());
        let taking = |shared: &&Arc<Shared>| shared.layout.copies == Copies::Snapshots;
        for shared in self.parts.iter().filter(taking) {
            let (request, answer) = oneshot::channel();
            shared.attend(|inner| inner.snapshot_requests.push(request));
            answers.push(answer);
        }
        let deadline = tokio::time::Instant::now() + self.config.open_wait.saturating_mul(2);
        let mut worst: Option<SnapshotRecord> = None;
        for answer in answers {
            let record = match tokio::time::timeout_at(deadline, answer).await {
                Ok(Ok(record)) => record,
                Ok(Err(_)) | Err(_) => failed("the database is not open"),
            };
            if worst.as_ref().is_none_or(|worst| worst.result.is_ok()) {
                worst = Some(record);
            }
        }
        worst.unwrap_or_else(|| {
            failed(if self.parts.is_empty() {
                "this process has no database"
            } else {
                "no namespace of this process takes snapshots"
            })
        })
    }

    /// Ask every process to close the database, so that the first one to have
    /// it alone checks it. A sound one is opened again. A damaged one waits for a
    /// person's choice, see [`Namespace::broken`]. If every namespace has a file
    /// of its own, this is about those of this process.
    pub fn request_check(&self, reason: &str) -> std::io::Result<()> {
        for shared in self.parts.iter() {
            session::raise_marker(&shared.layout, reason)?;
            shared.attend(|_| {});
        }
        Ok(())
    }

    pub fn health(&self) -> StoreHealth {
        health::of(&self.parts)
    }

    fn stop(&self, limit: Duration) {
        let by = Instant::now() + limit;
        for shared in self.parts.iter() {
            shared.attend(|inner| inner.stop_by = Some(by));
        }
    }

    /// Finish what is queued, for at most `limit`, then close the database.
    /// Returns whether everything has ended.
    pub async fn shutdown(self, limit: Duration) -> bool {
        self.stop(limit);
        let ended = async {
            for shared in self.parts.iter() {
                let mut changes = shared.changes.subscribe();
                while !shared.inner().stopped {
                    if changes.changed().await.is_err() {
                        break;
                    }
                }
            }
        };
        // Closing itself takes a moment more than the queue.
        tokio::time::timeout(limit + Duration::from_secs(5), ended)
            .await
            .is_ok()
    }
}
