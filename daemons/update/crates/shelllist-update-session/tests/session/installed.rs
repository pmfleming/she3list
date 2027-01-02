//! The time between an installation and the restart: the programs of root are the new ones by
//! then, and the session is the one from before. Root is played, and the session manager too.
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Result;
use shelllist_daemon_core::{
    api::{Call as _, Daemon},
    socket::{Fingerprint, Opening, Refused},
};
use shelllist_daemon_tokio::frames::FrameLimits;
use shelllist_update_store::public;
use tokio::{io::AsyncWriteExt as _, net::UnixListener};
use update_api::{
    UpdateActions, UpdateObservations, UpdatePolicy,
    overview::{Reported, UpdateState},
    params::{Action, BegunBy, HistoryParams, LogParams},
    refusals::{NoLog, NoWorker, NotSaved, NotStarted, WhyNot},
    runs::{JobState, Phase},
    session::{Changed, History, Log, Overview, Refresh, RunAction, SetBuilds, SetPackagePolicy},
};

use super::{
    root::Running,
    support::{PATIENCE, Peer, Place, no, private_bus},
};

/// Root's three sockets. The reader of the observations is the real one until the day of the
/// installation, and after that all three are from another build.
struct Root(Arc<AtomicBool>);

impl Root {
    fn listen(place: &Place, installed: bool) -> Result<Self> {
        let installed = Arc::new(AtomicBool::new(installed));
        another(&place.path("actions.sock"), UpdateActions, None)?;
        another(&place.path("policy.sock"), UpdatePolicy, None)?;
        let reads = Some((place.path("state"), Arc::clone(&installed)));
        another(&place.path("observations.sock"), UpdateObservations, reads)?;
        Ok(Self(installed))
    }
    fn install(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Says to each who comes that it is from another build, or serves what is in the folder until
/// then.
fn another<D: Daemon>(
    socket: &Path,
    _: D,
    before: Option<(std::path::PathBuf, Arc<AtomicBool>)>,
) -> Result<()> {
    let listener = UnixListener::bind(socket)?;
    let theirs = Opening {
        fingerprint: Fingerprint::from_bytes([0; 32]),
        ..D::OPENING
    };
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            if let Some((directory, installed)) = &before
                && !installed.load(Ordering::SeqCst)
            {
                let directory = directory.clone();
                tokio::spawn(async move {
                    let (limits, never) = (FrameLimits::default(), std::future::pending());
                    public::serve(&directory, stream, limits, never).await
                });
                continue;
            }
            let _ = stream.write_all(&theirs.encode()).await;
        }
    });
    Ok(())
}

/// The session manager: what it was asked, and whether it does it.
#[derive(Clone, Default)]
struct Logind {
    asked: Arc<Mutex<Vec<bool>>>,
    refuses: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn reboot(&self, interactive: bool) -> zbus::fdo::Result<()> {
        self.asked.lock().unwrap().push(interactive);
        if self.refuses.load(Ordering::SeqCst) {
            let why = "Operation inhibited".to_owned();
            return Err(zbus::fdo::Error::AccessDenied(why));
        }
        Ok(())
    }
}

#[tokio::test]
async fn after_an_installation_the_session_manager_restarts_the_computer() -> Result<()> {
    let place = Place::new()?;
    let bus_root = place.path("bus");
    let (_bus, address) = private_bus::start("dbus-daemon", &bus_root, PATIENCE).await?;
    let logind = Logind::default();
    let _played = zbus::connection::Builder::address(address.as_str())
        .name("org.freedesktop.login1")
        .serve_at("/org/freedesktop/login1", logind.clone())
        .build()
        .await?;
    let running = Running::start_in(place, |system| system.bus = Some(address)).await?;
    let mut peer = running.peer().await?;
    let said = |why| Err(Refused::Said(why));

    // Nobody at the socket says nothing about an installation: then the way is not open.
    let refused = peer.call::<RunAction>(&Action::Reboot).await?;
    assert_eq!(refused, said(NotStarted::Worker(NoWorker::NotReached)));
    assert!(logind.asked.lock().unwrap().is_empty());

    Root::listen(&running.place, true)?;
    let begun = peer.call::<RunAction>(&Action::Reboot).await?;
    assert_eq!(begun, Ok(BegunBy::Logind));
    assert_eq!(
        *logind.asked.lock().unwrap(),
        [false],
        "nobody is asked for a password"
    );
    logind.refuses.store(true, Ordering::SeqCst);
    let refused = peer.call::<RunAction>(&Action::Reboot).await?;
    assert_eq!(refused, said(NotStarted::NotTaken));
    // That is for the restart only.
    for action in [Action::CheckSystem, Action::Recover, RunAction::example()] {
        let refused = peer.call::<RunAction>(&action).await?;
        assert_eq!(refused, said(NotStarted::Worker(NoWorker::OtherBuild)));
    }
    assert_eq!(logind.asked.lock().unwrap().len(), 2);
    drop(peer);
    running.end().await
}

/// The session manager does not look at what root looks at, so that is looked at before.
#[tokio::test]
async fn the_session_manager_is_not_asked_where_root_would_refuse_the_restart() -> Result<()> {
    let place = Place::new()?;
    let (_bus, address) = private_bus::start("dbus-daemon", &place.path("bus"), PATIENCE).await?;
    let logind = Logind::default();
    let _played = zbus::connection::Builder::address(address.as_str())
        .name("org.freedesktop.login1")
        .serve_at("/org/freedesktop/login1", logind.clone())
        .build()
        .await?;
    Root::listen(&place, true)?;
    let observations = place.path("observations.sock");
    let running = Running::start_in(place, |system| {
        system.bus = Some(address);
        system.observations = Some(observations);
    })
    .await?;
    let mut peer = running.peer().await?;
    for (orders, why) in [
        ("installing", NotStarted::Running),
        ("cut short", NotStarted::Blocked(WhyNot::NeedsRecovery)),
        (
            "other next boot",
            NotStarted::Blocked(WhyNot::OtherNextBoot),
        ),
        // Nobody can say it: then it is not done either.
        ("end", NotStarted::Worker(NoWorker::Silent)),
    ] {
        running.place.order(orders)?;
        let refused = peer.call::<RunAction>(&Action::Reboot).await?;
        assert_eq!(refused, Err(Refused::Said(why)), "{orders}");
    }
    assert!(logind.asked.lock().unwrap().is_empty());
    drop(peer);
    running.end().await
}

/// What was cut short is more than that the computer waits for its restart.
#[tokio::test]
async fn an_installation_that_was_cut_short_is_not_hidden_behind_the_restart() -> Result<()> {
    let place = Place::new()?;
    place.order("cut short")?;
    Root::listen(&place, true)?;
    let observations = place.path("observations.sock");
    let running = Running::start_in(place, |it| it.observations = Some(observations)).await?;
    let mut peer = running.peer().await?;
    assert!(peer.call::<Refresh>(&()).await?.map_err(no)?.awaits_restart);
    let overview = peer.call::<Overview>(&()).await?.map_err(no)?;
    let Reported::Known(report) = overview.report else {
        anyhow::bail!("{:?}", overview.report);
    };
    assert!(report.system.pending_transaction);
    drop(peer);
    running.end().await
}

/// A daemon beside a root that has written down one run.
async fn beside_root(orders: &str) -> Result<(Running, Root, String)> {
    let place = Place::new()?;
    place.order(orders)?;
    let run = place.run(Phase::Current, 0)?;
    let root = Root::listen(&place, false)?;
    let observations = place.path("observations.sock");
    let running = Running::start_in(place, |it| it.observations = Some(observations)).await?;
    Ok((running, root, run))
}

/// Everything that a person can look at, when it is known that an update was installed.
async fn one_thing_is_said(peer: &mut Peer, run: String) -> Result<()> {
    let state = peer.call::<Refresh>(&()).await?.map_err(no)?;
    only_the_restart(&state);
    let overview = peer.call::<Overview>(&()).await?.map_err(no)?;
    assert_eq!(overview.report, Reported::AwaitsRestart);
    assert_eq!((overview.history_error, overview.issue_total), (None, 0));
    let page = peer.call::<History>(&HistoryParams::default()).await?;
    let page = page.map_err(no)?;
    assert!(page.awaits_restart && page.entries.is_empty());
    assert_eq!(page.error, None);
    let refused = peer.call::<Log>(&LogParams { run_id: run }).await?;
    assert_eq!(refused, Err(Refused::Said(NoLog::AwaitsRestart)));
    Ok(())
}

fn only_the_restart(state: &UpdateState) {
    assert!(state.awaits_restart && state.available, "{state:?}");
    assert!(state.jobs.is_empty() && state.background.is_none());
    assert_eq!(state.builds, None);
    assert_eq!(state.error, None);
}

#[tokio::test]
async fn who_watches_hears_of_an_installation_from_what_root_writes_at_its_end() -> Result<()> {
    let (running, root, _) = beside_root("").await?;
    let mut peer = running.peer().await?;
    let mut watching = peer.watch::<Changed>(&()).await?;
    let fits = |it: &UpdateState| it.jobs.iter().any(|job| job.status == JobState::Completed);
    let before = watching.until(fits).await?;
    assert!(!before.awaits_restart);
    let page = peer.call::<History>(&HistoryParams::default()).await?;
    let page = page.map_err(no)?;
    assert_eq!((page.entries.len(), page.awaits_restart), (1, false));

    root.install();
    let last = running.place.run(Phase::Activated, 0)?;
    let after = watching.until(|it| it.awaits_restart).await?;
    only_the_restart(&after);
    one_thing_is_said(&mut peer, last).await?;
    peer.stop(watching).await?;
    drop(peer);
    running.end().await
}

/// What root has written is the same, and its programs are others: each way to hear of that
/// says it to everybody.
#[tokio::test]
async fn who_watches_hears_of_an_installation_from_what_anybody_asks_of_root() -> Result<()> {
    for asks in ["an action", "the policy", "the builds", "the overview"] {
        let orders = match asks {
            "the overview" => "cannot read root",
            _ => "",
        };
        let (running, root, run) = beside_root(orders).await?;
        let mut peer = running.peer().await?;
        let mut watching = peer.watch::<Changed>(&()).await?;
        let before = watching.until(|it| !it.jobs.is_empty()).await?;
        assert!(!before.awaits_restart);
        root.install();
        let other_build = NoWorker::OtherBuild;
        match asks {
            "an action" => {
                let refused = peer.call::<RunAction>(&Action::CheckSystem).await?;
                let why = NotStarted::Worker(other_build);
                assert_eq!(refused, Err(Refused::Said(why)));
            }
            "the policy" => {
                let refused = peer
                    .call::<SetPackagePolicy>(&SetPackagePolicy::example())
                    .await?;
                let why = NotSaved::Worker(other_build);
                assert_eq!(refused, Err(Refused::Said(why)));
            }
            "the builds" => {
                let refused = peer.call::<SetBuilds>(&SetBuilds::example()).await?;
                let why = NotSaved::Worker(other_build);
                assert_eq!(refused, Err(Refused::Said(why)));
            }
            _ => {
                let overview = peer.call::<Overview>(&()).await?.map_err(no)?;
                assert_eq!(overview.report, Reported::AwaitsRestart);
            }
        }
        let told = watching.until(|it| it.awaits_restart).await?;
        only_the_restart(&told);
        one_thing_is_said(&mut peer, run).await?;
        drop(peer);
        running.end().await?;
    }
    Ok(())
}
