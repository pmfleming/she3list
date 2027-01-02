//! What becomes of a copy that is still being read when the daemon is told to end, and what
//! everybody else is told meanwhile.
use std::{fmt::Debug, fs, time::Duration};

use anyhow::{Result, ensure};
use clip_api::{
    ClipDaemon, WIPE,
    clipboard::{
        Action, CancelOperation, CaptureChanged, DeleteEntries, Details, EditBegin, EditCancel,
        EditCommit, GetSettings, HistoryChanged, HistoryQuery, HistoryRevision, HistorySearch,
        Interactive, Operation, OperationStatus, Publish, PublishFiles, PublishSensitive,
        PublishText, Screenshot, SessionBegin, SessionEnd, SessionHidden, SessionWait, SetPaused,
        Thumbnail, UpdateSettings, WipeCommit, WipePrepare,
    },
    model::EntrySummary,
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryAction,
        EntryParams, EntryTarget, FilePath, FileSelection, FileSelectionOperation,
        InteractiveScreenshot, OperationParams, PauseParams, PublishParams, PublishTextParams,
        QueryParams, ScreenshotMode, ScreenshotRegion, SearchParams, SensitiveTextParams,
        SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
};
use clip_daemon::{backend, history_store::HistoryStore};
use shelllist_daemon_core::{
    api::CallTo,
    socket::{Answer, Ended, NotDone, Refused, Secret},
};
use tokio::time::Instant;

use crate::support::{Peer, Session, copied, no, until};

/// Another program has copied something and is asked for it, and has given nothing yet.
async fn half_copied() -> Result<(Session, Peer)> {
    let session = Session::logging("warn").await?;
    let mut peer = session.peer().await?;
    crate::support::record(&mut peer).await?;
    half_copy(&session).await?;
    Ok((session, peer))
}

async fn half_copy(session: &Session) -> Result<()> {
    session.screen.holds_back();
    session.screen.copy("text/plain", b"");
    until("the daemon asks for it", async || {
        Ok(session.screen.is_asked().then_some(()))
    })
    .await
}

/// The end has begun, and the door is open until the copy is there.
async fn while_it_ends(session: &Session, peer: &mut Peer) -> Result<Instant> {
    session.terminate()?;
    until("the end begins", async || {
        let page = peer.call::<HistoryQuery>(&QueryParams::default()).await?;
        Ok(is_stopping(&page).then_some(()))
    })
    .await?;
    Ok(Instant::now())
}

fn is_stopping<T, E>(answer: &Answer<T, E>) -> bool {
    matches!(answer, Err(Refused::NotDone(NotDone::Stopping)))
}

/// It knows that it has to end, or is gone already.
async fn told_to_end(session: &Session, peer: &mut Peer) -> Result<()> {
    session.terminate()?;
    until("it ends", async || {
        let asked = peer.call::<HistoryRevision>(&()).await;
        let goes_on = asked.is_ok_and(|it| it != Err(Refused::NotDone(NotDone::Stopping)));
        Ok((!goes_on).then_some(()))
    })
    .await
}

/// What the daemon has left behind. Another daemon would record what is on the clipboard.
fn left_behind(session: &Session) -> Result<Vec<EntrySummary>> {
    let database = session
        .root
        .path()
        .join("data/clip-daemon/history/history.db");
    let store = HistoryStore::open(&database)?;
    let page = store.query(backend::HistoryQuery {
        query: String::new(),
        generation: 1,
        offset: 0,
        limit: 10,
        collapse_self_echoes: false,
    })?;
    store.shutdown()?;
    Ok(page.entries)
}

#[tokio::test]
async fn a_copy_that_is_being_read_when_the_daemon_goes_is_recorded() -> Result<()> {
    let (mut session, mut peer) = half_copied().await?;
    session.screen.gives(b"what was copied ");
    told_to_end(&session, &mut peer).await?;
    session.screen.gives(b"last");
    session.screen.has_given();
    session.ended().await?;
    let there = left_behind(&session)?;
    assert_eq!(there.len(), 1, "{there:?}");
    assert_eq!(there[0].preview, "what was copied last");
    Ok(())
}

/// A program that hangs holds the daemon no longer than any other copy, and the log says
/// what is lost. None of it is there in part.
#[tokio::test]
async fn a_copy_that_never_comes_is_told_when_the_daemon_goes() -> Result<()> {
    let (mut session, mut peer) = half_copied().await?;
    session.screen.gives(b"made-up half");
    let told = Instant::now();
    told_to_end(&session, &mut peer).await?;
    session.ended().await?;
    ensure!(
        told.elapsed() < Duration::from_secs(12),
        "{:?}",
        told.elapsed()
    );
    let log = fs::read_to_string(session.root.path().join("log"))?;
    assert!(log.contains("copied last is not recorded"), "{log}");
    assert!(!log.contains("made-up half"), "{log}");
    assert!(left_behind(&session)?.is_empty());
    Ok(())
}

/// What a person wants kept out stays out. Nobody else would take it back at a logout.
#[tokio::test]
async fn a_pause_that_is_asked_for_during_the_end_keeps_the_copy_out() -> Result<()> {
    for private_mode in [true, false] {
        let (mut session, mut peer) = half_copied().await?;
        session.screen.gives(b"what was copied ");
        while_it_ends(&session, &mut peer).await?;
        let pause = PauseParams {
            paused: true,
            private_mode,
        };
        let mut pause = peer.ask::<SetPaused>(&pause).await?;
        // Long enough for the pause to get there, and not for the door to close.
        tokio::time::sleep(Duration::from_millis(500)).await;
        session.screen.gives(b"last");
        session.screen.has_given();
        let paused = pause.answer().await?;
        assert!(is_stopping(&paused), "{paused:?}");
        session.ended().await?;
        let there = left_behind(&session)?;
        assert!(there.is_empty(), "{there:?}");
        // It is what the person asked for, so nothing is lost.
        let log = fs::read_to_string(session.root.path().join("log"))?;
        assert!(log.is_empty(), "{log}");
    }
    Ok(())
}

/// Each row of the table in the README.
#[tokio::test]
async fn everybody_is_told_at_once_what_becomes_of_their_request_during_the_end() -> Result<()> {
    let (mut session, mut peer) = {
        let session = Session::logging("warn").await?;
        let mut peer = session.peer().await?;
        crate::support::record(&mut peer).await?;
        (session, peer)
    };
    let entry = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let which = EntryParams {
        entry_id: entry.id.clone(),
        revision: None,
    };
    let region = InteractiveScreenshot {
        mode: ScreenshotMode::Region,
        annotate: false,
    };
    let edit = peer.call::<EditBegin>(&which).await?.map_err(no)?;
    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    let window = SessionParams {
        session_id: window.id,
    };
    let begun = peer.call::<Interactive>(&region).await?.map_err(no)?;
    let begun = OperationParams {
        operation_id: begun.id,
    };
    let challenge = peer.call::<WipePrepare>(&()).await?.map_err(no)?;
    half_copy(&session).await?;
    let told = while_it_ends(&session, &mut peer).await?;

    async fn stops<C: CallTo<ClipDaemon>>(peer: &mut Peer, params: C::Params) -> Result<()>
    where
        C::Refused: Debug,
    {
        let name = std::any::type_name::<C>();
        let asked = Instant::now();
        let answer = peer.call::<C>(&params).await?.map(drop);
        let took = asked.elapsed();
        let at_once = took < Duration::from_secs(1);
        ensure!(
            is_stopping(&answer) && at_once,
            "{name}: {answer:?} after {took:?}"
        );
        Ok(())
    }
    async fn answers<C: CallTo<ClipDaemon>>(peer: &mut Peer, params: C::Params) -> Result<()>
    where
        C::Refused: Debug,
    {
        let answer = peer.call::<C>(&params).await?.map(drop);
        let name = std::any::type_name::<C>();
        ensure!(
            matches!(answer, Ok(()) | Err(Refused::Said(_))),
            "{name}: {answer:?}"
        );
        Ok(())
    }

    stops::<HistoryQuery>(&mut peer, QueryParams::default()).await?;
    let search = SearchParams {
        query: "made".into(),
        generation: 1,
        offset: 0,
        limit: 10,
        revision: None,
    };
    stops::<HistorySearch>(&mut peer, search).await?;
    let publish = PublishParams {
        mime: "text/plain".into(),
        bytes: Secret::new(b"made up".to_vec().into()),
    };
    stops::<Publish>(&mut peer, publish).await?;
    let text = PublishTextParams {
        text: Secret::new("made up".into()),
    };
    stops::<PublishText>(&mut peer, text).await?;
    let files = FileSelection {
        operation: FileSelectionOperation::Copy,
        paths: vec![FilePath::new(session.root.path().join("one.png"))],
    };
    stops::<PublishFiles>(&mut peer, files).await?;
    let part = ScreenshotRegion {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    stops::<Screenshot>(&mut peer, part).await?;
    stops::<Interactive>(&mut peer, region).await?;
    let copy = ActionParams::of(&entry.id, entry.revision, EntryAction::Copy);
    stops::<Action>(&mut peer, copy).await?;
    let delete = DeleteEntriesParams {
        entries: vec![EntryTarget {
            opaque_id: entry.id.clone(),
            expected_revision: entry.revision,
        }],
    };
    stops::<DeleteEntries>(&mut peer, delete).await?;
    stops::<EditBegin>(&mut peer, which.clone()).await?;
    let commit = EditCommitParams {
        edit_id: edit.id.clone(),
        value: Secret::new("edited".into()),
        paste_session_id: None,
    };
    stops::<EditCommit>(&mut peer, commit).await?;
    stops::<UpdateSettings>(&mut peer, SettingsUpdate::default()).await?;
    stops::<GetSettings>(&mut peer, ()).await?;
    let wipe = |challenge_id| WipeParams {
        challenge_id,
        response: WIPE.into(),
    };
    // Twice: the challenge is not used up.
    stops::<WipeCommit>(&mut peer, wipe(challenge.id.clone())).await?;
    stops::<WipeCommit>(&mut peer, wipe(challenge.id)).await?;

    answers::<WipePrepare>(&mut peer, ()).await?;
    answers::<HistoryRevision>(&mut peer, ()).await?;
    answers::<Details>(&mut peer, which.clone()).await?;
    let picture = ThumbnailParams {
        entry_id: entry.id,
        revision: None,
        edge: None,
    };
    answers::<Thumbnail>(&mut peer, picture).await?;
    answers::<SessionBegin>(&mut peer, ()).await?;
    answers::<SessionHidden>(&mut peer, window.clone()).await?;
    answers::<SessionWait>(&mut peer, window.clone()).await?;
    answers::<SessionEnd>(&mut peer, window).await?;
    let cancel = EditCancelParams { edit_id: edit.id };
    assert_eq!(peer.call::<EditCancel>(&cancel).await?, Ok(true));
    answers::<OperationStatus>(&mut peer, begun.clone()).await?;
    let mut steps = peer.watch::<Operation>(&begun.operation_id).await?;
    steps.state().await?;
    let mut history = peer.watch::<HistoryChanged>(&()).await?;
    history.state().await?;
    let mut capture = peer.watch::<CaptureChanged>(&()).await?;
    capture.state().await?;
    answers::<CancelOperation>(&mut peer, begun).await?;
    let secret = SensitiveTextParams {
        text: Secret::new("made-up secret".into()),
        expiry_seconds: 0,
    };
    answers::<PublishSensitive>(&mut peer, secret).await?;
    ensure!(
        told.elapsed() < Duration::from_secs(2),
        "{:?}",
        told.elapsed()
    );

    // Last, as it ends the wait for the copy.
    let pause = PauseParams {
        paused: true,
        private_mode: false,
    };
    stops::<SetPaused>(&mut peer, pause).await?;
    assert_eq!(history.end().await?, Ended::Closing);
    assert_eq!(capture.end().await?, Ended::Closing);
    session.ended().await?;
    ensure!(
        told.elapsed() < Duration::from_secs(3),
        "{:?}",
        told.elapsed()
    );
    let there = left_behind(&session)?;
    assert_eq!(there.len(), 1, "{there:?}");
    assert_eq!(there[0].preview, "made-up text");
    let log = fs::read_to_string(session.root.path().join("log"))?;
    assert!(log.is_empty(), "{log}");
    Ok(())
}

/// A program that gives something again and again is given up in time for a clean end.
#[tokio::test]
async fn a_copy_that_comes_too_slowly_is_told_and_the_daemon_ends_well() -> Result<()> {
    let (mut session, mut peer) = half_copied().await?;
    session.screen.gives(b"a");
    let told = Instant::now();
    told_to_end(&session, &mut peer).await?;
    let status = loop {
        if let Ok(status) = session.left_within(Duration::from_secs(1)).await {
            break status;
        }
        ensure!(
            told.elapsed() < Duration::from_secs(20),
            "it is still there"
        );
        session.screen.gives(b"b");
    };
    let log = fs::read_to_string(session.root.path().join("log"))?;
    assert!(
        status.success(),
        "{status} after {:?}: {log}",
        told.elapsed()
    );
    ensure!(
        told.elapsed() < Duration::from_secs(15),
        "{:?}",
        told.elapsed()
    );
    assert!(log.contains("copied last is not recorded"), "{log}");
    assert!(left_behind(&session)?.is_empty());
    Ok(())
}
