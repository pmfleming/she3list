//! What a service holds.
use crate::{
    config::ReadOnly,
    error::{ImportError, ReadError, Unavailable, WriteError},
    guard::{self, Allowed},
    import::{self, Import, Imported},
    live::Expected,
    shared::{Begun, Command, Job, Shared, Work, Written},
    statement::{Row, Statement},
};
use std::{
    sync::Arc,
    time::Duration,
};
use store_logic::lifecycle::{self, Event, State};
use tokio::sync::{Semaphore, oneshot};

/// A namespace this process writes, whether or not it can be used now.
///
/// It has no method that reads or writes. Ask [`Namespace::ready`] first; that
/// is where a service has to say what it does without its store.
#[derive(Clone)]
pub struct Namespace {
    pub(crate) shared: Arc<Shared>,
    /// `None` when the store was never told about it.
    pub(crate) index: Option<usize>,
}

/// Queued work is always answered, unless the writer panicked while doing it.
fn writer_died() -> WriteError {
    WriteError::Uncertain("the writer failed".into())
}

/// A namespace that was usable a moment ago. Every operation can still fail,
/// because the database can go away at any time.
#[derive(Clone)]
pub struct Ready {
    shared: Arc<Shared>,
    index: usize,
}

fn unregistered() -> Unavailable {
    Unavailable {
        why: crate::Why::NotRegistered,
        detail: "the namespace was not registered with this store".into(),
    }
}

impl Namespace {
    /// The usable namespace, or the reason why there is none. Never waits.
    pub fn ready(&self) -> Result<Ready, Unavailable> {
        let index = self.index.ok_or_else(unregistered)?;
        let inner = self.shared.inner();
        if inner.stopped || inner.stop_by.is_some() {
            return Err(Unavailable::stopped());
        }
        let slot = &inner.slots[index];
        if !lifecycle::usable(slot.core) {
            return Err(slot.unavailable());
        }
        Ok(Ready {
            shared: Arc::clone(&self.shared),
            index,
        })
    }

    /// Wait until it can be used, but no longer than `limit`. For work that
    /// can wait; never for a service's start.
    pub async fn ready_within(&self, limit: Duration) -> Result<Ready, Unavailable> {
        let mut changes = self.shared.changes.subscribe();
        let wait = async {
            loop {
                changes.borrow_and_update();
                match self.ready() {
                    Ok(ready) => return Ok(ready),
                    Err(error) if changes.changed().await.is_err() => return Err(error),
                    Err(_) => {}
                }
            }
        };
        match tokio::time::timeout(limit, wait).await {
            Ok(result) => result,
            Err(_) => self.ready(),
        }
    }

    /// Bring a fenced or disabled namespace back. After an uncertain write the
    /// service must then read its data again: the write may be there or not.
    pub fn reopen(&self) {
        if let Some(index) = self.index {
            self.shared
                .event(index, Event::ReopenRequested, "the service asked for a reopen");
            self.shared.attend(|_| {});
        }
    }

    pub fn state(&self) -> Option<State> {
        let index = self.index?;
        Some(self.shared.inner().slots[index].core.state)
    }
}

impl Ready {
    fn check(&self, statements: &[Statement]) -> Result<u64, WriteError> {
        let registration = Arc::clone(&self.shared.inner().slots[self.index].registration);
        let mut bytes = 0_u64;
        for statement in statements {
            guard::check(&statement.sql, registration.name, Allowed::Write)
                .map_err(WriteError::NotAllowed)?;
            bytes = bytes.saturating_add(statement.bytes());
        }
        if bytes > registration.max_transaction_bytes {
            return Err(WriteError::TooLarge);
        }
        Ok(bytes)
    }

    /// Store all of it in one transaction, or nothing. Returns when it is on
    /// disk, or when it is certain that it is not, or [`WriteError::Uncertain`].
    pub async fn write(&self, statements: Vec<Statement>) -> Result<Written, WriteError> {
        let bytes = self.check(&statements)?;
        let (reply, answer) = oneshot::channel();
        let work = Work::Batch {
            statements,
            reply: Some(reply),
        };
        self.shared.submit(self.index, Job { work, bytes })?;
        answer.await.unwrap_or_else(|_| Err(writer_died()))
    }

    /// Queue it and go on. For logs: the only sign of a later failure is in
    /// the health counts. Never waits, so it can be called from anywhere.
    pub fn submit(&self, statements: Vec<Statement>) -> Result<(), WriteError> {
        let bytes = self.check(&statements)?;
        let work = Work::Batch {
            statements,
            reply: None,
        };
        self.shared.submit(self.index, Job { work, bytes })
    }

    /// Begin a transaction that reads before it writes. Its time limit runs
    /// from the moment this returns, and nothing else in this process or any
    /// other can write until it ends: do not wait for anything else inside.
    pub async fn transaction(&self) -> Result<Transaction, WriteError> {
        let (granted, grant) = oneshot::channel();
        let work = Work::Transaction { granted };
        self.shared.submit(self.index, Job { work, bytes: 0 })?;
        let begun = grant.await.map_err(|_| Unavailable::stopped())??;
        Ok(Transaction { begun })
    }

    /// Read from this namespace. Does not wait for writes.
    pub async fn query(&self, statement: Statement) -> Result<Vec<Row>, ReadError> {
        let mut results = self.query_all(vec![statement]).await?;
        Ok(results.pop().unwrap_or_default())
    }

    /// Several reads that all see the same state.
    pub async fn query_all(&self, statements: Vec<Statement>) -> Result<Vec<Vec<Row>>, ReadError> {
        let (name, permits) = {
            let inner = self.shared.inner();
            let slot = &inner.slots[self.index];
            if !lifecycle::usable(slot.core) {
                return Err(slot.unavailable().into());
            }
            (slot.registration.name, Arc::clone(&slot.reads))
        };
        read(&self.shared, permits, name, None, statements).await
    }

    /// Take over an old database file, once. The old file is not changed.
    /// Other writes wait while the rows are copied.
    pub async fn import(&self, import: Import) -> Result<Imported, ImportError> {
        let name = self.shared.inner().slots[self.index].registration.name;
        let layout = self.shared.layout.clone();
        let prepared =
            tokio::task::spawn_blocking(move || import::prepare(&layout, name, import))
                .await
                .map_err(|error| ImportError::Source(error.to_string()))??;
        let (reply, answer) = oneshot::channel();
        let work = Work::Import {
            prepared: Box::new(prepared),
            reply,
        };
        self.shared.submit(self.index, Job { work, bytes: 0 })?;
        answer
            .await
            .unwrap_or_else(|_| Err(writer_died().into()))
    }
}

/// A transaction in progress. Dropping it rolls it back.
#[must_use]
pub struct Transaction {
    begun: Begun,
}

impl Transaction {
    async fn send<T>(
        &mut self,
        command: impl FnOnce(oneshot::Sender<Result<T, WriteError>>) -> Command,
    ) -> Result<T, WriteError> {
        let (reply, answer) = oneshot::channel();
        // The channel holds one command and the last one was answered, so this
        // never blocks.
        let sent = self.begun.commands.try_send(command(reply)).is_ok();
        if sent && let Ok(result) = answer.await {
            return result;
        }
        // The writer hung up. It says why first; if it did not, it died, and
        // nobody knows what became of the transaction.
        Err(match self.begun.ended.get() {
            Some(error) => error.clone(),
            None => writer_died(),
        })
    }

    /// Returns the number of rows changed.
    pub async fn execute(&mut self, statement: Statement) -> Result<u64, WriteError> {
        self.send(|reply| Command::Run(statement, reply))
            .await
            .map(|output| output.changed)
    }

    pub async fn query(&mut self, statement: Statement) -> Result<Vec<Row>, WriteError> {
        self.send(|reply| Command::Run(statement, reply))
            .await
            .map(|output| output.rows.into_iter().map(Row).collect())
    }

    pub async fn commit(mut self) -> Result<Written, WriteError> {
        self.send(Command::Commit).await
    }

    pub async fn rollback(mut self) -> Result<(), WriteError> {
        self.send(Command::Rollback).await
    }
}

/// Reads a namespace, which may belong to another process.
#[derive(Clone)]
pub struct Reader {
    pub(crate) shared: Arc<Shared>,
    pub(crate) wanted: Arc<ReadOnly>,
    pub(crate) reads: Arc<Semaphore>,
}

impl Reader {
    pub async fn query(&self, statement: Statement) -> Result<Vec<Row>, ReadError> {
        let mut results = self.query_all(vec![statement]).await?;
        Ok(results.pop().unwrap_or_default())
    }

    /// Several reads that all see the same state. The namespace's identity and
    /// schema version are checked in the same state, every time, because its
    /// owner may be updated while this process runs.
    pub async fn query_all(&self, statements: Vec<Statement>) -> Result<Vec<Vec<Row>>, ReadError> {
        read(
            &self.shared,
            Arc::clone(&self.reads),
            self.wanted.name,
            Some(Arc::clone(&self.wanted)),
            statements,
        )
        .await
    }
}

async fn read(
    shared: &Arc<Shared>,
    permits: Arc<Semaphore>,
    name: &'static str,
    wanted: Option<Arc<ReadOnly>>,
    statements: Vec<Statement>,
) -> Result<Vec<Vec<Row>>, ReadError> {
    let limit = shared.config.read_limit;
    let permit = match tokio::time::timeout(limit, permits.acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        _ => return Err(ReadError::TimedOut),
    };
    let task_shared = Arc::clone(shared);
    let task = tokio::task::spawn_blocking(move || {
        // Held until the read has really ended, even if the caller is gone.
        let _permit = permit;
        let shared = task_shared;
        let live = shared.live().ok_or_else(|| {
            let inner = shared.inner();
            if inner.stopped {
                Unavailable::stopped()
            } else {
                Unavailable {
                    why: crate::Why::Waiting(lifecycle::Waiting::Unavailable),
                    detail: inner.detail.clone(),
                }
            }
        })?;
        let expected = wanted.as_ref().map(|wanted| Expected {
            name: wanted.name,
            identity: wanted.identity,
            versions: &wanted.versions,
        });
        let result = live.read(name, expected, &statements);
        drop(live);
        result.map_err(|unread| {
            if let Some(damage) = unread.damage {
                shared.attend(|inner| inner.damage = Some(damage));
            }
            unread.error
        })
    });
    task.await
        .unwrap_or_else(|error| Err(ReadError::Failed(error.to_string())))
}

