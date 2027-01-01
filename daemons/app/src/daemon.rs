//! The door of the daemon: its socket, and what goes through it besides the methods.
use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use app_api::{applications::Operation, model::OperationResult, refusals::NoOperation};
use futures::stream;
use shelllist_daemon_core::{
    api::{Daemon as _, Watch},
    socket::{Answer, Refused},
};
use shelllist_daemon_tokio::frames::{Caller, FrameLimits, FrameListener, States};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    Config,
    api::AppDaemon,
    service::{ApplicationService, StateRevision},
};

shelllist_daemon_tokio::serve_tables! {
    service: AppDaemon;
    daemon: app_api::AppDaemon;
    tables: [app_api::applications];
    enter: entered;
    gone: release;
}

impl AppDaemon {
    /// The end waits for whoever has one of these, also when nobody waits for the answer.
    async fn entered(&self) -> Option<impl Sized> {
        self.applications.request_permit().await.ok()
    }

    async fn release(&self, caller: &Caller) {
        self.applications.cancel_owner_operations(caller.id()).await;
    }

    /// One number out of what has changed, told when it is another one.
    pub(crate) async fn revisions<W: Watch<State = u64>>(
        &self,
        number: fn(StateRevision) -> u64,
    ) -> Answer<States<W>, W::Refused> {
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
        States::new(&first, later)
    }

    /// An operation from how it is now to its end. One that is over has a state too, and
    /// nothing after it.
    pub(crate) async fn steps(
        &self,
        id: String,
        owner: &str,
    ) -> Answer<States<Operation>, NoOperation> {
        let applications = Arc::clone(&self.applications);
        let owner = owner.to_owned();
        let changes = applications.subscribe_operations();
        let first = applications
            .operation_status_owned(&id, Some(&owner))
            .await
            .ok_or(Refused::Said(NoOperation::NotKnown))?;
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
        States::new(&first, later)
    }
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
    let listener = FrameListener::bind(&runtime_dir, app_api::AppDaemon::SOCKET).await?;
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
