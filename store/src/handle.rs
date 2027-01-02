//! What a service holds.
use crate::{
    choice::{Broken, NotDone},
    config::ReadOnly,
    error::{ReadError, Unavailable, WriteError},
    guard::{self, Allowed},
    live::Expected,
    shared::{Begun, Command, Job, Shared, Work, Written},
    statement::{Row, Statement},
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use store_logic::{
    lifecycle::{self, Event, State},
    recovery::Request,
};
use tokio::sync::{Semaphore, oneshot, watch};

/// A namespace this process writes, whether or not it can be used now.
///
/// It has no method that reads or writes. Ask [`Namespace::ready`] first; that
/// is where a service has to say what it does without its store.
#[derive(Clone)]
pub struct Namespace {
    /// `None` when the store was never told about it.
    pub(crate) place: Option<(Arc<Shared>, usize)>,
}

/// Queued work is always answered, unless the writer panicked while doing it.
fn writer_died() -> WriteError {
    WriteError::Uncertain("the writer failed".into())
}

/// A namespace that was usable a moment ago. Every operation can still fail,
/// because the database can go away at any time. When it has come back, this
/// handle stays refused, with [`Waiting::Reopening`](lifecycle::Waiting::Reopening),
/// because what its service remembers may not be in the database any more: get
/// another one from [`Namespace::ready`], and read everything again if
/// [`Ready::opening`] is another number. Only when the same file was closed for a
/// moment, after a write of somebody else in the shared file for example, the
/// handle goes on working, and what was queued is written.
#[derive(Clone)]
pub struct Ready {
    shared: Arc<Shared>,
    index: usize,
    opening: u64,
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
        let (shared, index) = self.place.as_ref().ok_or_else(unregistered)?;
        let index = *index;
        let inner = shared.inner();
        if inner.stopped || inner.stop_by.is_some() {
            return Err(Unavailable::stopped());
        }
        let slot = &inner.slots[index];
        if !lifecycle::usable(slot.core) {
            return Err(slot.unavailable());
        }
        Ok(Ready {
            shared: Arc::clone(shared),
            index,
            opening: slot.openings,
        })
    }

    /// Wait until it can be used, but no longer than `limit`. For work that
    /// can wait; never for a service's start.
    pub async fn ready_within(&self, limit: Duration) -> Result<Ready, Unavailable> {
        let (shared, _) = self.place.as_ref().ok_or_else(unregistered)?;
        let mut changes = shared.changes.subscribe();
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
        if let Some((shared, index)) = &self.place {
            shared.event(
                *index,
                Event::ReopenRequested,
                "the service asked for a reopen",
            );
            shared.attend(|_| {});
        }
    }

    /// Why the database cannot be opened and what can be done about it, if that
    /// is so. Nothing happens to it until somebody chooses: show this to the
    /// person, and give the answer to [`Namespace::recover`].
    pub fn broken(&self) -> Option<Broken> {
        let (shared, _) = self.place.as_ref()?;
        shared.inner().broken.clone()
    }

    /// Carry out what a person has chosen for the database that
    /// [`Namespace::broken`] describes; `found_ms` is the one from there.
    ///
    /// `Ok`: the namespace can be used again. What was replaced and what was lost
    /// is in [`crate::FileHealth::last_recovery`]. The service must read its data
    /// again. A sound database is never replaced: if a new look finds it sound,
    /// it is opened as it is, whatever was asked for. If that look finds another
    /// problem than the one that was asked about, nothing is done either, and the
    /// new question is in [`NotDone::StillBroken`]. When it is open, this also
    /// lifts what [`Namespace::reopen`] would.
    ///
    /// [`NotDone::Unavailable`]: something else keeps the namespace from being
    /// used, for example another process that has it, or a migration that fails.
    /// The database may have been replaced all the same.
    ///
    /// This can take as long as copying the database. If other processes have to
    /// close it first, they get [`crate::StoreConfig::open_wait`] for that. Whoever
    /// stops waiting does not stop the work, and if the process ends in the middle,
    /// the next one finishes it.
    ///
    /// If all namespaces share one file, this is about the data of all of them.
    pub async fn recover(&self, found_ms: i64, request: Request) -> Result<(), NotDone> {
        self.answer(found_ms, request, false).await
    }

    /// Use the database without a log that is not its own ([`crate::Problem::ForeignLog`]) or
    /// that is missing ([`crate::Problem::MissingLog`]), for data that are worth no question.
    ///
    /// The database stays. A log that is not its own is set aside first, and
    /// [`crate::FileHealth::foreign_logs`] says where it lies. If its own one is missing
    /// then, that is the next question, and this answers that one as well. For every other
    /// problem this is [`Request::TryAgain`]. All that [`Namespace::recover`] says holds here.
    pub async fn go_on_without_log(&self, found_ms: i64) -> Result<(), NotDone> {
        self.answer(found_ms, Request::TryAgain, true).await
    }

    async fn answer(
        &self,
        found_ms: i64,
        request: Request,
        without_log: bool,
    ) -> Result<(), NotDone> {
        let (shared, index) = self.place.as_ref().ok_or_else(unregistered)?;
        let answer = shared.ask(*index, found_ms, request, without_log)?;
        answer.await.unwrap_or_else(|_| {
            // The writer ended before the work did.
            Err(Unavailable::stopped().into())
        })
    }

    /// Hear of every change of state, to tell others: mark the value as seen,
    /// look at `ready` and `broken`, then wait for the next change. The number
    /// means nothing. `None`: the store was never told about the namespace.
    pub fn changes(&self) -> Option<watch::Receiver<u64>> {
        let (shared, _) = self.place.as_ref()?;
        Some(shared.changes.subscribe())
    }

    pub fn state(&self) -> Option<State> {
        let (shared, index) = self.place.as_ref()?;
        Some(shared.inner().slots[*index].core.state)
    }
}

impl Ready {
    /// Which opening this is: one more each time the namespace has become ready
    /// in this process, for whatever reason, also when it comes back by itself
    /// and nobody saw it gone. The database may be another one then, older or
    /// empty. So a service that keeps rows in memory notes this number when it
    /// reads them, and reads them again when it sees another one.
    pub fn opening(&self) -> u64 {
        self.opening
    }

    /// The directory for large contents, if it was asked for
    /// ([`crate::Registration::with_contents`]). Only this user can read it, and it is
    /// there whenever this handle works.
    ///
    /// The store never looks inside. Write a file completely, with `sync_all`
    /// under a temporary name and a rename, before the row that names it; delete
    /// the row before the file. Then a crash leaves at most a file that no row
    /// names, and the service deletes those when it starts. After a snapshot was
    /// restored there can also be rows whose file is gone: snapshots do not
    /// contain these files.
    pub fn contents(&self) -> Option<PathBuf> {
        let layout = &self.shared.layout;
        layout.with_contents.then(|| layout.contents())
    }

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
        self.shared
            .submit(self.index, self.opening, Job { work, bytes })?;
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
        self.shared
            .submit(self.index, self.opening, Job { work, bytes })
    }

    /// Begin a transaction that reads before it writes. Its time limit runs
    /// from the moment this returns, and nobody else can write to the same file
    /// until it ends, in this process or any other: do not wait for anything
    /// else inside.
    pub async fn transaction(&self) -> Result<Transaction, WriteError> {
        let (granted, grant) = oneshot::channel();
        let work = Work::Transaction { granted };
        self.shared
            .submit(self.index, self.opening, Job { work, bytes: 0 })?;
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
            slot.usable(self.opening)?;
            (slot.registration.name, Arc::clone(&slot.reads))
        };
        read(&self.shared, permits, name, None, statements).await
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

/// Reads a namespace. If all of them share one file, it may belong to another
/// process. Otherwise only this process's own can be read, and every read of
/// another ends with [`ReadError::OwnedElsewhere`].
#[derive(Clone)]
pub struct Reader {
    /// The file it is in, if this process may open that.
    pub(crate) shared: Option<Arc<Shared>>,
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
        let theirs = || ReadError::OwnedElsewhere(self.wanted.name.to_owned());
        let shared = self.shared.as_ref().ok_or_else(theirs)?;
        if shared.layout.only.is_some() {
            // Registered here, but another process was first.
            let elsewhere = State::Waiting(lifecycle::Waiting::OwnedElsewhere);
            if shared.inner().slots[0].core.state == elsewhere {
                return Err(theirs());
            }
        }
        read(
            shared,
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
