//! What becomes of a copy that is still being read when the daemon is told to end.
use std::{fs, time::Duration};

use anyhow::{Result, ensure};
use clip_api::{clipboard::HistoryRevision, model::EntrySummary};
use clip_daemon::{backend::HistoryQuery, history_store::HistoryStore};
use shelllist_daemon_core::socket::{NotDone, Refused};
use tokio::time::Instant;

use crate::support::{Peer, Session, until};

/// Another program has copied something and is asked for it, and has given nothing yet.
async fn half_copied() -> Result<(Session, Peer)> {
    let session = Session::logging("warn").await?;
    let mut peer = session.peer().await?;
    crate::support::record(&mut peer).await?;
    session.screen.holds_back();
    session.screen.copy("text/plain", b"");
    until("the daemon asks for it", async || {
        Ok(session.screen.is_asked().then_some(()))
    })
    .await?;
    Ok((session, peer))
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
    let page = store.query(HistoryQuery {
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
