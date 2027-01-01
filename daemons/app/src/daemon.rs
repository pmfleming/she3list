//! The door of the daemon: its socket, and what goes through it besides the methods.
use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use app_api::{
    AppDaemon as Api,
    applications::{
        CatalogChanged, Changed, Method, Operation, PersistenceChanged, Request, ResourcesChanged,
        Stream, Watched as Asked, WindowsChanged,
    },
    model::OperationResult,
    refusals::NoOperation,
};
use futures::{StreamExt as _, stream};
use shelllist_daemon_core::{
    api::{self, Daemon as _, Watch},
    socket::{Body, CannotWrite, Ended, NotDone, Opening, Refused},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, Change, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream,
    Watched,
};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    Config,
    api::AppDaemon,
    service::{ApplicationService, StateRevision},
};

fn turned_away(why: NotDone) -> Body {
    api::refusal(&Refused::NotDone(why))
}

/// A state that cannot be written ends the watch, and says so.
fn unwritten(error: CannotWrite) -> Body {
    api::ended(&Ended::Refused(Refused::Unknown(error.into())))
}

/// The state as it is, and then the states after it.
fn states<W: Watch>(
    first: &W::State,
    later: impl futures::Stream<Item = W::State> + Send + 'static,
) -> Result<Watched, Body> {
    let first = W::write_state(first).map_err(unwritten)?;
    let changes = later.map(|state| match W::write_state(&state) {
        Ok(event) => Change::Event(Arc::new(event)),
        Err(error) => Change::Ended(unwritten(error)),
    });
    Ok(Watched::new(first, changes))
}

impl FrameService for AppDaemon {
    const OPENING: Opening = Api::OPENING;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        let method = Method::from_number(method)?;
        let then = method.then().map(Stream::number);
        Some(ServedMethod::new(method.name(), method.policy(), then))
    }

    fn stream(&self, stream: u16) -> Option<ServedStream> {
        let stream = Stream::from_number(stream)?;
        let (name, part) = (stream.name(), stream.most_part());
        Some(ServedStream { name, part })
    }

    async fn call(&self, asker: Asker, method: u16, parameters: Body) -> Body {
        let Some(method) = Method::from_number(method) else {
            return turned_away(NotDone::NotServed);
        };
        let Ok(request) = Request::read(method, &parameters) else {
            return turned_away(NotDone::Unreadable);
        };
        // The end waits for whoever has one of these, also when nobody waits for the answer.
        let Ok(_permit) = self.applications.request_permit().await else {
            return turned_away(NotDone::Stopping);
        };
        tracing::debug!(method = method.name(), "asked");
        request.answer(self, asker).await.unwrap_or_else(api::lost)
    }

    async fn watch(&self, caller: &Caller, stream: u16, part: &Body) -> Result<Watched, Body> {
        let refused = |why| api::ended(&Ended::Refused(Refused::NotDone(why)));
        let stream = Stream::from_number(stream).ok_or_else(|| refused(NotDone::NotServed))?;
        match Asked::read(stream, part).map_err(|_| refused(NotDone::Unreadable))? {
            Asked::Changed(()) => {
                self.revisions::<Changed>(|now| now.catalog ^ now.settings ^ now.runtime)
                    .await
            }
            Asked::WindowsChanged(()) => self.revisions::<WindowsChanged>(|now| now.windows).await,
            Asked::CatalogChanged(()) => {
                self.revisions::<CatalogChanged>(|now| now.catalog ^ now.settings)
                    .await
            }
            Asked::ResourcesChanged(()) => self.readings(),
            Asked::PersistenceChanged(()) => self.persistence_states(),
            Asked::Operation(id) => self.operation(id, caller.id()).await,
        }
    }

    async fn gone(&self, caller: &Caller) {
        self.applications.cancel_owner_operations(caller.id()).await;
    }
}

impl AppDaemon {
    /// One number out of what has changed, told when it is another one.
    async fn revisions<W: Watch<State = u64>>(
        &self,
        number: fn(StateRevision) -> u64,
    ) -> Result<Watched, Body> {
        let changes = self.applications.subscribe_state();
        let first = number(self.applications.revisions().await);
        let later = stream::unfold((changes, first), move |(mut changes, last)| async move {
            loop {
                changes.changed().await.ok()?;
                let now = number(*changes.borrow_and_update());
                if now != last {
                    return Some((now, (changes, now)));
                }
            }
        });
        states::<W>(&first, later)
    }

    /// Whoever has this counts as watching, because the receiver of the readings is in it. It
    /// goes when the caller stops, and when its connection ends.
    fn readings(&self) -> Result<Watched, Body> {
        let mut readings = self.applications.watch_resources();
        let first = *readings.borrow_and_update();
        states::<ResourcesChanged>(&first, every_change(readings))
    }

    fn persistence_states(&self) -> Result<Watched, Body> {
        let mut changes = self.applications.subscribe_persistence();
        let first = changes.borrow_and_update().clone();
        states::<PersistenceChanged>(&first, every_change(changes))
    }

    /// An operation from how it is now to its end. One that is over has a state too, and
    /// nothing after it.
    async fn operation(&self, id: String, owner: &str) -> Result<Watched, Body> {
        let applications = Arc::clone(&self.applications);
        let owner = owner.to_owned();
        let changes = applications.subscribe_operations();
        let first = applications
            .operation_status_owned(&id, Some(&owner))
            .await
            .ok_or_else(|| {
                let refused = Ended::Refused(Refused::Said(NoOperation::NotKnown));
                Operation::write_ended(&refused).unwrap_or_else(unwritten)
            })?;
        let later = stream::unfold(
            (changes, first.clone()),
            move |(mut changes, last): (_, OperationResult)| {
                let (applications, owner) = (Arc::clone(&applications), owner.clone());
                async move {
                    while !last.status.is_over() {
                        let next = match changes.recv().await {
                            Ok(change) => change,
                            // The channel has the changes of all operations. What was lost
                            // here may be about others, so look.
                            Err(RecvError::Lagged(_)) => {
                                applications
                                    .operation_status_owned(&last.id, Some(&owner))
                                    .await?
                            }
                            Err(RecvError::Closed) => return None,
                        };
                        if next.id == last.id && next.revision > last.revision {
                            return Some((next.clone(), (changes, next)));
                        }
                    }
                    None
                }
            },
        );
        states::<Operation>(&first, later)
    }
}

/// Every value that is there after the one that was read.
fn every_change<T: Clone + Send + Sync + 'static>(
    changes: tokio::sync::watch::Receiver<T>,
) -> impl futures::Stream<Item = T> + Send + 'static {
    stream::unfold(changes, |mut changes| async move {
        changes.changed().await.ok()?;
        let now = changes.borrow_and_update().clone();
        Some((now, changes))
    })
}

/// Runs until `stop` is ready and everything is put away, or until it fails: the socket
/// cannot be had, or the compositor session is gone.
///
/// It answers before old launches are recovered, so `stop` must already be watching when it
/// is passed in. Only one can run in a process: the connection to the compositor belongs to
/// the process.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    let runtime_dir = config.runtime_dir.clone();
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the app socket")?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = FrameListener::bind(&runtime_dir, Api::SOCKET).await?;
    let applications = ApplicationService::new(config).await?;
    let daemon = Arc::new(AppDaemon {
        applications: Arc::clone(&applications),
    });
    tracing::info!(socket = %listener.path().display(), "app-daemon started");
    let mut failure = None;
    let served = {
        let stop = async {
            tokio::select! {
                () = stop => {}
                error = applications.compositor_failure() => failure = Some(error),
            }
        };
        let serving = listener.serve(daemon, FrameLimits::default(), stop);
        let recovering = async {
            applications.recover_launches().await;
            std::future::pending::<()>().await;
        };
        tokio::select! {
            served = serving => served,
            () = recovering => Ok(()),
        }
    };
    applications.shutdown().await;
    failure.map_or(served, Err)
}
