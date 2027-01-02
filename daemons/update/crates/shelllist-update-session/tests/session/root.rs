//! What a person asks of root, against a root that is played: nothing here can reach the
//! sockets of the computer that runs the tests. The daemon runs as a library call, because
//! only a test names other sockets than root's, and the program takes no such thing.
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context as _, Result};
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Answer, Fingerprint, NotDone, Opening, Refused, Rule, Unknown},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, serve_connection};
use shelllist_update_session::{Config, NotificationService, System, run};
use shelllist_update_store::public::{self, Ledger};
use tokio::{net::UnixListener, sync::oneshot, task::JoinHandle};
use update_api::{
    UpdateActions, UpdateDaemon, UpdatePolicy, actions,
    building::{
        BackgroundBuild, BuildChange, BuildSettings, BuildState, BuildsSaved, Power, StopWarning,
    },
    examples,
    overview::UpdateState,
    params::{Action, BegunBy, PolicyChange},
    policy,
    refusals::{NoWorker, NotSaved, NotStarted, WhyNot},
    session::{Changed, Refresh, RunAction, SetBuilds, SetPackagePolicy},
    software::PackagePolicy,
};

use super::support::{Peer, Place, no, until};

/// What root says to the next question, and what it was asked.
struct Root<A, E> {
    answers: Mutex<Option<Refused<E>>>,
    asked: Mutex<Vec<A>>,
}

impl<A, E: Clone> Root<A, E> {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(None),
            asked: Mutex::new(Vec::new()),
        })
    }
    fn refuses(&self, why: Refused<E>) {
        *self.answers.lock().unwrap() = Some(why);
    }
    fn heard(&self, asked: A) -> Answer<(), E> {
        self.asked.lock().unwrap().push(asked);
        self.answers.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

pub struct Actions(Arc<Root<Action, NotStarted>>);
struct Policy(Arc<Root<Saved, NotSaved>>);

#[derive(Debug, PartialEq)]
enum Saved {
    Policy(PolicyChange),
    Builds(BuildChange),
}

mod begins {
    shelllist_daemon_tokio::serve_tables! {
        service: super::Actions;
        daemon: super::UpdateActions;
        tables: [update_api::actions];
    }
}
mod saves {
    shelllist_daemon_tokio::serve_tables! {
        service: super::Policy;
        daemon: super::UpdatePolicy;
        tables: [update_api::policy];
    }
}

impl actions::Handler for Actions {
    type Caller = Asker;
    async fn begin(&self, action: Action, _: Asker) -> Answer<(), NotStarted> {
        self.0.heard(action)
    }
}
impl policy::Handler for Policy {
    type Caller = Asker;
    async fn set(&self, change: PolicyChange, _: Asker) -> Answer<PackagePolicy, NotSaved> {
        self.0.heard(Saved::Policy(change))?;
        Ok(examples::package_policy())
    }
    async fn set_builds(&self, change: BuildChange, _: Asker) -> Answer<BuildsSaved, NotSaved> {
        self.0.heard(Saved::Builds(change))?;
        Ok(examples::builds_saved())
    }
}

/// A listener that gives each connection to a service of its own, as systemd does for root.
macro_rules! listen {
    ($path:expr, $service:expr) => {{
        let listener = UnixListener::bind($path)?;
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let never = std::future::pending();
                let limits = FrameLimits::default();
                tokio::spawn(serve_connection(stream, Arc::new($service), limits, never));
            }
        })
    }};
}

pub struct Running {
    pub place: Place,
    stop: oneshot::Sender<()>,
    daemon: JoinHandle<Result<()>>,
}

impl Running {
    async fn start(owner: u32) -> Result<Self> {
        Self::start_in(Place::new()?, |system| system.owner = owner).await
    }
    pub async fn start_in(place: Place, more: impl FnOnce(&mut System)) -> Result<Self> {
        let mut system = System {
            actions: place.path("actions.sock"),
            policy: place.path("policy.sock"),
            observations: None,
            owner: me(),
            // Never the one of the computer that runs the tests.
            bus: Some("unix:path=/nonexistent".into()),
        };
        more(&mut system);
        let config = Config {
            runtime_dir: Some(place.path("run")),
            state_dir: place.path("state"),
            rebuild_dir: None,
            worker: place.worker(),
            shelllist: place.path("bin/shelllist"),
            deliveries: None,
            system,
        };
        let (stop, stopped) = oneshot::channel();
        let nobody = NotificationService::new(|_, _, _| Box::pin(async { Ok(()) }));
        let daemon = tokio::spawn(run(config, nobody, async {
            let _ = stopped.await;
        }));
        until("the socket", || place.socket().exists()).await?;
        Ok(Self {
            place,
            stop,
            daemon,
        })
    }
    pub async fn peer(&self) -> Result<Peer> {
        Peer::open(UpdateDaemon, &self.place.socket()).await
    }
    pub async fn end(self) -> Result<()> {
        let _ = self.stop.send(());
        self.daemon.await?
    }
}

pub fn me() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[tokio::test]
async fn what_root_is_asked_and_what_it_refuses_passes_as_it_is() -> Result<()> {
    let running = Running::start(me()).await?;
    let begins = Root::new();
    let served = Arc::clone(&begins);
    listen!(
        running.place.path("actions.sock"),
        Actions(Arc::clone(&served))
    );
    let mut peer = running.peer().await?;
    let every = [
        Action::CheckSystem,
        Action::CheckAiTools,
        Action::CheckApplications,
        Action::CheckPackages,
        Action::Recover,
        RunAction::example(),
        Action::Reboot,
    ];
    for action in &every {
        assert_eq!(peer.call::<RunAction>(action).await?, Ok(BegunBy::Root));
    }
    assert_eq!(*begins.asked.lock().unwrap(), every);
    let (field, rule) = (field_name!("plan"), Rule::Form);
    let refusals = [
        Refused::Said(NotStarted::Running),
        Refused::Said(NotStarted::Blocked(WhyNot::NeedsRecovery)),
        Refused::Said(NotStarted::Changed),
        Refused::Said(NotStarted::NothingToRecover),
        Refused::Said(NotStarted::RebootNotNeeded),
        Refused::Said(NotStarted::NotTaken),
        Refused::Said(NotStarted::NotYours),
        Refused::Said(NotStarted::BatteryLow),
        Refused::Said(NotStarted::NotOnMains {
            power: Power::Battery,
        }),
        Refused::Invalid { field, rule },
        Refused::NotDone(NotDone::Busy),
        Refused::Unknown(Unknown::Unconfirmed),
    ];
    for why in refusals {
        begins.refuses(why.clone());
        assert_eq!(peer.call::<RunAction>(&Action::Recover).await?, Err(why));
    }
    drop(peer);
    running.end().await
}

/// Root is a process of its own, and here it is the one of the daemon. Within one process a
/// writer can get the database that a reader has open, and that is read-only.
async fn root_writes(write: impl Fn() -> Result<()>) -> Result<()> {
    until("the end of the daemon's reading", || write().is_ok()).await
}

/// It is off and a build goes on: root was ended before it had that one stopped. Whoever shows
/// the switch hears both in one answer, and asks again without a press of the person.
#[tokio::test]
async fn a_stop_that_is_still_owed_is_told_in_one_answer_and_asked_for_again() -> Result<()> {
    let running = Running::start(me()).await?;
    let root = Root::new();
    let served = Arc::clone(&root);
    listen!(
        running.place.path("policy.sock"),
        Policy(Arc::clone(&served))
    );
    let mut peer = running.peer().await?;
    let mut watching = peer.watch::<Changed>(&()).await?;
    let ledger = Ledger::of(&running.place.path("state"));
    let builds = |state, since| BackgroundBuild {
        state,
        since,
        ..examples::background_build()
    };
    let on = BuildSettings {
        in_background: true,
        on_battery: false,
    };
    let off = BuildSettings::default();
    root_writes(|| public::choose_builds(&ledger, on)).await?;
    let build = builds(BuildState::Begun, 1);
    root_writes(|| public::keep_background(&ledger, Some(&build))).await?;
    let is = |it: &UpdateState, settings, state| {
        it.builds == Some(settings) && it.background.as_ref().is_some_and(|it| it.state == state)
    };
    let goes_on = |it: &UpdateState| is(it, on, BuildState::Begun);
    watching.until(goes_on).await?;
    root_writes(|| public::choose_builds(&ledger, off)).await?;
    let owed = |it: &UpdateState| is(it, off, BuildState::Begun);
    let told = watching.until(owed).await?;
    let asked = peer.call::<Refresh>(&()).await?.map_err(no)?;
    assert_eq!(
        (asked.builds, asked.background),
        (told.builds, told.background)
    );

    let again = BuildChange {
        settings: off,
        warning: StopWarning::Accepted,
    };
    let saved = peer.call::<SetBuilds>(&again).await?;
    assert_eq!(saved, Ok(examples::builds_saved()));
    assert_eq!(*root.asked.lock().unwrap(), [Saved::Builds(again)]);
    let build = builds(BuildState::Stopped, 2);
    root_writes(|| public::keep_background(&ledger, Some(&build))).await?;
    watching
        .until(|it| is(it, off, BuildState::Stopped))
        .await?;
    peer.stop(watching).await?;
    drop(peer);
    running.end().await
}

#[tokio::test]
async fn what_a_person_decides_is_saved_by_root_and_refused_in_its_words() -> Result<()> {
    let running = Running::start(me()).await?;
    let saves = Root::new();
    let served = Arc::clone(&saves);
    listen!(
        running.place.path("policy.sock"),
        Policy(Arc::clone(&served))
    );
    let mut peer = running.peer().await?;
    let change = SetPackagePolicy::example();
    let saved = peer.call::<SetPackagePolicy>(&change).await?;
    assert_eq!(saved, Ok(examples::package_policy()));
    let builds = SetBuilds::example();
    let saved = peer.call::<SetBuilds>(&builds).await?;
    assert_eq!(saved, Ok(examples::builds_saved()));
    let asked = [Saved::Policy(change.clone()), Saved::Builds(builds)];
    assert_eq!(*saves.asked.lock().unwrap(), asked);
    for why in [
        NotSaved::Deploying,
        NotSaved::Busy,
        NotSaved::Changed,
        NotSaved::NotConfigured,
        NotSaved::SourceNotAllowed,
        NotSaved::NoSuchRelease,
        NotSaved::NothingInstalled,
        NotSaved::BuildRuns,
        NotSaved::NotStopped,
        NotSaved::NotYours,
    ] {
        saves.refuses(Refused::Said(why));
        let refused = peer.call::<SetPackagePolicy>(&change).await?;
        assert_eq!(refused, Err(Refused::Said(why)));
        let refused = peer.call::<SetBuilds>(&builds).await?;
        assert_eq!(refused, Err(Refused::Said(why)));
    }
    drop(peer);
    running.end().await
}

/// Whoever closes, hangs or is from another build has said nothing that could be believed.
#[tokio::test]
async fn nobody_says_that_root_has_done_something_when_it_has_not_said_so() -> Result<()> {
    let running = Running::start(me()).await?;
    let mut peer = running.peer().await?;
    let action = Action::CheckSystem;
    let nobody = |why| Err(Refused::Said(NotStarted::Worker(why)));
    let refused = peer.call::<RunAction>(&action).await?;
    assert_eq!(refused, nobody(NoWorker::NotReached));
    let change = SetPackagePolicy::example();
    let refused = peer.call::<SetPackagePolicy>(&change).await?;
    let none = Refused::Said(NotSaved::Worker(NoWorker::NotReached));
    assert_eq!(refused, Err(none));

    let path = running.place.path("actions.sock");
    let other = player(&path, Play::OtherBuild)?;
    let refused = peer.call::<RunAction>(&action).await?;
    assert_eq!(refused, nobody(NoWorker::OtherBuild));
    other.abort();
    std::fs::remove_file(&path)?;
    // It took the question and went: it may have begun.
    let gone = player(&path, Play::LeavesAfterTheQuestion)?;
    let refused = peer.call::<RunAction>(&action).await?;
    assert_eq!(refused, Err(Refused::Unknown(Unknown::Unconfirmed)));
    gone.abort();
    std::fs::remove_file(&path)?;
    let hanging = player(&path, Play::HangsAfterTheQuestion)?;
    let refused = peer.call::<RunAction>(&action).await?;
    assert_eq!(refused, Err(Refused::Unknown(Unknown::Late)));
    hanging.abort();
    drop(peer);
    running.end().await
}

#[derive(Clone, Copy, PartialEq)]
enum Play {
    OtherBuild,
    LeavesAfterTheQuestion,
    HangsAfterTheQuestion,
}

fn player(path: &Path, play: Play) -> Result<JoinHandle<Result<()>>> {
    use shelllist_daemon_core::api::Daemon as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = UnixListener::bind(path)?;
    Ok(tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let mut opening = [0; shelllist_daemon_core::socket::OPENING_BYTES];
        stream.read_exact(&mut opening).await?;
        if play == Play::OtherBuild {
            let fingerprint = Fingerprint::from_bytes([0; 32]);
            let theirs = Opening {
                fingerprint,
                ..UpdateActions::OPENING
            };
            stream.write_all(&theirs.encode()).await?;
            return Ok(());
        }
        stream.write_all(&UpdateActions::OPENING.encode()).await?;
        let mut question = [0; 15];
        stream.read_exact(&mut question).await?;
        if play == Play::HangsAfterTheQuestion {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        Ok(())
    }))
}

/// Somebody else who listens at the address of root is not asked for anything.
#[tokio::test]
async fn whoever_is_not_root_gets_no_question() -> Result<()> {
    let running = Running::start(me().wrapping_add(1)).await?;
    let begins = Root::new();
    let served = Arc::clone(&begins);
    listen!(
        running.place.path("actions.sock"),
        Actions(Arc::clone(&served))
    );
    let mut peer = running.peer().await?;
    let refused = peer.call::<RunAction>(&Action::Reboot).await?;
    let nobody = NotStarted::Worker(NoWorker::NotReached);
    assert_eq!(refused, Err(Refused::Said(nobody)));
    assert!(begins.asked.lock().unwrap().is_empty());
    drop(peer);
    running.end().await.context("end")
}
