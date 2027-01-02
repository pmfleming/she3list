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

use anyhow::{Result, anyhow};
use bt_api::{
    MAX_ENDED_OPERATIONS, OPERATION_RETENTION_SECONDS,
    params::{FileAnswer, SendFile},
    refusals::{Fault, NoRequest, NotSent, Trouble},
    requests::{File, FileService, FileState, MOST_SENT, MOST_SENT_OF_ONE},
};
use shelllist_daemon_core::{
    RecentResults,
    socket::{Answer, NotDone, Refused, Unknown},
};
use shelllist_daemon_tokio::frames::refusal;
use tokio::sync::{oneshot, watch};

use crate::{
    Config,
    backend::{BluetoothBackend, fault, said_as},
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
            outgoing: OutgoingTransfers::new(
                Arc::clone(&backend),
                Arc::clone(&files),
                stopping.clone(),
            ),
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
    stopping: Stopping,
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
    fn new(
        backend: Arc<dyn BluetoothBackend>,
        files: Arc<Board<File>>,
        stopping: Stopping,
    ) -> Self {
        Self {
            backend,
            stopping,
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

    /// Answers when obexd has the file, or before: when it has to wait for its turn.
    /// It ends with its `owner`, and takes one of the places of the `program`.
    pub(super) async fn start(
        &self,
        SendFile { device_key, path }: SendFile,
        owner: &str,
        program: &str,
    ) -> Answer<File, NotSent> {
        tracing::info!(%device_key, "outgoing OBEX transfer requested");
        let place = self.places.take(program);
        let place = place.ok_or(Refused::NotDone(NotDone::Busy))?;
        let chosen = obex::choose(&path).map_err(|error| {
            tracing::warn!(%device_key, error = %format!("{error:#}"), "no file to send");
            refusal::<NotSent>(error)
        })?;
        let number = self.sequence.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("obex-transfer-{number}");
        let waiting = obex::outgoing(&request_id, &device_key, &chosen.name, chosen.size);
        let (cancel, cancelled) = oneshot::channel();
        let (tell, steps) = watch::channel(waiting.clone());
        let sending = Sending {
            owner: owner.to_owned(),
            cancel: Some(cancel),
            steps,
            _place: place,
        };
        // From now on it ends with its caller, also while it waits.
        locked(&self.sent)
            .active
            .insert(request_id.clone(), sending);
        let files = Arc::clone(&self.files);
        let (answer, answered) = oneshot::channel();
        let mut errand = Errand {
            backend: Arc::clone(&self.backend),
            stopping: self.stopping.clone(),
            chosen,
            progress: obex::Progress::new(waiting, move |file: &File| {
                // In one order for whoever watches one, and whoever watches all.
                tell.send_replace(file.clone());
                files.put(file.clone());
            }),
            answer: Some(answer),
            refused: None,
        };
        let sent = Arc::clone(&self.sent);
        self.tasks.spawn(async move {
            let run = errand.run(cancelled);
            let result = crate::task::catch("outgoing OBEX transfer", run).await;
            let Some((answer, refused)) = errand.ends(result) else {
                return locked(&sent).end(&request_id);
            };
            // First its place is free again.
            locked(&sent).active.remove(&request_id);
            let _ = answer.send(Err(refused));
        });
        let unknown = Err(Refused::Unknown(Unknown::Unconfirmed));
        answered.await.unwrap_or(unknown)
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

type Asker = oneshot::Sender<Answer<File, NotSent>>;

/// One file on its way to obexd and through it.
struct Errand<F> {
    backend: Arc<dyn BluetoothBackend>,
    stopping: Stopping,
    chosen: obex::Chosen,
    progress: obex::Progress<F>,
    /// `None`: whoever wants it sent has an answer, and hears the rest from the state.
    answer: Option<Asker>,
    refused: Option<Refused<NotSent>>,
}

impl<F: FnMut(&File) + Send> Errand<F> {
    async fn run(&mut self, mut cancelled: oneshot::Receiver<()>) -> Result<()> {
        let begun = self.begins(&mut cancelled).await;
        match begun {
            Ok(Some(transfer)) => {
                self.progress.begins(transfer.size);
                self.answers();
                let file = self.progress.file();
                let (request_id, device_key) = (&file.request_id, &file.device_key);
                tracing::info!(%request_id, %device_key, "outgoing OBEX transfer queued");
                let progress = &mut self.progress;
                transfer.run(cancelled, |it| progress.update(it)).await
            }
            Ok(None) => {
                self.is(FileState::Cancelled);
                Ok(())
            }
            Err(refused) => {
                let file = self.progress.file();
                tracing::warn!(device_key = %file.device_key, ?refused, "could not start outgoing OBEX transfer");
                if self.answer.is_some() {
                    self.refused = Some(refused);
                } else {
                    self.progress.becomes(FileState::Failed(why(refused)));
                }
                Ok(())
            }
        }
    }

    /// Waits for its turn, and gives the file to obexd. `None`: it was stopped before that.
    async fn begins(
        &mut self,
        cancelled: &mut oneshot::Receiver<()>,
    ) -> Result<Option<obex::ActiveTransfer>, Refused<NotSent>> {
        let (backend, stopping) = (Arc::clone(&self.backend), self.stopping.clone());
        let device_key = self.progress.file().device_key.clone();
        let (tell, mut waits) = oneshot::channel();
        let tell = Mutex::new(Some(tell));
        let has_to_wait = move || {
            let tell = tell.lock().unwrap_or_else(|p| p.into_inner()).take();
            tell.map(|it| it.send(()));
        };
        let mut waiting = false;
        let mut target = backend.obex_target(&device_key, &has_to_wait);
        let target = loop {
            tokio::select! {
                biased;
                () = stopping.begun() => return Ok(None),
                _ = &mut *cancelled => return Ok(None),
                Ok(()) = &mut waits, if !waiting => {
                    waiting = true;
                    self.is(FileState::Waiting);
                }
                target = &mut target => break target,
            }
        };
        let target = target.map_err(|error| said_as(refusal::<Trouble>(error), NotSent::Said))?;
        // From here on obexd may have a session for it. That is not broken off, but at a stop.
        let begun = stopping.unless(obex::start_file(&target, &self.chosen));
        match begun.await {
            Some(begun) => begun.map(Some).map_err(refusal::<NotSent>),
            None => Err(Refused::Unknown(Unknown::Unconfirmed)),
        }
    }

    /// Says how it is, and answers with that whoever waits for an answer.
    fn is(&mut self, state: FileState) {
        self.progress.becomes(state);
        self.answers();
    }

    /// With how it is. Only once.
    fn answers(&mut self) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(Ok(self.progress.file().clone()));
        }
    }

    /// With a refusal, and who waits for it, if it was never begun.
    fn ends(self, result: Result<()>) -> Option<(Asker, Refused<NotSent>)> {
        let Some(answer) = self.answer else {
            self.progress.finish(result);
            return None;
        };
        let refused = self.refused.or_else(|| result.err().map(refusal));
        let unknown = Refused::Unknown(Unknown::Unconfirmed);
        Some((answer, refused.unwrap_or(unknown)))
    }
}

/// In the words for something that was begun.
fn why(refused: Refused<NotSent>) -> Fault {
    match refused {
        Refused::Said(NotSent::Said(why)) => Fault::Said(why),
        Refused::Failed { ticket } => Fault::Failed { ticket },
        other => fault(anyhow!("a file that waited was not sent: {other:?}")),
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
    use crate::daemon::tests::{Target, backend_with_target};

    #[tokio::test]
    async fn owner_cleanup_releases_all_and_only_its_transfers() {
        let backend = crate::daemon::tests::test_backend(false, false, Arc::default());
        let transfers = OutgoingTransfers::new(backend, Arc::default(), Stopping::default());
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

    /// A file that waits for its turn can be stopped, by whoever sends it and by their going,
    /// and then obexd hears nothing of it. Its place is free after every end.
    #[tokio::test(start_paused = true)]
    async fn every_end_before_obexd_gives_the_place_back() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let send = || SendFile {
            device_key: "device".into(),
            path: file.path().to_str().unwrap().into(),
        };
        let ended = async |transfers: &OutgoingTransfers, id: &str| {
            let mut steps = transfers.follow(id, "owner").unwrap();
            let over = steps.wait_for(|file| file.state.is_over());
            let over = tokio::time::timeout(Duration::from_secs(5), over).await;
            let state = over.expect("no end").unwrap().state;
            // The place goes right after the word of it.
            tokio::time::sleep(Duration::from_millis(1)).await;
            assert_eq!(transfers.places.taken(), 0, "{state:?}");
            state
        };
        for (target, end) in [
            (Target::Waits, "cancel"),
            (Target::Waits, "caller"),
            (Target::Waits, "stop"),
            (Target::WaitsAndFails, ""),
            (Target::WaitsAndPanics, ""),
        ] {
            let stopping = Stopping::default();
            let backend = backend_with_target(target);
            let transfers = OutgoingTransfers::new(backend, Arc::default(), stopping.clone());
            let waiting = transfers.start(send(), "owner", "program").await.unwrap();
            assert_eq!(waiting.state, FileState::Waiting);
            assert_eq!(transfers.places.taken(), 1);
            let id = waiting.request_id;
            match end {
                "cancel" => assert!(transfers.cancel(&id, "owner")),
                "caller" => transfers.cancel_owner("owner"),
                "stop" => stopping.begin(),
                _ => {}
            }
            let how = ended(&transfers, &id).await;
            match target {
                Target::Waits => assert_eq!(how, FileState::Cancelled, "{end}"),
                Target::WaitsAndFails => {
                    assert_eq!(how, FileState::Failed(Fault::Said(Trouble::NotThere)));
                }
                _ => assert!(matches!(how, FileState::Failed(Fault::Failed { .. }))),
            }
        }
        // One that is refused was never there.
        let backend = backend_with_target(Target::Panics);
        let transfers = OutgoingTransfers::new(backend, Arc::default(), Stopping::default());
        let refused = transfers.start(send(), "owner", "program").await;
        assert!(
            matches!(refused, Err(Refused::Failed { .. })),
            "{refused:?}"
        );
        assert_eq!(transfers.places.taken(), 0);
        assert!(transfers.files.list().is_empty() && locked(&transfers.sent).active.is_empty());
    }
}
