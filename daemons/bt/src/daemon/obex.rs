//! Files that are sent, each for the connection that began it, and files that come in, which
//! belong to nobody.
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bt_api::{
    MAX_ENDED_OPERATIONS, OPERATION_RETENTION_SECONDS,
    params::{FileAnswer, SendFile},
    refusals::{NoRequest, NotSent, Trouble},
    requests::{File, FileService, MOST_SENT, MOST_SENT_OF_ONE},
};
use shelllist_daemon_core::{
    RecentResults,
    socket::{Answer, NotDone, Refused},
};
use shelllist_daemon_tokio::frames::refusal;
use tokio::sync::{oneshot, watch};

use crate::{
    Config,
    backend::{BluetoothBackend, said_as},
    board::Board,
    obex,
    places::{Place, Places},
    task::{Finishing, Stopping},
};

/// How long the start of the daemon waits for obexd to answer.
const START_LIMIT: Duration = Duration::from_secs(5);
/// How long the end of the daemon waits for obexd to end the transfers that still run.
const STOP_LIMIT: Duration = Duration::from_secs(1);
const RETENTION: Duration = Duration::from_secs(OPERATION_RETENTION_SECONDS);
const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

pub(super) const AGENT_PATH: &str = obex::AGENT_PATH;

pub(super) struct ObexCoordinator {
    pub(super) outgoing: OutgoingTransfers,
    pub(super) incoming: Arc<obex::IncomingBroker>,
    files: Arc<Board<File>>,
    receives_files: bool,
}

impl ObexCoordinator {
    pub(super) fn new(
        backend: Arc<dyn BluetoothBackend>,
        config: &Config,
        stopping: Stopping,
    ) -> Arc<Self> {
        let files = Arc::<Board<File>>::default();
        Arc::new(Self {
            outgoing: OutgoingTransfers::new(Arc::clone(&backend), Arc::clone(&files)),
            incoming: obex::IncomingBroker::new(
                backend,
                Arc::clone(&files),
                config.download_dir.clone(),
                stopping,
            ),
            files,
            receives_files: config.receives_files,
        })
    }

    pub(super) async fn shutdown(&self) {
        self.outgoing.shutdown().await;
        self.incoming.shutdown().await;
    }

    /// The files of both directions.
    pub(super) fn watch(&self) -> watch::Receiver<Vec<File>> {
        self.files.watch()
    }

    pub(super) fn list(&self) -> Vec<File> {
        self.files.list()
    }

    /// Only if the daemon asks about files that come in: the agent is known to obexd then.
    pub(super) fn agent(&self) -> Option<obex::ObexAgent> {
        self.receives_files
            .then(|| obex::ObexAgent::new(Arc::clone(&self.incoming)))
    }

    pub(super) async fn activate(&self, connection: zbus::Connection) {
        // OBEX file transfer is implemented by bt-daemon, but Shelllist does NOT
        // implement a transfer UI (in particular, incoming approval/progress).
        // Do not take ownership from Blueman or leave invisible prompts waiting
        // for 60 seconds. Only an explicitly configured, OBEX-capable API client
        // should enable our incoming agent. Outgoing API transfers remain usable.
        if !self.receives_files {
            tracing::info!(
                "incoming OBEX agent disabled: Shelllist does not support file transfers"
            );
            return;
        }
        self.incoming.set_connection(connection.clone());
        let answered = obex::monitor_agent_owner(connection, Arc::clone(&self.incoming));
        if tokio::time::timeout(START_LIMIT, answered).await.is_err() {
            tracing::warn!("obexd is slow to take the incoming OBEX agent; starting without it");
        }
    }

    pub(super) async fn service(&self) -> FileService {
        let answered = obex::probe().await;
        if let Err(error) = &answered {
            tracing::info!(error = %format!("{error:#}"), "obexd does not answer");
        }
        FileService {
            available: answered.is_ok(),
            asks: self.incoming.is_available(),
        }
    }

    /// A file that is sent is stopped only by whoever sends it, one that comes in by anybody.
    pub(super) async fn cancel(&self, request_id: &str, owner: &str) -> Answer<(), NoRequest> {
        let told = self.outgoing.cancel(request_id, owner)
            || self.incoming.cancel_transfer(request_id).await;
        told.then_some(()).ok_or(NOT_KNOWN)
    }

    pub(super) fn answer(&self, answer: &FileAnswer) -> Answer<(), NoRequest> {
        self.incoming.respond(&answer.request_id, answer.accept)
    }
}

struct Sending {
    owner: String,
    /// `None`: it was told to stop.
    cancel: Option<oneshot::Sender<()>>,
    /// Its other end is with the work, and the watches end with that.
    steps: watch::Receiver<File>,
    _place: Place,
}

struct Sent {
    active: HashMap<String, Sending>,
    /// Nobody sends into these any more, but what was sent last is still there.
    ended: RecentResults<watch::Receiver<File>>,
}

impl Sent {
    fn end(&mut self, request_id: &str) {
        if let Some(sent) = self.active.remove(request_id) {
            let owner = Some(sent.owner);
            self.ended.record(request_id.to_owned(), owner, sent.steps);
        }
    }
}

pub(super) struct OutgoingTransfers {
    backend: Arc<dyn BluetoothBackend>,
    sequence: AtomicU64,
    places: Places,
    files: Arc<Board<File>>,
    sent: Arc<Mutex<Sent>>,
    tasks: Finishing,
}

fn locked(sent: &Mutex<Sent>) -> MutexGuard<'_, Sent> {
    sent.lock().unwrap_or_else(|p| p.into_inner())
}

impl OutgoingTransfers {
    fn new(backend: Arc<dyn BluetoothBackend>, files: Arc<Board<File>>) -> Self {
        Self {
            backend,
            sequence: AtomicU64::new(1),
            places: Places::new(MOST_SENT, MOST_SENT_OF_ONE),
            files,
            sent: Arc::new(Mutex::new(Sent {
                active: HashMap::new(),
                ended: RecentResults::new(MAX_ENDED_OPERATIONS, Some(RETENTION)),
            })),
            tasks: Finishing::default(),
        }
    }

    /// Cancels the transfers that still run, and lets them remove their sessions.
    async fn shutdown(&self) {
        for sent in locked(&self.sent).active.values_mut() {
            tell_to_stop(sent);
        }
        self.tasks.finish(STOP_LIMIT).await;
    }

    pub(super) async fn start(
        &self,
        SendFile { device_key, path }: SendFile,
        owner: &str,
    ) -> Answer<File, NotSent> {
        tracing::info!(%device_key, "outgoing OBEX transfer requested");
        let place = self.places.take(owner);
        let place = place.ok_or(Refused::NotDone(NotDone::Busy))?;
        let target = self.backend.obex_target(&device_key).await;
        let target = target.map_err(|error| {
            tracing::warn!(%device_key, error = %format!("{error:#}"), "no address to send a file to");
            said_as(refusal::<Trouble>(error), NotSent::Said)
        })?;
        let transfer = obex::start_file(&target.source, &target.destination, &path).await;
        let transfer = transfer.map_err(|error| {
            tracing::warn!(%device_key, error = %format!("{error:#}"), "could not start outgoing OBEX transfer");
            refusal::<NotSent>(error)
        })?;
        let number = self.sequence.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("obex-transfer-{number}");
        let size = transfer.size;
        let queued = obex::outgoing(&request_id, &device_key, &transfer.file_name, size);
        tracing::info!(%request_id, %device_key, size, "outgoing OBEX transfer queued");
        let (cancel, cancelled) = oneshot::channel();
        let (tell, steps) = watch::channel(queued.clone());
        let sending = Sending {
            owner: owner.to_owned(),
            cancel: Some(cancel),
            steps,
            _place: place,
        };
        locked(&self.sent)
            .active
            .insert(request_id.clone(), sending);
        self.files.put(queued.clone());
        let (files, sent) = (Arc::clone(&self.files), Arc::clone(&self.sent));
        let mut progress = obex::Progress::new(queued.clone(), move |file: &File| {
            // In one order for whoever watches one, and whoever watches all.
            tell.send_replace(file.clone());
            files.put(file.clone());
        });
        self.tasks.spawn(async move {
            let run = transfer.run(cancelled, |update| progress.update(update));
            let result = crate::task::catch("outgoing OBEX transfer", run).await;
            progress.finish(result);
            locked(&sent).end(&request_id);
        });
        Ok(queued)
    }

    /// One file from how it is now to its end, also if it is over.
    pub(super) fn follow(
        &self,
        request_id: &str,
        owner: &str,
    ) -> Answer<watch::Receiver<File>, NoRequest> {
        let mut sent = locked(&self.sent);
        let active = sent.active.get(request_id).filter(|it| it.owner == owner);
        let steps = match active {
            Some(sending) => Some(sending.steps.clone()),
            None => sent.ended.get_owned(request_id, Some(owner)).cloned(),
        };
        steps.ok_or(NOT_KNOWN)
    }

    pub(super) fn cancel_owner(&self, owner: &str) {
        let mut sent = locked(&self.sent);
        for sending in sent.active.values_mut().filter(|it| it.owner == owner) {
            tell_to_stop(sending);
        }
    }

    fn cancel(&self, request_id: &str, owner: &str) -> bool {
        let mut sent = locked(&self.sent);
        let sending = sent.active.get_mut(request_id);
        let told = sending.filter(|it| it.owner == owner).map(tell_to_stop);
        if told.is_some() {
            tracing::info!(%request_id, "outgoing OBEX transfer is told to stop");
        }
        told.is_some()
    }
}

fn tell_to_stop(sending: &mut Sending) {
    if let Some(cancel) = sending.cancel.take() {
        let _ = cancel.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn owner_cleanup_releases_all_and_only_its_transfers() {
        let backend = crate::daemon::tests::test_backend(false, false, Arc::default());
        let transfers = OutgoingTransfers::new(backend, Arc::default());
        let mut receivers = Vec::new();
        for (id, owner) in [("a", "owner"), ("b", "owner"), ("c", "peer"), ("d", "peer")] {
            let (cancel, receiver) = oneshot::channel();
            let (tell, steps) = watch::channel(obex::outgoing(id, "device", "file", 1));
            let sending = Sending {
                owner: owner.into(),
                cancel: Some(cancel),
                steps,
                _place: transfers.places.take(owner).unwrap(),
            };
            locked(&transfers.sent).active.insert(id.into(), sending);
            receivers.push((id, owner, receiver, tell));
        }
        transfers.cancel_owner("missing");
        assert!(!transfers.cancel("c", "owner"));
        transfers.cancel_owner("owner");
        // Again changes nothing.
        transfers.cancel_owner("owner");
        for (id, owner, mut receiver, _tell) in receivers {
            assert_eq!(receiver.try_recv().is_ok(), owner == "owner");
            // Known until obexd has ended it, also to whoever asks again.
            assert!(transfers.cancel(id, owner));
            assert_eq!(receiver.try_recv().is_ok(), owner == "peer");
            locked(&transfers.sent).end(id);
            assert!(!transfers.cancel(id, owner));
            assert!(transfers.follow(id, owner).is_ok());
            assert_eq!(transfers.follow(id, "other").err(), Some(NOT_KNOWN));
        }
    }
}
