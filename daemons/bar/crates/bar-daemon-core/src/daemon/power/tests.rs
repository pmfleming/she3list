//! Who may have to do with a change of the battery, over a real socket in a folder of the test.
//! What makes the change is made up: no helper, no hardware and no bus of the host.
use std::{os::unix::fs::PermissionsExt as _, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context as _, Result, anyhow, ensure};
use bar_api::power::{
    self as api, Snapshot,
    battery::{
        BatteryChanged, BatteryHistory, BatteryRequest, NotChanged, ProtectionRequest,
        ThresholdRequest, Window,
    },
    examples,
    operations::{
        Cancel, Change, Going, LookupOperation, NoOperation, NotStarted, Operation, Start, Status,
    },
};
use shelllist_daemon_core::{
    api::{Call as _, Daemon as _, Watch as _},
    socket::{Answer, Body, Ended, Event, NotDone, Refused, Unknown},
};
use shelllist_daemon_tokio::frames::{FrameLimits, FrameListener};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinHandle,
    time::timeout,
};

use super::{PowerDaemon, operations::Operations};
use crate::{battery::authorization, model::BatteryState, state::StateStore};

use super::super::peer::{PATIENCE, Watching};

type Peer = super::super::peer::Peer<api::PowerDaemon>;

const NOT_KNOWN: Refused<NoOperation> = Refused::Said(NoOperation::NotKnown);
const ANOTHER_RUNS: Refused<NotStarted> = Refused::Said(NotStarted::AnotherRuns);

/// What the made-up work has come to, and when it may end.
#[derive(Clone)]
struct Steps {
    begun: Arc<Semaphore>,
    cancelled: Arc<Semaphore>,
    may_end: Arc<Semaphore>,
}

async fn reached(step: &Semaphore) -> Result<()> {
    let permit = timeout(PATIENCE, step.acquire()).await;
    permit.context("it did not come to that")??.forget();
    Ok(())
}

/// One of them succeeds, one breaks off, and the others do not know what they did. All but the
/// one that breaks off wait until they may end, also when they are cancelled.
async fn change(change: Change, steps: Steps) -> Answer<api::battery::Changed, NotChanged> {
    steps.begun.add_permits(1);
    assert!(
        !matches!(change, Change::ChargeOnce(_)),
        "a change that breaks off"
    );
    let mut cancellation = authorization::cancellation().unwrap();
    tokio::select! {
        () = authorization::cancelled(&mut cancellation) => {
            steps.cancelled.add_permits(1);
            steps.may_end.acquire().await.unwrap().forget();
        }
        permit = steps.may_end.acquire() => permit.unwrap().forget(),
    }
    match change {
        Change::SetThresholds(_) => Ok(examples::changed()),
        _ => Err(Refused::Unknown(Unknown::Unconfirmed)),
    }
}

struct Bench {
    folder: tempfile::TempDir,
    state: StateStore,
    steps: Steps,
    daemon: Arc<PowerDaemon>,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<()>>,
}

impl Bench {
    async fn start(limits: FrameLimits) -> Result<Self> {
        let private = std::fs::Permissions::from_mode(0o700);
        let folder = tempfile::Builder::new().permissions(private).tempdir()?;
        let listener = FrameListener::bind(folder.path(), api::PowerDaemon::SOCKET).await?;
        let steps = Steps {
            begun: Arc::new(Semaphore::new(0)),
            cancelled: Arc::new(Semaphore::new(0)),
            may_end: Arc::new(Semaphore::new(0)),
        };
        let state = StateStore::default();
        let mut daemon = PowerDaemon::new(state.clone());
        let made_up = steps.clone();
        daemon.operations = Operations::new(daemon.work.clone(), move |it| {
            Box::pin(change(it, made_up.clone()))
        });
        let daemon = Arc::new(daemon);
        let (stop, stopped) = oneshot::channel();
        let serving = tokio::spawn(listener.serve(Arc::clone(&daemon), limits, async {
            let _ = stopped.await;
        }));
        Ok(Self {
            folder,
            state,
            steps,
            daemon,
            stop,
            serving,
        })
    }

    async fn peer(&self) -> Result<Peer> {
        let socket = format!("{}.sock", api::PowerDaemon::SOCKET);
        let socket: PathBuf = self.folder.path().join(socket);
        Peer::open(api::PowerDaemon, &socket).await
    }

    async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.serving.await??;
        timeout(PATIENCE, self.daemon.end()).await?;
        Ok(())
    }
}

fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow!("refused: {refused:?}")
}

fn protect() -> Change {
    Change::SetProtection(ProtectionRequest {
        battery_id: Some("BAT0".into()),
        enabled: true,
        start_percent: None,
        end_percent: None,
    })
}

fn limit() -> Change {
    Change::SetThresholds(ThresholdRequest {
        battery_id: "BAT0".into(),
        start_percent: 60,
        end_percent: 80,
    })
}

async fn begin(peer: &mut Peer, change: Change) -> Result<(Operation, Watching<Going>)> {
    let mut asked = peer.ask::<Start>(&change).await?;
    let begun = asked.answer().await?.map_err(no)?;
    ensure!(
        !begun.is_over() && !begun.cancellation_requested,
        "{begun:?}"
    );
    Ok((begun, asked.then()))
}

fn named(operation: &Operation) -> LookupOperation {
    LookupOperation {
        operation_id: operation.id.clone(),
    }
}

/// Until the daemon has forgotten what ended with its connection, and something may begin.
async fn begin_when_free(peer: &mut Peer, change: Change) -> Result<(Operation, Watching<Going>)> {
    let wait = async {
        loop {
            let mut asked = peer.ask::<Start>(&change).await?;
            match asked.answer().await? {
                Ok(begun) => return Ok((begun, asked.then())),
                Err(refused) => ensure!(refused == ANOTHER_RUNS, "{refused:?}"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(PATIENCE, wait).await?
}

/// It belongs to its connection. When that ends it is cancelled, and nothing else begins
/// before it is known what became of the battery.
#[tokio::test]
async fn a_change_ends_with_its_connection_and_makes_room_when_it_is_over() -> Result<()> {
    let bench = Bench::start(FrameLimits::default()).await?;
    let mut a = bench.peer().await?;
    let mut b = bench.peer().await?;
    let (first, _) = begin(&mut a, protect()).await?;
    reached(&bench.steps.begun).await?;

    let which = named(&first);
    assert_eq!(b.call::<Status>(&which).await?, Err(NOT_KNOWN));
    assert_eq!(b.call::<Cancel>(&which).await?, Err(NOT_KNOWN));
    let mut foreign = b.watch::<Going>(&first.id).await?;
    assert_eq!(foreign.end().await?, Ended::Refused(NOT_KNOWN));
    assert_eq!(b.call::<Start>(&protect()).await?, Err(ANOTHER_RUNS));
    assert_eq!(a.call::<Start>(&protect()).await?, Err(ANOTHER_RUNS));
    let now = a.call::<Status>(&which).await?.map_err(no)?;
    assert_eq!(now, first, "nobody else has touched it");

    drop(a);
    reached(&bench.steps.cancelled).await?;
    assert_eq!(b.call::<Start>(&protect()).await?, Err(ANOTHER_RUNS));
    b.call::<Snapshot>(&()).await?.map_err(no)?;
    bench.steps.may_end.add_permits(1);
    let (second, _) = begin_when_free(&mut b, protect()).await?;
    assert_ne!(second.id, first.id);
    reached(&bench.steps.begun).await?;
    assert_eq!(bench.steps.begun.available_permits(), 0, "one at a time");
    drop(b);
    reached(&bench.steps.cancelled).await?;
    bench.steps.may_end.add_permits(1);
    bench.stop().await
}

/// To cancel is a wish: the answer says that it goes on, and the end comes later. What became
/// of it stays known to the connection that began it.
#[tokio::test]
async fn a_change_is_followed_to_its_end_and_to_cancel_is_a_wish() -> Result<()> {
    let bench = Bench::start(FrameLimits::default()).await?;
    let mut peer = bench.peer().await?;
    let (begun, mut states) = begin(&mut peer, protect()).await?;
    assert_eq!(states.state().await?, begun);
    let cancelling = peer.call::<Cancel>(&named(&begun)).await?.map_err(no)?;
    assert!(cancelling.cancellation_requested && !cancelling.is_over());
    assert_eq!(states.state().await?, cancelling);
    reached(&bench.steps.cancelled).await?;
    let again = peer.call::<Cancel>(&named(&begun)).await?.map_err(no)?;
    assert_eq!(again, cancelling);
    bench.steps.may_end.add_permits(1);
    let over = states.state().await?;
    let unknown = Refused::Unknown(Unknown::Unconfirmed);
    assert_eq!(over.outcome, Some(Err(unknown)));
    assert_eq!(states.end().await?, Ended::Finished);
    let status = peer.call::<Status>(&named(&begun)).await?;
    assert_eq!(status.map_err(no)?, over);

    // The next one, and nobody cancels it. Not to watch any more does not either.
    let (done, states) = begin(&mut peer, limit()).await?;
    peer.stop(states).await?;
    bench.steps.may_end.add_permits(1);
    let mut later = peer.watch::<Going>(&done.id).await?;
    let over = later.until(Operation::is_over).await?;
    assert!(!over.cancellation_requested);
    assert_eq!(over.outcome, Some(Ok(examples::changed())));
    assert_eq!(later.end().await?, Ended::Finished);
    let status = peer.call::<Status>(&named(&begun)).await?;
    assert!(status.is_ok(), "the one before is not forgotten");

    // One that breaks off says so, and does not stand in the way of the next one.
    let breaking = Change::ChargeOnce(BatteryRequest { battery_id: None });
    let (_, mut states) = begin(&mut peer, breaking).await?;
    let over = states.until(Operation::is_over).await?;
    assert!(
        matches!(
            over.outcome,
            Some(Err(Refused::Unknown(Unknown::Broke { .. })))
        ),
        "{over:?}"
    );
    begin(&mut peer, limit()).await?;
    bench.steps.may_end.add_permits(1);
    bench.stop().await
}

/// What is too large is refused before anything is done, and the connection goes on.
#[tokio::test]
async fn a_change_that_is_too_large_does_nothing() -> Result<()> {
    let bench = Bench::start(FrameLimits::default()).await?;
    let mut peer = bench.peer().await?;
    let most = Start::MOST_PARAMS;
    let of = |length: usize| {
        let battery_id = "x".repeat(length);
        Change::StartCalibration(BatteryRequest {
            battery_id: Some(battery_id),
        })
    };
    // With a long name already, so that the length of its length does not change.
    let long = most as usize / 2;
    let rest = most - Body::write(&of(long), most)?.length();
    let largest = Body::write(&of(long + rest as usize), most)?;
    assert_eq!(largest.length(), most);
    let too_large = Body::write(&of(long + rest as usize + 1), u32::MAX)?;
    let answer = peer.call_raw(Start::NUMBER, too_large).await?;
    let refused = Refused::NotDone(NotDone::TooLarge { most });
    assert_eq!(Start::read_answer(&answer)?, Err(refused));
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let nobody = peer.watch_raw(u16::MAX, Body::write(&(), 0)?).await?;
    let not_served = Ended::Refused(Refused::NotDone(NotDone::NotServed));
    assert_eq!(Going::read_ended(&nobody)?, not_served);
    assert_eq!(bench.steps.begun.available_permits(), 0);
    let answer = peer.call_raw(Start::NUMBER, largest).await?;
    assert!(Start::read_answer(&answer)?.is_ok());
    reached(&bench.steps.begun).await?;
    bench.steps.may_end.add_permits(1);
    bench.stop().await
}

fn with_error(length: usize) -> BatteryState {
    BatteryState {
        error: Some("x".repeat(length)),
        ..Default::default()
    }
}

/// An answer that is too large says so and takes nothing with it: the change goes on and still
/// belongs to its connection.
#[tokio::test]
async fn a_state_that_is_too_large_leaves_the_change_as_it_was() -> Result<()> {
    let bench = Bench::start(FrameLimits::default()).await?;
    let mut peer = bench.peer().await?;
    let (begun, _states) = begin(&mut peer, protect()).await?;
    let most = Snapshot::MOST_ANSWER as usize;
    bench.state.update_battery(with_error(most / 2)).await;
    let half = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let length = half.battery.error.as_deref().map(str::len);
    assert_eq!(length, Some(most / 2));
    bench.state.update_battery(with_error(most)).await;
    let refused = peer.call::<Snapshot>(&()).await?;
    assert_eq!(refused, Err(Refused::Unknown(Unknown::TooLarge)));
    let status = peer.call::<Status>(&named(&begun)).await?;
    assert_eq!(status.map_err(no)?, begun);
    bench.steps.may_end.add_permits(1);
    bench.stop().await
}

/// A caller that does not read is not waited for: its connection ends, and with it its change.
/// The others notice nothing.
#[tokio::test]
async fn a_reader_that_hangs_ends_alone_and_its_change_with_it() -> Result<()> {
    let limits = FrameLimits {
        write: Duration::from_secs(1),
        ..Default::default()
    };
    let bench = Bench::start(limits).await?;
    let mut stalled = bench.peer().await?;
    let mut healthy = bench.peer().await?;
    begin(&mut stalled, protect()).await?;
    let mut watching = stalled.watch::<BatteryChanged>(&()).await?;
    watching.state().await?;
    stalled.hang();
    let mut states = healthy.watch::<BatteryChanged>(&()).await?;
    states.state().await?;
    // More than the kernel keeps for a connection.
    bench.state.update_battery(with_error(3 << 20)).await;
    reached(&bench.steps.cancelled).await?;
    states.state().await?;
    let history = healthy.call::<BatteryHistory>(&Window::Day).await?;
    history.map_err(no)?;
    assert_eq!(healthy.call::<Start>(&protect()).await?, Err(ANOTHER_RUNS));
    bench.steps.may_end.add_permits(1);
    begin_when_free(&mut healthy, protect()).await?;
    drop(stalled);
    bench.steps.may_end.add_permits(1);
    bench.stop().await
}

/// The battery takes more steps than the daemon keeps before the connection looks: whoever
/// listens hears how many it has missed before it hears the others.
#[tokio::test]
async fn steps_that_come_too_fast_are_counted_as_missed() -> Result<()> {
    const STEPS: u8 = 200;
    const KEPT: u64 = 128;
    let limits = FrameLimits {
        unsent_events: STEPS.into(),
        ..Default::default()
    };
    let bench = Bench::start(limits).await?;
    let mut peer = bench.peer().await?;
    let mut states = peer.watch::<BatteryChanged>(&()).await?;
    states.state().await?;
    // Nobody else runs meanwhile.
    tokio::task::unconstrained(async {
        for percentage in 1..=STEPS {
            let state = BatteryState {
                percentage,
                ..Default::default()
            };
            bench.state.update_battery(state).await;
        }
    })
    .await;
    let Ok(Event::Missed(missed)) = states.next().await? else {
        panic!("steps were lost and nobody was told");
    };
    assert!(missed >= u64::from(STEPS) - KEPT, "{missed}");
    states.until(|it| it.percentage == STEPS).await?;
    bench.stop().await
}

/// Who goes away cancels what goes on, and waits until it is over.
#[tokio::test]
async fn the_end_of_the_daemon_waits_for_the_change() -> Result<()> {
    let bench = Bench::start(FrameLimits::default()).await?;
    let mut peer = bench.peer().await?;
    begin(&mut peer, protect()).await?;
    let mut states = peer.watch::<BatteryChanged>(&()).await?;
    states.state().await?;
    let steps = bench.steps.clone();
    let end = tokio::spawn(bench.stop());
    assert_eq!(states.end().await?, Ended::Closing);
    reached(&steps.cancelled).await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!end.is_finished(), "it did not wait");
    steps.may_end.add_permits(1);
    end.await?
}
