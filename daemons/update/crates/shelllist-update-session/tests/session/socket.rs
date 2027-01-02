//! What belongs to the connections and to the stream, with the real process.
use anyhow::Result;
use shelllist_daemon_core::{
    BlockingCaller, CannotConnect,
    api::{Call as _, Daemon as _},
    socket::{Ended, Event, Fingerprint, Mismatch, NotDone, Opening, Refused},
};
use tokio::time::{Duration, timeout};
use update_api::{
    UpdateDaemon, examples,
    overview::Reported,
    runs::{JobState, Phase},
    session::{Changed, Generations, Overview, Refresh},
};

use super::{
    declarations::alive,
    support::{self, PATIENCE, Session, no},
};

#[tokio::test]
async fn a_watch_begins_with_the_whole_state_and_hears_of_each_run() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let mut watching = peer.watch::<Changed>(&()).await?;
    let first = watching.state().await?;
    assert!(first.available && first.jobs.is_empty() && first.history > 0);
    let run = session.place.run(Phase::Building, 1)?;
    let (before, mut last) = (first.history, first);
    let wait = async {
        loop {
            let state = watching.state().await?;

            assert!(state.history >= last.history, "it never goes back");
            let done = state.jobs.iter().any(|it| it.status == JobState::Failed);
            let counted = state.history > before;
            if done && counted {
                return anyhow::Ok(state);
            }
            last = state;
        }
    };
    let state = timeout(PATIENCE, wait).await??;
    assert_eq!(state.jobs.len(), 1);
    assert!(state.jobs[0].finished_at.is_some(), "{run}");
    // Who comes later begins with the same.
    let mut other = session.peer().await?;
    let begins = other.watch::<Changed>(&()).await?.state().await?;
    assert_eq!(begins.jobs, state.jobs);
    peer.stop(watching).await?;
    session.shutdown().await
}

/// A reader that hangs costs nobody else anything, and the daemon ends beside it.
#[tokio::test]
async fn a_reader_that_hangs_holds_nobody_up_and_the_end_is_told() -> Result<()> {
    let mut session = Session::start().await?;
    let mut hanging = session.peer().await?;
    let _watching = hanging.watch::<Changed>(&()).await?;
    hanging.hang();
    for _ in 0..40 {
        hanging.ask::<Overview>(&()).await?;
    }
    let mut peer = session.peer().await?;
    let mut watching = peer.watch::<Changed>(&()).await?;
    watching.state().await?;
    for _ in 0..20 {
        peer.call::<Refresh>(&()).await?.map_err(no)?;
    }
    session.shutdown().await?;
    loop {
        match watching.next().await? {
            Ok(Event::State(_) | Event::Missed(_)) => {}
            Err(ended) => {
                assert_eq!(ended, Ended::Closing);
                break;
            }
        }
    }
    assert!(peer.call::<Refresh>(&()).await.is_err());
    Ok(())
}

/// What is under way when the daemon is told to end has its time and is answered. Whoever asks
/// after that hears that nothing was done.
#[tokio::test]
async fn a_call_under_way_is_answered_before_the_daemon_ends() -> Result<()> {
    let mut session = Session::start().await?;
    session.place.order("slow")?;
    let mut peer = session.peer().await?;
    let mut list = peer.ask::<Generations>(&Generations::example()).await?;
    let mut report = peer.ask::<Overview>(&()).await?;
    support::until("the workers", || session.place.started().len() == 2).await?;
    session.tell_to_end()?;
    let late = async {
        loop {
            // It has not heard of the end yet when it answers.
            if let Err(why) = peer.call::<Refresh>(&()).await? {
                return anyhow::Ok(why);
            }
        }
    };
    assert_eq!(
        timeout(PATIENCE, late).await??,
        Refused::NotDone(NotDone::Stopping)
    );
    assert_eq!(list.answer().await?.map_err(no)?, examples::generations());
    let report = report.answer().await?.map_err(no)?;
    assert!(matches!(report.report, Reported::Known(_)));
    session.ended().await
}

/// One that takes longer than the daemon waits is not silently lost either: the connection ends
/// without an answer, which every caller takes for "nobody knows". Its worker ends too.
#[tokio::test]
async fn a_call_that_takes_too_long_for_the_end_ends_with_its_connection() -> Result<()> {
    let mut session = Session::start().await?;
    session.place.order("silent")?;
    let mut peer = session.peer().await?;
    let mut list = peer.ask::<Generations>(&Generations::example()).await?;
    support::until("the worker", || !session.place.started().is_empty()).await?;
    session.tell_to_end()?;
    let answer = list.answer().await.unwrap_err();
    assert_eq!(answer.to_string(), "the connection ended");
    session.ended().await?;
    let worker = session.place.started()[0];
    support::until("the end of the worker", || !alive(worker)).await
}

#[tokio::test]
async fn another_build_is_turned_away_and_a_second_daemon_ends() -> Result<()> {
    let mut session = Session::start().await?;
    let name = support::peer::exchange(&session.place.socket(), &UpdateDaemon::OPENING)
        .await?
        .1;
    assert_eq!(UpdateDaemon::OPENING.check(&name), Ok(()));
    let another = Opening {
        fingerprint: Fingerprint::from_bytes([0; 32]),
        ..UpdateDaemon::OPENING
    };
    let (_, theirs) = support::peer::exchange(&session.place.socket(), &another).await?;
    assert_eq!(another.check(&theirs), Err(Mismatch::OtherBuild));
    let socket = session.place.socket();
    let called = tokio::task::spawn_blocking(move || {
        let second = Duration::from_secs(5);
        let mut caller = BlockingCaller::connect(UpdateDaemon, &socket, second)?;
        anyhow::Ok(caller.call::<Refresh>(&(), second).is_ok())
    });
    assert!(called.await??);

    let second = tokio::process::Command::new(env!("CARGO_BIN_EXE_update-daemon"))
        .arg("daemon")
        .env_clear()
        .env("HOME", session.place.path("home"))
        .env("XDG_RUNTIME_DIR", session.place.path("run"))
        .env("BAR_DAEMON_UPDATE_DESKTOP", "0")
        .env("BAR_DAEMON_UPDATE_STATE_DIR", session.place.path("state"))
        .output();
    let second = timeout(PATIENCE, second).await??;
    assert!(!second.status.success());
    let mut peer = session.peer().await?;
    peer.call::<Refresh>(&()).await?.map_err(no)?;
    session.shutdown().await?;
    let gone = session.place.socket();
    let asked = BlockingCaller::connect(UpdateDaemon, &gone, Duration::from_secs(1));
    assert!(matches!(asked, Err(CannotConnect::NotRunning)));
    Ok(())
}
