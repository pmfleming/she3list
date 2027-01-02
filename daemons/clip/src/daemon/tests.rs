//! The daemon on its socket, with a history that waits where the test tells it to. What needs
//! no such thing is in `tests/session.rs`, with a process of its own.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::SeqCst},
};

use clip_api::{
    clipboard::{
        CancelOperation, Details, EditBegin, EditCancel, EditCommit, HistoryChanged, HistoryQuery,
        HistoryRevision, Interactive, Operation, OperationStatus, SetPaused, WipePrepare,
    },
    model::{HistoryState, OperationStatus as Status},
    params::{
        EditCancelParams, EditCommitParams, EntryParams, InteractiveScreenshot, OperationParams,
        PauseParams, QueryParams, ScreenshotMode,
    },
    refusals::{NoEntry, NoHistory, NoOperation, NoPage, NotCancelled},
};
use shelllist_daemon_core::socket::{Ended, NotDone, Refused, Secret};
use tokio::{sync::oneshot, task::JoinHandle, time::Duration};

use super::{bind, serve};
use crate::{
    api::ApiService,
    backend::ClipboardBackend,
    capture::CaptureControl,
    fake::{DetailsGate, FakeBackend, text_entry, until_inactive},
    history::HistoryBackend,
};

#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
#[allow(dead_code, reason = "the tests of the process use more of it")]
mod peer;

type Peer = peer::Peer<clip_api::ClipDaemon>;

const REGION: InteractiveScreenshot = InteractiveScreenshot {
    mode: ScreenshotMode::Region,
    annotate: false,
};

struct Running<B = FakeBackend> {
    folder: tempfile::TempDir,
    stop: oneshot::Sender<()>,
    daemon: JoinHandle<anyhow::Result<()>>,
    backend: Arc<B>,
}

impl<B: ClipboardBackend + 'static> Running<B> {
    async fn start(backend: B) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mine = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(folder.path(), mine).unwrap();
        let listener = bind(Some(folder.path().into())).await.unwrap();
        let backend = Arc::new(backend);
        let api = Arc::new(ApiService::new(backend.clone()));
        let (stop, stopped) = oneshot::channel();
        let stopped = async {
            let _ = stopped.await;
        };
        let daemon = tokio::spawn(serve(
            api,
            listener,
            Arc::default(),
            stopped,
            std::future::pending(),
        ));
        Self {
            folder,
            stop,
            daemon,
            backend,
        }
    }

    async fn peer(&self) -> Peer {
        let socket = self.folder.path().join("clip-daemon.sock");
        Peer::open(clip_api::ClipDaemon, &socket).await.unwrap()
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.daemon.await.unwrap().unwrap();
    }
}

fn which(id: &str) -> OperationParams {
    OperationParams {
        operation_id: id.into(),
    }
}

/// Work that goes on until the sender of it says how it ended.
fn work(count: usize) -> (Vec<oneshot::Sender<bool>>, FakeBackend) {
    let (finish, waiting) = (0..count).map(|_| oneshot::channel()).unzip();
    (finish, FakeBackend::default().with_operations(waiting))
}

#[tokio::test]
async fn a_caller_has_sixteen_operations_and_everybody_together_sixty_four() {
    let (mut finish, backend) = work(66);
    let running = Running::start(backend).await;
    let mut peers = Vec::new();
    for _ in 0..4 {
        let mut peer = running.peer().await;
        let mut ids = Vec::new();
        for _ in 0..16 {
            let begun = peer.call::<Interactive>(&REGION).await.unwrap().unwrap();
            ids.push(begun.id);
        }
        let more = peer.call::<Interactive>(&REGION).await.unwrap();
        assert_eq!(more, Err(Refused::NotDone(NotDone::Busy)));
        peers.push((peer, ids));
    }
    let mut another = running.peer().await;
    let more = another.call::<Interactive>(&REGION).await.unwrap();
    assert_eq!(more, Err(Refused::NotDone(NotDone::Busy)));
    // Somebody else's are not known, and one's own make room when they end.
    let (peer, ids) = &mut peers[0];
    let which_one = which(&ids[0]);
    let theirs = another.call::<OperationStatus>(&which_one).await;
    let not_known = Err(Refused::Said(NoOperation::NotKnown));
    assert_eq!(theirs.unwrap(), not_known);
    finish.remove(0).send(true).unwrap();
    let mut steps = peer.watch::<Operation>(&ids[0]).await.unwrap();
    let last = steps.until(|it| it.status.is_over()).await.unwrap();
    assert_eq!(last.status, Status::Completed);
    assert_eq!(steps.end().await.unwrap(), Ended::Finished);
    peer.call::<Interactive>(&REGION).await.unwrap().unwrap();

    // All of one caller end with it, and nobody else's.
    let (gone, ids) = peers.remove(1);
    drop(gone);
    for id in &ids {
        until_inactive(running.backend.as_ref(), id).await;
    }
    another.call::<Interactive>(&REGION).await.unwrap().unwrap();
    let (peer, ids) = &mut peers[1];
    for id in ids {
        let own = peer.call::<OperationStatus>(&which(id)).await.unwrap();
        assert_eq!(own.unwrap().status, Status::Started);
    }
    running.stop().await;
}

/// Its caller is gone before the daemon has said that it began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_that_begins_after_its_caller_has_gone_ends_at_once() {
    let (_finish, mut backend) = work(1);
    let gate = DetailsGate::new(0);
    backend.hooks.operation_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut events = running.backend.operation_events();
    let mut peer = running.peer().await;
    peer.ask::<Interactive>(&REGION).await.unwrap();
    gate.entered.notified().await;
    drop(peer);
    gate.release.add_permits(1);
    let started = events.recv().await.unwrap();
    assert_eq!(started.status, Status::Started);
    let ended = events.recv().await.unwrap();
    assert_eq!((ended.id, ended.status), (started.id, Status::Cancelled));
    assert!(running.backend.active_operations().unwrap().is_empty());
    assert!(events.try_recv().is_err(), "it was begun once");
    running.stop().await;
}

/// The same for an edit, which nobody could save any more: the daemon that stops has to wait
/// for the call, and what it has begun is let go.
#[tokio::test]
async fn a_daemon_that_stops_gives_the_answer_that_it_owes() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::with_entries(vec![text_entry("made-up")]);
    backend.hooks.details_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut peer = running.peer().await;
    let params = EntryParams {
        entry_id: "made-up".into(),
        revision: None,
    };
    let mut edit = peer.ask::<EditBegin>(&params).await.unwrap();
    gate.entered.notified().await;
    let Running { stop, daemon, .. } = running;
    stop.send(()).unwrap();
    // The daemon begins nothing new, also for somebody whom it knows.
    loop {
        match peer.call::<WipePrepare>(&()).await.unwrap() {
            Ok(_) => tokio::task::yield_now().await,
            Err(refused) => {
                assert_eq!(refused, Refused::NotDone(NotDone::Stopping));
                break;
            }
        }
    }
    gate.release.add_permits(1);
    let edit = edit.answer().await.unwrap().unwrap();
    assert_eq!(edit.value.reveal_secret(), "made-up");
    daemon.await.unwrap().unwrap();
}

/// What a caller has begun and left cannot hold the end, also if it cannot be ended.
#[tokio::test]
async fn what_a_caller_leaves_behind_does_not_keep_the_daemon_from_its_end() {
    let (_finish, mut backend) = work(1);
    let gate = DetailsGate::new(0);
    backend.hooks.cancel_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut peer = running.peer().await;
    peer.call::<Interactive>(&REGION).await.unwrap().unwrap();
    let told = tokio::time::Instant::now();
    running.stop().await;
    gate.entered.notified().await;
    let took = told.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
}

/// Nobody waits for the answer, but the edit is not cut off.
#[tokio::test]
async fn a_daemon_that_stops_finishes_what_somebody_who_is_gone_has_asked() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::with_entries(vec![text_entry("made-up")]);
    backend.hooks.replace_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut peer = running.peer().await;
    let params = EntryParams {
        entry_id: "made-up".into(),
        revision: None,
    };
    let edit = peer.call::<EditBegin>(&params).await.unwrap().unwrap();
    let commit = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new("edited".into()),
        paste_session_id: None,
    };
    peer.ask::<EditCommit>(&commit).await.unwrap();
    gate.entered.notified().await;
    drop(peer);
    let Running {
        stop,
        mut daemon,
        backend,
        folder: _folder,
    } = running;
    stop.send(()).unwrap();
    let early = tokio::time::timeout(Duration::from_millis(300), &mut daemon).await;
    assert!(early.is_err(), "the daemon has ended before the edit");
    gate.release.add_permits(1);
    daemon.await.unwrap().unwrap();
    let text = backend.details("made-up", 1024).await.unwrap().text;
    assert_eq!(text.unwrap().reveal_secret(), "edited");
}

/// Or systemd would kill it with the history open. That it does leave by then is in
/// `tests/session/socket.rs`.
#[test]
fn the_daemon_leaves_before_systemd_kills_it() {
    let unit = include_str!("../../packaging/systemd/clip-daemon.service");
    let killed = unit
        .lines()
        .find_map(|it| it.strip_prefix("TimeoutStopSec="));
    let killed = killed.and_then(|it| it.strip_suffix('s')).unwrap();
    let killed = Duration::from_secs(killed.parse().unwrap());
    assert!(super::CAPTURE_IS_FIRST < super::WORK_HAS);
    let write = Duration::from_secs(2);
    assert!(super::LAST_COPIES_HAVE + write <= super::WORK_HAS + super::ANSWERS_HAVE);
    // The connections count from when the door is closed, which waits for the capture.
    let closed = super::CAPTURE_IS_FIRST + super::WORK_HAS + super::ANSWERS_HAVE;
    assert!(closed + super::RELEASE_HAS < super::HISTORY_IS_HELD);
    assert!(super::HISTORY_IS_HELD < super::LEAVES);
    assert!(super::LEAVES + Duration::from_secs(4) <= killed);
}

/// What was copied last is still being written, on a disk that is slow.
#[derive(Default)]
struct SlowToStop {
    told: AtomicBool,
    stopped: AtomicBool,
}

#[async_trait::async_trait]
impl CaptureControl for SlowToStop {
    async fn set_paused(&self, _: bool, _: u64) -> Result<(), String> {
        if self.told.load(SeqCst) {
            tokio::time::sleep(super::CAPTURE_IS_FIRST + Duration::from_secs(2)).await;
            self.stopped.store(true, SeqCst);
        }
        Ok(())
    }

    async fn is_paused(&self) -> Result<bool, String> {
        Ok(true)
    }
}

/// Nobody waits for it as long, and it is finished all the same: then nothing is lost, and
/// the daemon ends without an error.
#[tokio::test]
async fn what_was_copied_last_is_recorded_although_it_takes_its_time() {
    let folder = tempfile::tempdir().unwrap();
    let mine = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(folder.path(), mine).unwrap();
    let listener = bind(Some(folder.path().into())).await.unwrap();
    let capture = Arc::new(SlowToStop::default());
    let backend = Arc::new(FakeBackend::default());
    let api = Arc::new(ApiService::with_capture(backend, None, capture.clone()));
    let stop = async { capture.told.store(true, SeqCst) };
    let ended = serve(api, listener, Arc::default(), stop, std::future::pending());
    ended.await.unwrap();
    assert!(capture.stopped.load(SeqCst));
}

/// Who asks for a pause meanwhile waits for the settings, and only as long as the capture
/// takes: it goes on while callers are answered.
#[tokio::test]
async fn a_capture_that_takes_its_time_keeps_nobody_waiting_for_the_settings() {
    let folder = tempfile::tempdir().unwrap();
    let mine = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(folder.path(), mine).unwrap();
    let listener = bind(Some(folder.path().into())).await.unwrap();
    let capture = Arc::new(SlowToStop::default());
    let backend = Arc::new(FakeBackend::default());
    let api = Arc::new(ApiService::with_capture(backend, None, capture.clone()));
    let (stop, stopped) = oneshot::channel();
    let told = capture.clone();
    let stopped = async move {
        let _ = stopped.await;
        told.told.store(true, SeqCst);
    };
    let ending = Arc::default();
    let daemon = tokio::spawn(serve(
        api,
        listener,
        ending,
        stopped,
        std::future::pending(),
    ));
    let socket = folder.path().join("clip-daemon.sock");
    let mut peer = Peer::open(clip_api::ClipDaemon, &socket).await.unwrap();
    peer.call::<WipePrepare>(&()).await.unwrap().unwrap();
    let begun = tokio::time::Instant::now();
    stop.send(()).unwrap();
    while !capture.told.load(SeqCst) {
        tokio::task::yield_now().await;
    }
    let pause = PauseParams {
        paused: true,
        private_mode: false,
    };
    let answer = peer.call::<SetPaused>(&pause).await.unwrap();
    assert_eq!(answer, Err(Refused::NotDone(NotDone::Stopping)));
    daemon.await.unwrap().unwrap();
    assert!(capture.stopped.load(SeqCst));
    let took = begun.elapsed();
    assert!(took < super::WORK_HAS - Duration::from_secs(4), "{took:?}");
}

#[tokio::test]
async fn the_wait_for_the_last_calls_has_an_end_and_nothing_begins_after_it() {
    let api = ApiService::new(Arc::new(FakeBackend::default()));
    let daemon = super::ClipDaemon::new(Arc::new(api), Arc::default());
    let _endless = daemon.entered().await.unwrap();
    let begun = tokio::time::Instant::now();
    let has = Duration::from_millis(100);
    let ended =
        tokio::time::timeout(Duration::from_secs(20), daemon.finish_calls(begun + has)).await;
    assert!(ended.is_ok() && begun.elapsed() >= has);
    assert!(daemon.entered().await.is_none(), "nothing begins any more");
}

/// Who only asks is told in time that there is no answer.
#[tokio::test]
async fn a_question_does_not_keep_the_daemon_from_its_end() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::default();
    backend.hooks.query_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut peer = running.peer().await;
    let query = QueryParams {
        query: "made up".into(),
        ..QueryParams::default()
    };
    let mut asked = peer.ask::<HistoryQuery>(&query).await.unwrap();
    gate.entered.notified().await;
    let stopping = tokio::spawn(running.stop());
    let answer = asked.answer().await.unwrap();
    assert_eq!(answer, Err(Refused::NotDone(NotDone::Stopping)));
    stopping.await.unwrap();
}

/// The real backend, with no history to ask. It is not called damaged, so nobody is asked what
/// is to become of it.
#[tokio::test]
async fn a_history_that_cannot_be_asked_now_is_not_called_damaged() {
    const NOW: NoHistory = NoHistory::Unavailable;
    let running = Running::start(HistoryBackend::default()).await;
    let mut peer = running.peer().await;
    let revision = peer.call::<HistoryRevision>(&()).await.unwrap();
    assert_eq!(revision, Err(Refused::Said(NOW)));
    let page = QueryParams::default();
    let page = peer.call::<HistoryQuery>(&page).await.unwrap();
    assert_eq!(page, Err(Refused::Said(NoPage::History(NOW))));
    let entry = EntryParams {
        entry_id: "made up".into(),
        revision: None,
    };
    let details = peer.call::<Details>(&entry).await.unwrap().map(drop);
    assert_eq!(details, Err(Refused::Said(NoEntry::History(NOW))));
    let mut states = peer.watch::<HistoryChanged>(&()).await.unwrap();
    let state = states.state().await.unwrap();
    assert_eq!(state, HistoryState::Unreadable(NOW));
    running.stop().await;
}

/// Whoever types asks with every letter. The older question is refused in a word.
#[tokio::test]
async fn a_newer_question_ends_the_older_one() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::default();
    backend.hooks.query_gate = Some(gate.clone());
    let running = Running::start(backend).await;
    let mut peer = running.peer().await;
    let typed = |query: &str| QueryParams {
        query: query.into(),
        ..QueryParams::default()
    };
    let mut first = peer.ask::<HistoryQuery>(&typed("o")).await.unwrap();
    gate.entered.notified().await;
    let mut second = peer.ask::<HistoryQuery>(&typed("or")).await.unwrap();
    let ended = first.answer().await.unwrap();
    assert_eq!(ended, Err(Refused::Said(NoPage::Superseded)));
    gate.release.add_permits(1);
    second.answer().await.unwrap().unwrap();
    running.stop().await;
}

/// Somebody else can end neither, and what is over is not ended again.
#[tokio::test]
async fn an_operation_and_an_edit_are_ended_only_by_whoever_began_them() {
    let (_finish, waiting) = oneshot::channel();
    let backend = FakeBackend::with_entries(vec![text_entry("made-up")]);
    let running = Running::start(backend.with_operations(vec![waiting])).await;
    let (mut mine, mut theirs) = (running.peer().await, running.peer().await);
    let params = EntryParams {
        entry_id: "made-up".into(),
        revision: Some(1),
    };
    let edit = mine.call::<EditBegin>(&params).await.unwrap().unwrap();
    let edit = EditCancelParams { edit_id: edit.id };
    let begun = mine.call::<Interactive>(&REGION).await.unwrap().unwrap();
    let begun = which(&begun.id);
    let refused = theirs.call::<CancelOperation>(&begun).await.unwrap();
    assert_eq!(refused, Err(Refused::Said(NotCancelled::NotKnown)));
    assert_eq!(theirs.call::<EditCancel>(&edit).await.unwrap(), Ok(false));
    let ended = mine.call::<CancelOperation>(&begun).await.unwrap();
    assert_eq!(ended.unwrap().status, Status::Cancelled);
    let refused = mine.call::<CancelOperation>(&begun).await.unwrap();
    assert_eq!(refused, Err(Refused::Said(NotCancelled::TooLate)));
    for there in [true, false] {
        assert_eq!(mine.call::<EditCancel>(&edit).await.unwrap(), Ok(there));
    }
    running.stop().await;
}
