//! What the update worker reads for this daemon: a program of its own for each question, with
//! one connection to this one. Nobody who asks names a program or an argument of it.
use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use shelllist_daemon_core::{
    BlockingCaller,
    api::{Call, CallTo, Daemon},
    blocking_caller::{CannotConnect, NoAnswer},
    socket::{Never, NotDone, Refused, Unknown},
};
use tokio::{
    process::{Child, Command},
    sync::Semaphore,
};
use update_api::{UpdateReader, refusals::NoWorker};

/// Less than what the callers of this daemon wait, and more than the worker takes at most.
pub(crate) const PATIENCE: Duration = Duration::from_millis(4500);
/// So long a worker may take to end what it has started, after nobody waits any more.
const LEAVING: Duration = Duration::from_millis(300);
/// So many run at one time. Who comes later waits, within its own time.
static SLOTS: Semaphore = Semaphore::const_new(8);

/// Why the other side has not done it.
#[derive(Debug)]
pub(crate) enum Unanswered<E> {
    Worker(NoWorker),
    Refused(Refused<E>),
}

impl<E> Unanswered<E> {
    /// As a refusal of the method that had asked.
    pub(crate) fn said(self, worker: impl FnOnce(NoWorker) -> E) -> Refused<E> {
        match self {
            Self::Worker(why) => Refused::Said(worker(why)),
            Self::Refused(refused) => refused,
        }
    }
}

impl Unanswered<Never> {
    /// The same where the question itself is never refused.
    pub(crate) fn any<E>(self) -> Unanswered<E> {
        match self {
            Self::Worker(why) => Unanswered::Worker(why),
            Self::Refused(refused) => Unanswered::Refused(match refused {
                Refused::Said(never) => match never {},
                Refused::Invalid { field, rule } => Refused::Invalid { field, rule },
                Refused::NotDone(why) => Refused::NotDone(why),
                Refused::Unknown(why) => Refused::Unknown(why),
                Refused::Failed { ticket } => Refused::Failed { ticket },
            }),
        }
    }
}

pub(crate) fn cannot_connect<E>(why: CannotConnect) -> Unanswered<E> {
    Unanswered::Worker(match why {
        CannotConnect::Mismatch(_) => NoWorker::OtherBuild,
        CannotConnect::Silent | CannotConnect::Closed => NoWorker::Silent,
        CannotConnect::NotRunning | CannotConnect::Failed(_) => NoWorker::NotReached,
    })
}

/// Why there is no answer. `lost` is for when it was asked and nobody knows what it did.
fn no_answer<M: Call>(
    why: NoAnswer<M::Refused>,
    lost: impl FnOnce(Unknown) -> Unanswered<M::Refused>,
) -> Unanswered<M::Refused> {
    match why {
        NoAnswer::Refused(refused) => Unanswered::Refused(refused),
        NoAnswer::Unwritable(_) => Unanswered::Refused(Refused::NotDone(NotDone::TooLarge {
            most: M::MOST_PARAMS,
        })),
        NoAnswer::Late => lost(Unknown::Late),
        NoAnswer::Closed
        | NoAnswer::BadFrame(_)
        | NoAnswer::Unreadable(_)
        | NoAnswer::Failed(_) => lost(Unknown::Unconfirmed),
    }
}

/// Starts `worker`, asks it one thing, and has the answer within `patience`.
///
/// The work is a task of its own, so that a question that nobody waits for any more also ends
/// its worker as it should be.
pub(crate) async fn ask<M>(
    worker: &Path,
    params: M::Params,
    patience: Duration,
) -> Result<M::Result, Unanswered<M::Refused>>
where
    M: CallTo<UpdateReader> + 'static,
    M::Params: Send + 'static,
    M::Result: Send + 'static,
    M::Refused: Send + 'static,
{
    let end = Instant::now() + patience;
    let worker = worker.to_owned();
    let silent = || Unanswered::Worker(NoWorker::Silent);
    let asking = async move {
        let waiting = tokio::time::timeout_at(end.into(), SLOTS.acquire()).await;
        let Ok(Ok(_slot)) = waiting else {
            return Err(silent());
        };
        let (ours, mut reading) = Reading::start(&worker).map_err(|error| {
            tracing::warn!(error = %format_args!("{error:#}"), "The update worker does not start");
            Unanswered::Worker(NoWorker::NotReached)
        })?;
        let answer = tokio::task::spawn_blocking(move || {
            let left = || end.saturating_duration_since(Instant::now());
            let mut caller =
                BlockingCaller::over(UpdateReader, ours, left()).map_err(cannot_connect)?;
            let answer = caller.call::<M>(&params, left());
            answer.map_err(|why| no_answer::<M>(why, |_| silent()))
        });
        let answer = answer.await.unwrap_or_else(|_| Err(silent()));
        reading.end().await;
        answer
    };
    tokio::spawn(asking).await.unwrap_or_else(|_| Err(silent()))
}

/// A worker that reads, and the programs that are in its process group.
struct Reading(Child);

impl Reading {
    fn start(worker: &Path) -> Result<(UnixStream, Self)> {
        ensure!(
            worker.is_absolute(),
            "The path of the update worker is not absolute"
        );
        let (ours, theirs) = UnixStream::pair()?;
        let child = Command::new(worker)
            .arg("read")
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(Stdio::null())
            // What it cannot say in an answer is in the journal of this daemon.
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Start {}", worker.display()))?;
        Ok((ours, Self(child)))
    }

    /// Its connection has ended, and so it ends what it has started and then itself. What is
    /// left of it after that is stopped.
    async fn end(&mut self) {
        let _ = tokio::time::timeout(LEAVING, self.0.wait()).await;
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        // No id any more: it was waited for, and the number may belong to somebody else.
        let id = self.0.id().and_then(|id| i32::try_from(id).ok());
        if let Some(group) = id.and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }
}

/// Asks root for an effect, at a socket that starts a program of root for each connection.
pub(crate) async fn ask_root<D, M>(
    daemon: D,
    address: PathBuf,
    owner: u32,
    params: M::Params,
    patience: Duration,
) -> Result<M::Result, Unanswered<M::Refused>>
where
    D: Daemon + Send + 'static,
    M: CallTo<D> + 'static,
    M::Params: Send + 'static,
    M::Result: Send + 'static,
    M::Refused: Send + 'static,
{
    let asking = tokio::task::spawn_blocking(move || {
        let end = Instant::now() + patience;
        let left = || end.saturating_duration_since(Instant::now());
        let stream = shelllist_update_store::public::connect(&address, owner).map_err(|error| {
            tracing::warn!(error = %format_args!("{error:#}"), "Root's side is not reached");
            Unanswered::Worker(NoWorker::NotReached)
        })?;
        let mut root = BlockingCaller::over(daemon, stream, left()).map_err(cannot_connect)?;
        let answer = root.call::<M>(&params, left());
        answer
            .map_err(|why| no_answer::<M>(why, |lost| Unanswered::Refused(Refused::Unknown(lost))))
    });
    let lost = |_| Err(Unanswered::Refused(Refused::Unknown(Unknown::Unconfirmed)));
    asking.await.unwrap_or_else(lost)
}
