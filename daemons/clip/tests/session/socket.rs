//! What belongs to a connection, and what becomes of it when one side goes.
use std::os::unix::fs::PermissionsExt as _;

use anyhow::{Context as _, Result, ensure};
use clip_api::{
    ClipDaemon, LEFT_AFTER_DELETING, WIPE,
    clipboard::{
        Action, CancelOperation, CaptureChanged, Details, EditBegin, EditCancel, EditCommit,
        HistoryChanged, HistoryQuery, HistoryRevision, Interactive, Operation, OperationStatus,
        SessionBegin, SessionEnd, SessionHidden, SessionWait, SetPaused, Thumbnail, WipeCommit,
        WipePrepare,
    },
    model::{EntrySummary, HistoryState, OperationStatus as Status, SessionState},
    params::{
        ActionParams, EditCancelParams, EditCommitParams, EntryAction, EntryParams,
        InteractiveScreenshot, OperationParams, PauseParams, QueryParams, ScreenshotMode,
        SessionParams, ThumbnailParams, WipeParams,
    },
    refusals::{NoOperation, NoPage, NoSession, NotActed, NotCancelled, NotSaved},
};
use clip_daemon::history_store::{HistoryStore, StorePolicy};
use shelllist_daemon_core::{
    BlockingCaller, CannotConnect,
    api::{Call as _, Daemon as _},
    socket::{
        Answer, Body, Ended, Fingerprint, Mismatch, Never, NotDone, Opening, Refused, Secret,
        Unknown,
    },
};
use tokio::time::{Duration, Instant, sleep, timeout};

use crate::support::{Peer, Session, copied, history, no, peer, png, until};

/// Whoever types asks with every letter, and nobody waits for the older answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_newer_question_ends_the_older_ones_in_a_real_history() -> Result<()> {
    const ASKED: &str = "0123456789cfghijklnqstvxyz";
    let mut session = Session::start_with(|root, _| {
        let database = root.join("data/clip-daemon/history/history.db");
        let store = HistoryStore::open(&database).unwrap();
        let policy = StorePolicy {
            admission: true,
            ..StorePolicy::default()
        };
        store.apply_policy(policy).unwrap();
        // Only the oldest one has what is asked for, so each question goes through them all.
        for entry in 0..20 {
            let start = if entry == 0 { ASKED } else { "made up" };
            let text = format!("{start} {} {}", "b".repeat(entry), "word ".repeat(400_000));
            store.insert("text/plain", text.as_bytes()).unwrap();
        }
        store.shutdown().unwrap();
    })
    .await?;
    let mut peer = session.peer().await?;
    // With little to do the older one is answered first, and with much to do the daemon may
    // begin with the newer one. Neither says anything wrong, and neither happens each time.
    let mut begun = 0..ASKED.len() - 2;
    until("a newer question ends an older one", async || {
        let typed = begun.next().context("no older one was ended")?;
        let ask = |length| QueryParams {
            query: ASKED[typed..typed + length].into(),
            ..QueryParams::default()
        };
        let mut older = peer.ask::<HistoryQuery>(&ask(2)).await?;
        sleep(Duration::from_millis(2)).await;
        let mut newer = peer.ask::<HistoryQuery>(&ask(3)).await?;
        let answers = (older.answer().await?, newer.answer().await?);
        let superseded = |it: &_| matches!(it, Err(Refused::Said(NoPage::Superseded)));
        let ended = (superseded(&answers.0), superseded(&answers.1));
        assert_ne!(ended, (true, true));
        for found in [answers.0, answers.1]
            .into_iter()
            .filter(|it| !superseded(it))
        {
            assert_eq!(found.map_err(no)?.total, 1);
        }
        Ok((ended == (true, false)).then_some(()))
    })
    .await?;
    session.shutdown().await
}

const REGION: InteractiveScreenshot = InteractiveScreenshot {
    mode: ScreenshotMode::Region,
    annotate: false,
};

fn which(id: &str) -> OperationParams {
    OperationParams {
        operation_id: id.into(),
    }
}

/// An edit, a window and a picture that is being chosen.
struct Begun {
    edit: String,
    window: SessionParams,
    picture: OperationParams,
}

async fn begin(peer: &mut Peer, entry: &EntrySummary) -> Result<Begun> {
    let params = EntryParams {
        entry_id: entry.id.clone(),
        revision: None,
    };
    let edit = peer.call::<EditBegin>(&params).await?.map_err(no)?.id;
    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?.id;
    // There is one place for a picture. Whoever had it may have gone just now.
    let picture = until("the place for a picture is free", async || {
        Ok(peer.call::<Interactive>(&REGION).await?.ok())
    });
    Ok(Begun {
        edit,
        picture: which(&picture.await?.id),
        window: SessionParams { session_id: window },
    })
}

/// Nothing of it can be seen, used or ended on this connection.
async fn unknown(peer: &mut Peer, begun: &Begun, entry: &EntrySummary) -> Result<()> {
    let refused = peer.call::<OperationStatus>(&begun.picture).await?;
    assert_eq!(refused, Err(Refused::Said(NoOperation::NotKnown)));
    let refused = peer.call::<CancelOperation>(&begun.picture).await?;
    assert_eq!(refused, Err(Refused::Said(NotCancelled::NotKnown)));
    let mut steps = peer.watch::<Operation>(&begun.picture.operation_id).await?;
    let not_known = Ended::Refused(Refused::Said(NoOperation::NotKnown));
    assert_eq!(steps.end().await?, not_known);
    let cancel = EditCancelParams {
        edit_id: begun.edit.clone(),
    };
    assert!(!peer.call::<EditCancel>(&cancel).await?.map_err(no)?);
    let commit = EditCommitParams {
        edit_id: begun.edit.clone(),
        value: Secret::new("nobody asked for this".into()),
        paste_session_id: None,
    };
    let refused = peer.call::<EditCommit>(&commit).await?.unwrap_err();
    assert_eq!(refused, Refused::Said(NotSaved::NoEdit));
    let refused = peer.call::<SessionHidden>(&begun.window).await?;
    assert_eq!(refused, Err(Refused::Said(NoSession::NotKnown)));
    let paste = ActionParams {
        session_id: Some(begun.window.session_id.clone()),
        ..ActionParams::of(&entry.id, entry.revision, EntryAction::Paste)
    };
    let refused = peer.call::<Action>(&paste).await?;
    assert_eq!(refused, Err(Refused::Said(NotActed::NoSession)));
    Ok(())
}

/// Nobody else can use it, it ends with the connection, and a new daemon knows nothing of it.
#[tokio::test]
async fn what_was_begun_belongs_to_its_connection_and_to_this_daemon() -> Result<()> {
    let (mut session, mut first) = Session::recording().await?;
    let entry = copied(&session, &mut first, "text/plain", b"made-up text").await?;
    let old = history(&mut first).await?;
    let begun = begin(&mut first, &entry).await?;
    let mut second = session.peer().await?;
    unknown(&mut second, &begun, &entry).await?;
    drop(first);
    // It gets the place for a picture, so that of the first one has ended.
    let begun_later = begin(&mut second, &entry).await?;
    unknown(&mut second, &begun, &entry).await?;

    session.crash().await?;
    assert!(second.call::<SessionBegin>(&()).await.is_err());
    let mut third = session.peer().await?;
    for begun in [&begun, &begun_later] {
        unknown(&mut third, begun, &entry).await?;
    }
    begin(&mut third, &entry).await?;
    let new = history(&mut third).await?;
    assert_ne!(new.seal.epoch, old.seal.epoch);
    assert_eq!(new.entries[0].id, entry.id);
    // Nothing was done that nobody had confirmed.
    assert_eq!(session.screen.published(), 0);
    assert!(session.effects().iter().all(|it| it == "choose"));
    session.shutdown().await
}

/// A paste goes to the window that was there first, once, and only when the picker is hidden.
#[tokio::test]
async fn a_paste_is_done_once_and_never_by_a_new_daemon() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let prepare = async |peer: &mut Peer| -> Result<SessionParams> {
        let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
        let revision = history(peer).await?.entries[0].revision;
        let paste = ActionParams {
            session_id: Some(window.id.clone()),
            ..ActionParams::of(&entry.id, revision, EntryAction::Paste)
        };
        let prepared = peer.call::<Action>(&paste).await?.map_err(no)?;
        anyhow::ensure!(prepared.status == Status::PastePrepared, "{prepared:?}");
        Ok(SessionParams {
            session_id: window.id,
        })
    };
    let first = prepare(&mut peer).await?;
    let second = prepare(&mut peer).await?;
    peer.call::<SessionHidden>(&first).await?.map_err(no)?;
    let again = peer.call::<SessionHidden>(&first).await?;
    assert_eq!(again, Err(Refused::Said(NoSession::NotKnown)));
    let waited = peer.call::<SessionWait>(&first).await?.map_err(no)?;
    assert_eq!(waited.state, SessionState::Finished);
    assert_eq!(session.effects(), ["paste"]);

    // The window is hidden, and the daemon is killed before it pastes.
    peer.call::<SessionHidden>(&second).await?.map_err(no)?;
    session.crash().await?;
    let mut fresh = session.peer().await?;
    let refused = fresh.call::<SessionHidden>(&second).await?;
    assert_eq!(refused, Err(Refused::Said(NoSession::NotKnown)));
    // A new window does not inherit what was prepared.
    let window = fresh.call::<SessionBegin>(&()).await?.map_err(no)?;
    let window = SessionParams {
        session_id: window.id,
    };
    fresh.call::<SessionHidden>(&window).await?.map_err(no)?;
    fresh.call::<SessionWait>(&window).await?.map_err(no)?;
    // Longer than it takes to paste.
    sleep(Duration::from_millis(700)).await;
    assert_eq!(session.effects(), ["paste"]);

    // Whoever goes takes along what was prepared.
    let third = prepare(&mut fresh).await?;
    fresh.call::<SessionHidden>(&third).await?.map_err(no)?;
    drop(fresh);
    sleep(Duration::from_millis(700)).await;
    assert_eq!(session.effects(), ["paste"]);
    session.shutdown().await
}

/// What a watch tells: how it is, and then every other state.
#[tokio::test]
async fn a_watch_begins_with_what_is_so_and_hears_what_changes() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let mut watcher = session.peer().await?;
    let mut histories = watcher.watch::<HistoryChanged>(&()).await?;
    let HistoryState::Readable(before) = histories.state().await? else {
        anyhow::bail!("no history");
    };
    assert_eq!(before.seal, history(&mut peer).await?.seal);
    copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let changed = histories.state().await?;
    let HistoryState::Readable(after) = changed else {
        anyhow::bail!("no history");
    };
    assert_eq!(after.seal.epoch, before.seal.epoch);
    assert!(after.seal.revision > before.seal.revision);

    let mut captures = watcher.watch::<CaptureChanged>(&()).await?;
    let now = captures.state().await?;
    assert_eq!((now.paused, now.private_mode), (Some(false), false));
    let private = PauseParams {
        paused: true,
        private_mode: true,
    };
    peer.call::<SetPaused>(&private).await?.map_err(no)?;
    let now = captures.until(|it| it.paused == Some(true)).await?;
    assert!(now.private_mode && now.verified);
    watcher.stop(captures).await?;
    watcher.stop(histories).await?;
    session.shutdown().await
}

/// The daemon goes while somebody watches, and while something is being done.
#[tokio::test]
async fn whoever_watches_hears_that_the_daemon_goes() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let mut histories = peer.watch::<HistoryChanged>(&()).await?;
    histories.state().await?;
    let mut captures = peer.watch::<CaptureChanged>(&()).await?;
    captures.state().await?;
    let mut asked = peer.ask::<Interactive>(&REGION).await?;
    asked.answer().await?.map_err(no)?;
    let mut steps = asked.then();
    session.terminate()?;
    assert_eq!(histories.end().await?, Ended::Closing);
    assert_eq!(captures.end().await?, Ended::Closing);
    let ended = steps.end().await?;
    assert!(
        matches!(ended, Ended::Closing | Ended::Finished),
        "{ended:?}"
    );
    session.ended().await
}

/// Hyprland has much to do. The person still pastes where they were.
#[tokio::test]
async fn a_compositor_that_takes_its_time_still_names_the_window() -> Result<()> {
    let mut session = Session::start().await?;
    std::fs::write(session.root.path().join("hyprland-is-slow"), "")?;
    let mut peer = session.peer().await?;
    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    assert!(window.target_available);
    session.shutdown().await
}

/// What another window has begun can neither be waited for nor ended.
#[tokio::test]
async fn a_paste_session_is_for_its_own_connection_alone() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let mut other = session.peer().await?;
    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    let paste = ActionParams {
        session_id: Some(window.id.clone()),
        ..ActionParams::of(&entry.id, entry.revision, EntryAction::Paste)
    };
    peer.call::<Action>(&paste).await?.map_err(no)?;
    let window = SessionParams {
        session_id: window.id,
    };
    let not_known = || Err(Refused::Said(NoSession::NotKnown));
    // It is told nothing of it, and it goes on.
    let ended = other.call::<SessionEnd>(&window).await?.map_err(no)?;
    assert_eq!(
        (ended.target_available, ended.state),
        (false, SessionState::Ended)
    );
    let hidden = other.call::<SessionHidden>(&window).await?.map(drop);
    assert_eq!(hidden, not_known());
    peer.call::<SessionHidden>(&window).await?.map_err(no)?;
    let waited = other.call::<SessionWait>(&window).await?.map(drop);
    assert_eq!(waited, not_known());
    other.call::<SessionEnd>(&window).await?.map_err(no)?;
    let waited = peer.call::<SessionWait>(&window).await?.map_err(no)?;
    assert_eq!(waited.state, SessionState::Finished);
    assert_eq!(session.effects(), ["paste"]);
    session.shutdown().await
}

/// An answer that is under way when the daemon is told to stop still comes.
#[tokio::test]
async fn no_answer_is_lost_when_the_daemon_goes() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    let paste = ActionParams {
        session_id: Some(window.id.clone()),
        ..ActionParams::of(&entry.id, entry.revision, EntryAction::Paste)
    };
    peer.call::<Action>(&paste).await?.map_err(no)?;
    let window = SessionParams {
        session_id: window.id,
    };
    peer.call::<SessionHidden>(&window).await?.map_err(no)?;
    // It answers when the paste is done, which takes longer than the signal.
    let mut waiting = peer.ask::<SessionWait>(&window).await?;
    session.terminate()?;
    let waited = waiting.answer().await?.map_err(no)?;
    assert_eq!(waited.state, SessionState::Finished);
    assert_eq!(session.effects(), ["paste"]);
    session.ended().await
}

/// Also when that takes longer than a question has at the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_is_finished_and_answered_when_the_daemon_goes() -> Result<()> {
    is_finished_and_answered(true).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_is_finished_and_answered_also_while_the_daemon_records() -> Result<()> {
    is_finished_and_answered(false).await
}

async fn is_finished_and_answered(paused: bool) -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let target = EntryParams {
        entry_id: entry.id,
        revision: None,
    };
    let edit = peer.call::<EditBegin>(&target).await?.map_err(no)?;
    let recording = PauseParams {
        paused,
        private_mode: false,
    };
    peer.call::<SetPaused>(&recording).await?.map_err(no)?;
    session.screen.takes(Duration::from_secs(5));
    let commit = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new("edited".into()),
        paste_session_id: None,
    };
    let before = history(&mut peer).await?.revision;
    let mut saving = peer.ask::<EditCommit>(&commit).await?;
    until("it is written", async || {
        let now = history(&mut peer).await?.revision;
        Ok((now != before).then_some(()))
    })
    .await?;
    session.terminate()?;
    let committed = saving.answer().await?.map_err(no)?;
    assert!(committed.publication.published, "{committed:?}");
    session.ended().await?;

    session.start_again()?;
    let mut peer = session.peer().await?;
    let details = peer.call::<Details>(&target).await?.map_err(no)?;
    assert_eq!(details.text.unwrap().reveal_secret(), "edited");
    session.shutdown().await
}

/// systemd kills it after 30 seconds, and there is room to spare.
const ENDS_WITHIN: Duration = Duration::from_secs(26);

/// The edit is in the history, and the compositor does not take it. Whoever asked is told that
/// nobody knows how it ends, and the next daemon finds everything that was written.
async fn ends_in_time(paused: bool) -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let target = EntryParams {
        entry_id: entry.id,
        revision: None,
    };
    let edit = peer.call::<EditBegin>(&target).await?.map_err(no)?;
    let recording = PauseParams {
        paused,
        private_mode: false,
    };
    peer.call::<SetPaused>(&recording).await?.map_err(no)?;
    session.screen.takes(Duration::from_secs(45));
    let commit = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new("edited".into()),
        paste_session_id: None,
    };
    let before = history(&mut peer).await?.revision;
    let mut saving = peer.ask::<EditCommit>(&commit).await?;
    until("it is written", async || {
        let now = history(&mut peer).await?.revision;
        Ok((now != before).then_some(()))
    })
    .await?;
    // A picture waits for its turn, and nobody needs it any more.
    let picture = ThumbnailParams {
        entry_id: target.entry_id.clone(),
        revision: None,
        edge: None,
    };
    let mut drawing = peer.ask::<Thumbnail>(&picture).await?;
    let told = Instant::now();
    session.terminate()?;
    let drawn = drawing.answer().await?.map(drop);
    assert_eq!(drawn, Err(Refused::NotDone(NotDone::Stopping)));
    // Whoever asks now is turned away at once.
    let refused = peer.call::<HistoryRevision>(&()).await?.map(drop);
    assert_eq!(refused, Err(Refused::NotDone(NotDone::Stopping)));
    let answer = timeout(ENDS_WITHIN, saving.answer()).await;
    let left = session.left_within(ENDS_WITHIN).await;
    let left = left.with_context(|| format!("it is there after {:?}", told.elapsed()))?;
    ensure!(told.elapsed() < ENDS_WITHIN, "{:?}", told.elapsed());
    // By itself, and it says that something was cut off.
    assert_eq!(left.code(), Some(1));
    let answer = answer??;
    let late = matches!(answer, Err(Refused::Unknown(Unknown::Late)));
    ensure!(late, "{answer:?}");

    // Opening finds nothing that is broken or half done.
    let status = session.command(&["store-status"]).output().await?;
    assert!(status.status.success(), "{status:?}");
    session.start_again()?;
    let mut peer = session.peer().await?;
    let now = history(&mut peer).await?;
    assert_eq!((now.total, now.entries.len()), (1, 1));
    let details = peer.call::<Details>(&target).await?.map_err(no)?;
    assert_eq!(details.text.unwrap().reveal_secret(), "edited");
    session.kill().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_whose_work_hangs_ends_in_time() -> Result<()> {
    ends_in_time(true).await
}

/// Then the capture does not end either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_records_and_whose_work_hangs_ends_in_time() -> Result<()> {
    ends_in_time(false).await
}

/// The person has saved their picture, and it is being written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_being_written_is_not_cancelled_any_more() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let image = copied(&session, &mut peer, "image/png", png().leak()).await?;
    session.screen.takes(Duration::from_secs(1));
    let before = history(&mut peer).await?.revision;
    let annotate = ActionParams::of(&image.id, image.revision, EntryAction::Annotate);
    let mut asked = peer.ask::<Action>(&annotate).await?;
    let begun = asked.answer().await?.map_err(no)?;
    until("it is written", async || {
        let now = history(&mut peer).await?.revision;
        Ok((now != before).then_some(()))
    })
    .await?;
    let refused = peer.call::<CancelOperation>(&which(&begun.id)).await?;
    assert_eq!(refused, Err(Refused::Said(NotCancelled::TooLate)));
    let last = asked.then().until(|it| it.status.is_over()).await?;
    assert_eq!(last.status, Status::Completed);
    session.shutdown().await
}

/// The warning is for people, and says what a wipe cannot take back.
#[tokio::test]
async fn a_wipe_says_what_it_could_not_clear() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    session.screen.never_clears();
    let challenge = peer.call::<WipePrepare>(&()).await?.map_err(no)?;
    let wipe = WipeParams {
        challenge_id: challenge.id,
        response: WIPE.into(),
    };
    let wiped = peer.call::<WipeCommit>(&wipe).await?.map_err(no)?;
    let warning = wiped.warning.context("no warning")?;
    assert!(warning.contains("did not clear the clipboard"), "{warning}");
    assert_eq!(history(&mut peer).await?.total, 0);
    let entry = copied(&session, &mut peer, "text/plain", b"another").await?;
    let delete = ActionParams::of(&entry.id, entry.revision, EntryAction::Delete);
    let deleted = peer.call::<Action>(&delete).await?.map_err(no)?;
    assert!(deleted.message.contains(LEFT_AFTER_DELETING), "{deleted:?}");
    session.shutdown().await
}

/// Another build is turned away at the opening, and a command line has the blocking caller.
#[tokio::test]
async fn another_build_is_turned_away_and_a_command_line_can_ask() -> Result<()> {
    let session = Session::start().await?;
    let name = ClipDaemon::OPENING.name;
    let fingerprint = Fingerprint::from_bytes([7; 32]);
    let another = Opening { name, fingerprint };
    let (_stream, theirs) = peer::exchange(&session.socket(), &another).await?;
    assert_eq!(another.check(&theirs), Err(Mismatch::OtherBuild));
    assert_eq!(ClipDaemon::OPENING.check(&theirs), Ok(()));
    let missing = session.root.path().join("run/other.sock");
    let socket = session.socket();
    let asked = tokio::task::spawn_blocking(move || {
        let nobody = BlockingCaller::connect(ClipDaemon, &missing, peer::PATIENCE);
        assert_eq!(nobody.err(), Some(CannotConnect::NotRunning));
        let mut caller = BlockingCaller::connect(ClipDaemon, &socket, peer::PATIENCE)?;
        let status = caller.call::<OperationStatus>(&OperationStatus::example(), peer::PATIENCE);
        anyhow::Ok(status.is_err())
    });
    assert!(asked.await??);
    Ok(())
}

/// The socket is only for the person, and only one daemon has it.
#[tokio::test]
async fn a_folder_for_everybody_is_refused_and_so_is_a_second_daemon() -> Result<()> {
    let mut session = Session::start().await?;
    let mode = std::fs::metadata(session.socket())?.permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
    let second = session.command(&["daemon"]).output().await?;
    assert!(!second.status.success());
    let mut peer = session.peer().await?;
    history(&mut peer).await?;
    session.shutdown().await?;
    let run = session.root.path().join("run");
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755))?;
    let open = session.command(&["daemon"]).output().await?;
    assert!(!open.status.success());
    assert!(!session.socket().exists());
    Ok(())
}

/// What no typed caller can send is refused, and the connection is as good as before.
#[tokio::test]
async fn a_body_that_is_no_message_is_refused_and_nothing_else() -> Result<()> {
    let session = Session::start().await?;
    let mut peer = session.peer().await?;
    let any = |it: &str| Body::write(it, u32::MAX);
    let most = Action::MOST_PARAMS;
    let large = "x".repeat(most as usize);
    for (method, body, why) in [
        (Action::NUMBER, "made up", NotDone::Unreadable),
        (Action::NUMBER, large.as_str(), NotDone::TooLarge { most }),
        (u16::MAX, "made up", NotDone::NotServed),
    ] {
        let answer = peer.call_raw(method, any(body)?).await?;
        let answer: Answer<(), Never> = answer.read()?;
        assert_eq!(answer, Err(Refused::NotDone(why)));
    }
    let ended: Ended<Never> = peer.watch_raw(u16::MAX, any("")?).await?.read()?;
    assert_eq!(ended, Ended::Refused(Refused::NotDone(NotDone::NotServed)));
    history(&mut peer).await?;
    Ok(())
}
