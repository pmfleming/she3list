//! The socket of the real process, with the desktop of the tests: what belongs to a
//! connection, what becomes of it when one side goes, and the streams.
use crate::{
    NOT_KNOWN, launch, operation,
    support::{self, Peer, Session, applications, begin, no, peer::Watching, refresh},
};
use anyhow::{Context, Result};
use app_api::{
    AppDaemon,
    applications::{
        CancelOperation, Execute, History, Operation, OperationStatus, ResourcesChanged, Revision,
        WindowsChanged,
    },
    model::OperationStatus as Status,
    params::{ExecuteParams, ResourceHistoryParams},
    refusals::NotBegun,
};
use serde_json::json;
use shelllist_daemon_core::{
    BlockingCaller, CannotConnect,
    api::Daemon as _,
    socket::{Ended, Event, Fingerprint, Mismatch, Opening, Refused},
};
use tokio::time::{Duration, sleep};

/// A launch whose sender comes again with the same key.
fn keyed(id: &str, key: &str) -> ExecuteParams {
    ExecuteParams {
        request_id: Some(key.into()),
        ..launch(id)
    }
}

#[tokio::test]
async fn work_belongs_to_its_connection_and_nothing_is_replayed_after_a_crash() -> Result<()> {
    let mut session = Session::start(true).await?;
    let handoff = session.state_path("handoff.pid");
    let mut a = session.peer().await?;
    let mut b = session.peer().await?;
    let begun = begin(&mut a, &launch("slow.desktop")).await?;
    let pid = session.pid("handoff.pid").await?;
    let which = operation(&begun.id);
    let refused = b.call::<OperationStatus>(&which).await?;
    assert_eq!(refused, Err(NOT_KNOWN));
    let refused = b.call::<CancelOperation>(&which).await?;
    assert_eq!(refused, Err(NOT_KNOWN));
    // Nobody hears of somebody else's operation either.
    let mut foreign = b.watch::<Operation>(&begun.id).await?;
    assert_eq!(foreign.end().await?, Ended::Refused(NOT_KNOWN));
    assert!(support::running(pid));
    drop(a);
    support::stopped(pid).await?;
    b.call::<Revision>(&()).await?.map_err(no)?;

    // The effect starts, but this peer never reads that it was accepted. When it goes, what
    // it began ends, and nobody else is touched.
    std::fs::remove_file(&handoff)?;
    let mut unread = session.peer().await?;
    unread.ask::<Execute>(&launch("slow.desktop")).await?;
    let unread_pid = session.pid("handoff.pid").await?;
    drop(unread);
    support::stopped(unread_pid).await?;
    b.call::<Revision>(&()).await?.map_err(no)?;

    // SIGKILL during an accepted handoff: unlike graceful disconnect, an OS
    // crash cannot promise rollback. The new owner must report unknown, not
    // infer completion or replay. Session::drop kills only this private child.
    std::fs::remove_file(&handoff)?;
    let mut crashing = session.peer().await?;
    let uncertain = begin(&mut crashing, &launch("slow.desktop")).await?;
    let uncertain_pid = session.pid("handoff.pid").await?;
    session.crash_restart().await?;
    assert!(crashing.call::<Revision>(&()).await.is_err());
    let mut fresh = session.peer().await?;
    let status = fresh.call::<OperationStatus>(&which).await?;
    assert_eq!(status, Err(NOT_KNOWN));
    applications(&mut fresh).await?;
    let which = operation(&uncertain.id);
    let status = fresh.call::<OperationStatus>(&which).await?;
    assert_eq!(status, Err(NOT_KNOWN), "it was sent without a key");
    // Reconnect reads must not restart either handoff. The retained PID is
    // evidence of no replay, not evidence of the uncertain action's success.
    assert_eq!(session.pid("handoff.pid").await?, uncertain_pid);
    session.shutdown().await
}

/// What follows the answer of a launch, also when there is nothing left to follow: whoever
/// asks later gets the last state and the end.
#[tokio::test]
async fn an_operation_is_followed_to_its_end_and_has_a_state_after_it() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let mut begun = begin(&mut peer, &launch("ok.desktop")).await?;
    let (mut last, mut revision) = (None, 0);
    let ended = loop {
        match begun.states.next().await? {
            Ok(Event::State(state)) => {
                assert!(last.is_none() || state.revision > revision, "{state:?}");
                revision = state.revision;
                last = Some(state);
            }
            Ok(missed) => anyhow::bail!("{missed:?}"),
            Err(ended) => break ended,
        }
    };
    assert_eq!(ended, Ended::Finished);
    let last = last.context("no state")?;
    assert_eq!(last.status, Status::Completed, "{last:?}");
    let mut later = peer.watch::<Operation>(&begun.id).await?;
    assert_eq!(later.state().await?, last);
    assert_eq!(later.end().await?, Ended::Finished);
    session.shutdown().await
}

/// Whoever makes temporary workspaces, in a build that cannot.
struct WorkspaceOwner;
#[zbus::interface(name = "org.laufan.BarDaemon2")]
impl WorkspaceOwner {
    fn call(&self, _method: &str, _params: &str) -> &str {
        r#"{"ok":false,"error":{"code":"unsupported-method"}}"#
    }
}

/// A caller whose connection broke sends the same request again on another one, also after
/// the daemon was killed. It is done once.
#[tokio::test]
async fn a_request_that_is_sent_again_with_its_key_is_done_once() -> Result<()> {
    let mut session = Session::start_recording_launches().await?;
    let arguments = session.state_path("arguments");
    let mut peer = session.peer().await?;
    // Nobody can say where it would go, so it is not begun.
    let early = peer.call::<Execute>(&keyed("ok.desktop", "early")).await?;
    assert_eq!(early, Err(Refused::Said(NotBegun::NoWorkspace)));
    let bus = session.other_connection().await?;
    bus.object_server()
        .at("/org/laufan/BarDaemon", WorkspaceOwner)
        .await?;
    bus.request_name("org.laufan.BarCompositorDaemon").await?;
    // What was refused was not done, and is not done when it comes again either.
    let stale = ExecuteParams {
        expected_revision: Some(1),
        ..keyed("ok.desktop", "stale")
    };
    let changed = Refused::Said(NotBegun::Changed);
    assert_eq!(peer.call::<Execute>(&stale).await?, Err(changed));
    let again = peer.call::<Execute>(&stale).await?.map_err(no)?;
    assert_eq!(again.status, Status::Failed, "the key was used");
    assert!(!arguments.exists());

    let done = keyed("ok.desktop", "done");
    let mut begun = begin(&mut peer, &done).await?;
    let last = begun.until(Status::Completed).await?;
    std::fs::remove_file(&arguments)?;
    let mut stranger = session.peer().await?;
    let theirs = stranger.call::<Execute>(&done).await?;
    assert_eq!(theirs, Err(Refused::Said(NotBegun::KeyOfAnother)));
    let other = ExecuteParams {
        workspace_id: Some("3".into()),
        ..done.clone()
    };
    let refused = peer.call::<Execute>(&other).await?;
    assert_eq!(refused, Err(Refused::Said(NotBegun::KeyUsed)));
    let slow = keyed("slow.desktop", "slow");
    let pending = begin(&mut peer, &slow).await?;
    let pid = session.pid("handoff.pid").await?;
    drop(peer);
    support::stopped(pid).await?;
    // The connection that asked is gone, and whoever knows the key may ask.
    let which = operation(&pending.id);
    let cancelled = support::within(async || {
        let status = stranger.call::<OperationStatus>(&which);
        status.await.map(Result::ok)
    });
    assert_eq!(cancelled.await?.status, Status::Cancelled);
    std::fs::remove_file(&arguments)?;
    for (params, status) in [(&done, Status::Completed), (&slow, Status::Cancelled)] {
        // It is followed like any other, and is over already.
        let mut asked = stranger.ask::<Execute>(params).await?;
        let answer = asked.answer().await?.map_err(no)?;
        assert_eq!(answer.status, status);
        let mut states = asked.then();
        assert_eq!(states.state().await?, answer);
        assert_eq!(states.end().await?, Ended::Finished);
    }
    assert!(!arguments.exists());

    // One is handed over when the daemon is killed.
    std::fs::remove_file(session.state_path("handoff.pid"))?;
    let lost = keyed("slow.desktop", "lost");
    begin(&mut stranger, &lost).await?;
    let pid = session.pid("handoff.pid").await?;
    std::fs::remove_file(&arguments)?;
    session.crash_restart().await?;
    let mut fresh = session.peer().await?;
    let status = fresh.call::<Execute>(&lost).await?.map_err(no)?.status;
    assert_eq!(status, Status::Unknown);
    let again = fresh.call::<Execute>(&done).await?.map_err(no)?;
    assert_eq!((again.status, again.id), (last.status, last.id));
    assert_eq!(session.pid("handoff.pid").await?, pid);
    assert!(!arguments.exists(), "nothing was launched a second time");
    session.shutdown().await
}

/// Another build is turned away at the opening, and a command line has the blocking caller.
#[tokio::test]
async fn another_build_is_turned_away_and_a_command_line_can_ask() -> Result<()> {
    let session = Session::start(true).await?;
    let name = AppDaemon::OPENING.name;
    let fingerprint = Fingerprint::from_bytes([7; 32]);
    let another = Opening { name, fingerprint };
    let (mut stream, theirs) = support::peer::exchange(&session.socket(), &another).await?;
    // It says who it is, so that the other side can say what is wrong, and then it closes.
    assert_eq!(another.check(&theirs), Err(Mismatch::OtherBuild));
    assert_eq!(AppDaemon::OPENING.check(&theirs), Ok(()));
    let mut more = [0; 1];
    let read = tokio::io::AsyncReadExt::read(&mut stream, &mut more);
    assert!(matches!(
        tokio::time::timeout(support::DEADLINE, read).await?,
        Ok(0) | Err(_)
    ));
    // A command line has the blocking caller.
    let missing = session.root.path().join("run/other.sock");
    let socket = session.socket();
    let asked = tokio::task::spawn_blocking(move || {
        let nobody = BlockingCaller::connect(AppDaemon, &missing, support::DEADLINE);
        assert_eq!(nobody.err(), Some(CannotConnect::NotRunning));
        let mut caller = BlockingCaller::connect(AppDaemon, &socket, support::DEADLINE)?;
        let revision = caller.call::<Revision>(&(), support::DEADLINE);
        Ok::<_, anyhow::Error>(revision?)
    });
    assert_ne!(asked.await??, 0);
    Ok(())
}

async fn watch(peer: &mut Peer) -> Result<Watching<ResourcesChanged>> {
    let mut watching = peer.watch::<ResourcesChanged>(&()).await?;
    watching.state().await?;
    Ok(watching)
}

/// A panel that shows the usage hears of every reading. When it goes without a word, or
/// stops, the daemon goes back to reading once a minute. To ask for the usage, or to watch
/// something else, is not enough.
#[tokio::test]
async fn the_usage_is_read_often_only_while_somebody_watches_it() -> Result<()> {
    const PAUSE: Duration = Duration::from_secs(7);
    let session = Session::start(true).await?;
    // Somebody who watches something else is there all the time.
    let mut other = session.peer().await?;
    let mut windows = other.watch::<WindowsChanged>(&()).await?;
    windows.state().await?;
    // The start asked for something, and that counts for 15 s.
    sleep(Duration::from_secs(16)).await;
    let mut panel = session.peer().await?;
    let mut watching = watch(&mut panel).await?;
    let first = watching.state().await?;
    assert_eq!(watching.state().await?, first + 1);
    let last = watching.state().await?;
    drop(panel);
    sleep(PAUSE).await;

    // One reading may have been under way, and whoever comes gets a new one at once.
    let mut panel = session.peer().await?;
    let mut watching = watch(&mut panel).await?;
    let next = watching.state().await?;
    assert!(next <= last + 2, "{last}, then {next}");
    let last = watching.state().await?;
    panel.stop(watching).await?;
    sleep(PAUSE).await;
    let next = watch(&mut panel).await?.state().await?;
    assert!(next <= last + 2, "{last}, then {next}");
    Ok(())
}

/// The readings of the real process, with its own clocks, make points of 15 s that meet.
#[tokio::test]
async fn readings_of_two_seconds_become_points_of_fifteen() -> Result<()> {
    let session = Session::start(true).await?;
    let mut app = tokio::process::Command::new(support::tool("sleep")?);
    let app = app.arg("90").kill_on_drop(true).spawn()?;
    let window = json!([{"address": "0x123", "class": "ok", "pid": app.id(), "workspace": {"id": 1, "name": "1"}}]);
    session.compositor.set(&window.to_string());
    let mut panel = session.peer().await?;
    refresh(&mut panel).await?;
    let mut watching = watch(&mut panel).await?;
    for _ in 0..12 {
        watching.state().await?;
    }
    let params = ResourceHistoryParams::of("ok.desktop");
    let points = panel.call::<History>(&params).await?.map_err(no)?.points;
    // Some 22 s touch three pieces, and a coarse one can be before them.
    assert!((1..=5).contains(&points.len()), "{points:?}");
    for two in points.windows(2) {
        let begins = two[1].timestamp_ms - two[1].duration_ms;
        assert_eq!(begins, two[0].timestamp_ms, "{points:?}");
    }
    Ok(())
}
