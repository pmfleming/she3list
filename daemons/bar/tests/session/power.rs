//! `power-daemon` as a process of its own: every method and every stream over its socket, the
//! refusals, and what becomes of a change when somebody goes away. The system services, the
//! battery and all folders are made up.
#[path = "power/services.rs"]
mod services;

use std::{path::Path, process::Stdio, sync::atomic::Ordering};

use anyhow::{Context as _, Result, ensure};
use bar_api::power::{
    MOST_TEXT, Method, PowerDaemon, Snapshot,
    battery::{self, *},
    operations::{self, *},
    profile::{self, *},
    sleep::{self, *},
};
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Answer, Body, Ended, Never, NotDone, Refused, Rule, Unknown},
};

use crate::support::{self, Session, falls_behind, no, peer::PATIENCE, terminate, within};
use tokio::{process::Child, time::timeout};

type Peer = support::peer::Peer<PowerDaemon>;

const DAEMON: &str = env!("CARGO_BIN_EXE_power-daemon");

fn start(session: &Session) -> Result<Child> {
    session.start(Path::new(DAEMON))
}

/// The battery and the profile are read, which the daemon does after its socket is there.
async fn ready(session: &Session) -> Result<Peer> {
    let mut peer = session.peer(PowerDaemon).await?;
    let mut states = peer.watch::<BatteryChanged>(&()).await?;
    states.until(|it| it.available).await?;
    let mut states = peer.watch::<PowerProfileChanged>(&()).await?;
    states.until(|it| it.available).await?;
    Ok(peer)
}

const LIMIT: ThresholdRequest = ThresholdRequest {
    battery_id: String::new(),
    start_percent: 60,
    end_percent: 70,
};

fn limit() -> ThresholdRequest {
    ThresholdRequest {
        battery_id: "BAT0".into(),
        ..LIMIT
    }
}

fn protect() -> ProtectionRequest {
    ProtectionRequest {
        battery_id: Some("BAT0".into()),
        enabled: true,
        start_percent: Some(60),
        end_percent: Some(70),
    }
}

fn that() -> BatteryRequest {
    BatteryRequest { battery_id: None }
}

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ty, $params:expr) => {{
            served.push(<$method>::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    let all = ask!(Snapshot, ()).map_err(no)?;
    assert_eq!((all.battery.percentage, all.battery.plugged), (50, true));
    assert_eq!(all.power_profile.profile, "balanced");

    let history = ask!(BatteryHistory, Window::Week).map_err(no)?;
    assert_eq!(history.window, Window::Week);
    let changed = ask!(SetProtection, protect()).map_err(no)?;
    let written = changed.operation.context("nothing was written")?;
    assert_eq!((written.start_percent, written.end_percent), (60, 70));
    assert!(written.verified && changed.battery.protection.enabled);
    let other = ThresholdRequest {
        start_percent: 65,
        ..limit()
    };
    let changed = ask!(SetThresholds, other).map_err(no)?;
    assert_eq!(changed.battery.protection.start_percent, Some(65));
    let inhibited = InhibitionRequest {
        battery_id: None,
        enabled: true,
    };
    let changed = ask!(SetChargingInhibited, inhibited.clone()).map_err(no)?;
    let behaviour = changed.battery.protection.charge_behaviour.clone();
    assert_eq!(behaviour.as_deref(), Some("inhibit-charge"));
    let again = InhibitionRequest {
        enabled: false,
        ..inhibited
    };
    peer.call::<SetChargingInhibited>(&again)
        .await?
        .map_err(no)?;
    let changed = ask!(StartCalibration, that()).map_err(no)?;
    assert_eq!(changed.battery.operation.kind, "calibration");
    ask!(CancelCalibration, that()).map_err(no)?;
    let alerts = AlertPolicyRequest {
        warning_percent: Some(30),
        ..Default::default()
    };
    let changed = ask!(SetAlertPolicy, alerts).map_err(no)?;
    assert_eq!(changed.battery.policy.warning_percent, 30);

    let change = Change::SetThresholds(limit());
    let begun = ask!(operations::Start, change).map_err(no)?;
    let which = LookupOperation {
        operation_id: begun.id.clone(),
    };
    let mut going = peer.watch::<Going>(&begun.id).await?;
    let over = going.until(Operation::is_over).await?;
    assert!(matches!(over.outcome, Some(Ok(_))), "{over:?}");
    let status = ask!(operations::Status, which).map_err(no)?;
    assert_eq!(status, over);
    let cancelled = ask!(operations::Cancel, which).map_err(no)?;
    assert_eq!(cancelled, over, "it was over already");
    let changed = ask!(ChargeOnce, that()).map_err(no)?;
    let written = changed.operation.context("nothing was written")?;
    assert_eq!((written.start_percent, written.end_percent), (0, 100));

    let performance = ProfileRequest {
        profile: "performance".into(),
    };
    let profile = ask!(SetProfile, performance).map_err(no)?;
    assert_eq!(profile.profile, "performance");
    ask!(ResumeAutomatic, ()).map_err(no)?;
    let profile = ask!(SetBatteryAware, EnabledRequest { enabled: true }).map_err(no)?;
    assert_eq!(profile.battery_aware, Some(true));
    let action = ProfileActionRequest {
        action: "trickle_charge".into(),
        enabled: true,
    };
    ask!(SetActionEnabled, action).map_err(no)?;

    ask!(Lock, ()).map_err(no)?;
    assert_eq!(desktop.locks.load(Ordering::SeqCst), 1);
    let refused = ask!(Hibernate, ());
    assert_eq!(refused, Err(Refused::Said(NotBegun::NotSupported)));
    let awake = ask!(SetKeepAwake, KeepAwakeRequest { enabled: true }).map_err(no)?;
    assert!(awake.power_sleep.keep_awake && desktop.is_kept_awake());
    let refused = ask!(SetPolicy, SleepPolicy::default());
    assert_eq!(refused, Err(Refused::Said(PolicyNotSet::NotManaged)));
    let idle = IdleRequest {
        sleep_minutes: 15,
        generation: "1-1".into(),
        episode: 1,
    };
    let refused = ask!(Idle, idle);
    assert!(refused.is_err(), "{refused:?}");
    let refused = ask!(CancelCritical, ());
    assert_eq!(refused, Err(Refused::Said(NotCancelled::NotPending)));
    let off = CriticalPolicy::default();
    let policy = ask!(SetCriticalPolicy, off).map_err(no)?;
    assert!(!policy.policy.critical_battery.enabled);
    // Last, because whoever sleeps does nothing else.
    let off = KeepAwakeRequest { enabled: false };
    let asleep = peer.call::<SetKeepAwake>(&off).await?.map_err(no)?;
    assert!(!asleep.power_sleep.keep_awake && !desktop.is_kept_awake());
    let accepted = ask!(Suspend, ()).map_err(no)?;
    assert_eq!(accepted.operation, Some(Action::Suspend));
    assert_eq!(accepted.power_sleep.operation.action, "suspend");
    assert_eq!(desktop.sleeps.load(Ordering::SeqCst), 1);

    let tables = [
        Method::ALL.iter().map(|it| it.name()).collect::<Vec<_>>(),
        battery::Method::ALL.iter().map(|it| it.name()).collect(),
        operations::Method::ALL.iter().map(|it| it.name()).collect(),
        profile::Method::ALL.iter().map(|it| it.name()).collect(),
        sleep::Method::ALL.iter().map(|it| it.name()).collect(),
    ];
    let mut declared = tables.concat();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);

    peer.watch::<BatteryChanged>(&()).await?.state().await?;
    peer.watch::<PowerProfileChanged>(&())
        .await?
        .state()
        .await?;
    let mut states = peer.watch::<PowerSleepChanged>(&()).await?;
    let state = states.state().await?;
    assert_eq!(state.operation.action, "suspend");
    peer.watch::<SleepPolicyChanged>(&()).await?.state().await?;
    let streams = battery::Stream::ALL.len()
        + operations::Stream::ALL.len()
        + profile::Stream::ALL.len()
        + sleep::Stream::ALL.len();
    assert_eq!(streams, 5);
    drop(peer);
    terminate(&mut daemon).await
}

/// While it keeps the computer awake nobody can let it sleep, and it does not go on with that
/// when it is gone itself.
#[tokio::test]
async fn a_computer_that_is_kept_awake_does_not_sleep() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let on = KeepAwakeRequest { enabled: true };
    let awake = peer.call::<SetKeepAwake>(&on).await?.map_err(no)?;
    let [inhibitor] = &awake.power_sleep.inhibitors[..] else {
        anyhow::bail!("{:?}", awake.power_sleep.inhibitors);
    };
    assert_eq!(Some(inhibitor.pid), daemon.id());
    assert_eq!(inhibitor.mode, "block");
    let mut panel = session.peer(PowerDaemon).await?;
    let mut states = panel.watch::<PowerSleepChanged>(&()).await?;
    states.until(|it| it.keep_awake).await?;
    let refused = panel.call::<Suspend>(&()).await?;
    assert_eq!(refused, Err(Refused::Said(NotBegun::KeptAwake)));
    assert_eq!(desktop.locks.load(Ordering::SeqCst), 0);
    assert_eq!(desktop.sleeps.load(Ordering::SeqCst), 0);
    drop((peer, panel));
    terminate(&mut daemon).await?;
    assert!(!desktop.is_kept_awake(), "nobody is there who wants that");
    Ok(())
}

/// A change belongs to the connection that began it. Nobody else can look at it or cancel it,
/// and it is cancelled when its connection ends.
#[tokio::test]
async fn a_change_belongs_to_its_connection_and_ends_with_it() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut owner = ready(&session).await?;
    let mut other = session.peer(PowerDaemon).await?;
    desktop.hold.store(true, Ordering::SeqCst);
    let change = Change::SetProtection(protect());
    let begun = owner.call::<Start>(&change).await?.map_err(no)?;
    let writes = async || Ok((desktop.writes.load(Ordering::SeqCst) == 1).then_some(()));
    within(writes).await?;

    let which = LookupOperation {
        operation_id: begun.id.clone(),
    };
    let unknown = Refused::Said(NoOperation::NotKnown);
    assert_eq!(other.call::<Status>(&which).await?, Err(unknown.clone()));
    assert_eq!(other.call::<Cancel>(&which).await?, Err(unknown.clone()));
    let mut going = other.watch::<Going>(&begun.id).await?;
    assert_eq!(going.end().await?, Ended::Refused(unknown.clone()));
    let seen = owner.call::<Status>(&which).await?.map_err(no)?;
    assert!(!seen.is_over() && !seen.cancellation_requested);

    // The helper still has it, and nobody can say what it did: that is written down.
    drop(owner);
    let state = session.root.path().join("state/bar-daemon");
    let state = state.join("battery-state.json");
    let uncertain = async || {
        let state = std::fs::read_to_string(&state).unwrap_or_default();
        Ok(state.contains("BAT0").then_some(()))
    };
    within(uncertain).await?;
    assert_eq!(other.call::<Status>(&which).await?, Err(unknown));
    desktop.hold.store(false, Ordering::SeqCst);
    desktop.released.notify_waiters();
    let next = within(async || Ok(other.call::<Start>(&change).await?.ok())).await?;
    let mut going = other.watch::<Going>(&next.id).await?;
    let over = going.until(Operation::is_over).await?;
    assert!(matches!(over.outcome, Some(Ok(_))), "{over:?}");
    drop(other);
    terminate(&mut daemon).await
}

/// Every step of the battery is told, and still not to one who has stopped reading.
#[tokio::test]
async fn whoever_falls_behind_hears_what_it_missed_and_then_the_whole_state() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    *desktop.inhibitors.lock().unwrap() = (0..40).map(talkative).collect();
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<PowerSleepChanged>(&()).await?;
    states.until(|it| it.inhibitors.len() == 40).await?;
    falls_behind::<_, Snapshot, BatteryChanged, _>(&session, PowerDaemon, async |number| {
        let alerts = AlertPolicyRequest {
            notify_when_full: Some(number % 2 == 1),
            ..Default::default()
        };
        peer.call::<SetAlertPolicy>(&alerts).await?.map_err(no)?;
        Ok(())
    })
    .await?;
    drop(peer);
    terminate(&mut daemon).await
}

/// What one program says that keeps the computer awake, and says a lot about it.
fn talkative(process: u32) -> services::Inhibitor {
    let long = "é".repeat(260);
    ("idle".into(), long.clone(), long.clone(), long, 1, process)
}

/// More programs than it tells of want the computer to stay awake.
#[tokio::test]
async fn the_largest_answer_arrives() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    *desktop.inhibitors.lock().unwrap() = (0..MOST_INHIBITORS + 9).map(talkative).collect();
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<PowerSleepChanged>(&()).await?;
    let told = states.until(|it| it.available).await?;
    let answer = peer.call::<Snapshot>(&()).await?;
    assert!(Snapshot::write_answer(&answer)?.length() > 12 * 1024 * 1024);
    let all = answer.map_err(no)?.power_sleep.state.inhibitors;
    assert_eq!(all, told.inhibitors);
    assert_eq!(all.len(), MOST_INHIBITORS as usize);
    assert_eq!(all[9].why, "é".repeat(MOST_TEXT as usize / 2));
    drop(peer);
    terminate(&mut daemon).await
}

/// Every watch begins with the whole state, and what changes follows, with the next number.
#[tokio::test]
async fn a_watch_begins_with_the_state_and_hears_what_changes() -> Result<()> {
    let session = Session::new().await?;
    services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut panel = session.peer(PowerDaemon).await?;
    let mut batteries = panel.watch::<BatteryChanged>(&()).await?;
    let snapshot = peer.call::<Snapshot>(&()).await?.map_err(no)?.battery;
    let revision = snapshot.publication.revision;
    let first = batteries
        .until(|it| it.publication.revision == revision)
        .await?;
    assert_eq!(snapshot, first);

    let changed = peer.call::<SetProtection>(&protect()).await?.map_err(no)?;
    let told = batteries
        .until(|it| it.protection.start_percent == Some(60))
        .await?;
    assert_eq!(told.state, changed.battery);
    assert_eq!(told.publication.epoch, first.publication.epoch);
    assert!(told.publication.revision > first.publication.revision);

    let mut profiles = panel.watch::<PowerProfileChanged>(&()).await?;
    profiles.state().await?;
    let saver = ProfileRequest {
        profile: "power-saver".into(),
    };
    peer.call::<SetProfile>(&saver).await?.map_err(no)?;
    profiles.until(|it| it.profile == "power-saver").await?;
    terminate(&mut daemon).await?;
    assert_eq!(profiles.end().await?, Ended::Closing);
    assert_eq!(batteries.end().await?, Ended::Closing);
    Ok(())
}

/// Each says what is wrong, and none of them has done anything.
#[tokio::test]
async fn a_refusal_says_why_and_nothing_was_done() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;

    let wrong = ThresholdRequest {
        start_percent: 80,
        end_percent: 60,
        ..limit()
    };
    let refused = peer.call::<SetThresholds>(&wrong).await?;
    let other = field_name!("end_percent");
    let rule = Rule::Against { other };
    let field = field_name!("start_percent");
    assert_eq!(refused.err(), Some(Refused::Invalid { field, rule }));
    let nothing = AlertPolicyRequest::default();
    let refused = peer.call::<SetAlertPolicy>(&nothing).await?;
    assert!(
        matches!(
            refused,
            Err(Refused::Invalid {
                rule: Rule::Missing,
                ..
            })
        ),
        "{refused:?}"
    );
    let missing = BatteryRequest {
        battery_id: Some("BAT9".into()),
    };
    let refused = peer.call::<ChargeOnce>(&missing).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::NoBattery)));
    let refused = peer.call::<CancelCalibration>(&that()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::NotRunning)));
    let unknown = ProfileRequest {
        profile: "quiet".into(),
    };
    let refused = peer.call::<SetProfile>(&unknown).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotSet::NotSupported)));
    let unknown = ProfileActionRequest {
        action: "fly".into(),
        enabled: true,
    };
    let refused = peer.call::<SetActionEnabled>(&unknown).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotSet::NotSupported)));
    assert_eq!(desktop.writes.load(Ordering::SeqCst), 0);

    desktop.denies.store(true, Ordering::SeqCst);
    let refused = peer.call::<SetProtection>(&protect()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::NotAllowed)));
    desktop.denies.store(false, Ordering::SeqCst);

    for (capability, expected) in [
        ("inhibited", NotBegun::Inhibited),
        ("challenge", NotBegun::NotAllowed),
        ("na", NotBegun::NotSupported),
    ] {
        *desktop.capability.lock().unwrap() = capability;
        let refused = peer.call::<Suspend>(&()).await?;
        assert_eq!(refused.err(), Some(Refused::Said(expected)));
    }
    *desktop.capability.lock().unwrap() = "yes";
    desktop.preparing.store(true, Ordering::SeqCst);
    let refused = peer.call::<Suspend>(&()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotBegun::UnderWay)));
    desktop.preparing.store(false, Ordering::SeqCst);
    assert_eq!(desktop.locks.load(Ordering::SeqCst), 0);
    assert_eq!(desktop.sleeps.load(Ordering::SeqCst), 0);

    // On battery there is nothing to charge it with.
    services::write_power(&session, 40, false)?;
    let alerts = AlertPolicyRequest {
        notify_when_full: Some(false),
        ..Default::default()
    };
    peer.call::<SetAlertPolicy>(&alerts).await?.map_err(no)?;
    let refused = peer.call::<ChargeOnce>(&that()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::NotPlugged)));
    assert_eq!(desktop.writes.load(Ordering::SeqCst), 0);
    terminate(&mut daemon).await
}

/// The daemon is killed while the helper has a change: nobody knows what became of it, so the
/// next daemon neither says that it went well nor does it again, and no name is used twice.
#[tokio::test]
async fn a_crash_loses_the_change_and_repeats_nothing() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let before = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    desktop.hold.store(true, Ordering::SeqCst);
    let change = Change::SetProtection(protect());
    let begun = peer.call::<Start>(&change).await?.map_err(no)?;
    let writes = async || Ok((desktop.writes.load(Ordering::SeqCst) == 1).then_some(()));
    within(writes).await?;
    daemon.kill().await?;
    assert!(peer.call::<Snapshot>(&()).await.is_err());

    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let which = LookupOperation {
        operation_id: begun.id.clone(),
    };
    let unknown = Refused::Said(NoOperation::NotKnown);
    assert_eq!(peer.call::<Status>(&which).await?, Err(unknown.clone()));
    assert_eq!(peer.call::<Cancel>(&which).await?, Err(unknown.clone()));
    let mut going = peer.watch::<Going>(&begun.id).await?;
    assert_eq!(going.end().await?, Ended::Refused(unknown));
    let after = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let (old, new) = (&before.battery.publication, &after.battery.publication);
    assert_ne!(old.epoch, new.epoch);
    desktop.hold.store(false, Ordering::SeqCst);
    desktop.released.notify_waiters();
    let change = Change::SetProtection(protect());
    let next = peer.call::<Start>(&change).await?.map_err(no)?;
    assert_ne!(next.id, begun.id);
    let mut going = peer.watch::<Going>(&next.id).await?;
    going.until(Operation::is_over).await?;
    drop(peer);
    terminate(&mut daemon).await
}

/// To cancel closes the question for the password. Nobody can say any more whether the helper
/// had written, and the daemon that goes away waits until that is written down.
#[tokio::test]
async fn a_cancelled_change_is_unconfirmed_also_when_the_daemon_goes_away() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    desktop.hold.store(true, Ordering::SeqCst);
    let change = Change::SetProtection(protect());
    let mut asked = peer.ask::<Start>(&change).await?;
    let begun = asked.answer().await?.map_err(no)?;
    let mut going = asked.then();
    let writes = async |count| {
        let reached = async || Ok((desktop.writes.load(Ordering::SeqCst) == count).then_some(()));
        within(reached).await
    };
    writes(1).await?;
    let which = LookupOperation {
        operation_id: begun.id.clone(),
    };
    let asked = peer.call::<Cancel>(&which).await?.map_err(no)?;
    assert!(asked.cancellation_requested);
    let over = going.until(Operation::is_over).await?;
    let unconfirmed = Refused::Unknown(Unknown::Unconfirmed);
    assert_eq!(over.outcome, Some(Err(unconfirmed)));
    let uncertain = || {
        let state = session
            .root
            .path()
            .join("state/bar-daemon/battery-state.json");
        let state = std::fs::read_to_string(state).unwrap_or_default();
        state.contains("BAT0")
    };
    assert!(uncertain(), "it was not written down");

    // Again, and this time the daemon goes away.
    desktop.hold.store(false, Ordering::SeqCst);
    desktop.released.notify_waiters();
    peer.call::<SetProtection>(&protect()).await?.map_err(no)?;
    assert!(!uncertain(), "it is known again");
    desktop.hold.store(true, Ordering::SeqCst);
    let count = desktop.writes.load(Ordering::SeqCst) + 1;
    peer.call::<Start>(&change).await?.map_err(no)?;
    writes(count).await?;
    terminate(&mut daemon).await?;
    assert!(uncertain(), "it did not wait");
    assert!(!session.socket::<PowerDaemon>().exists());
    Ok(())
}

/// A second daemon of the same session ends, and the first one notices nothing.
#[tokio::test]
async fn a_second_daemon_ends_before_it_touches_anything() -> Result<()> {
    let session = Session::new().await?;
    services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut second = start(&session)?;
    let status = timeout(PATIENCE, second.wait()).await??;
    assert!(!status.success());
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    terminate(&mut daemon).await
}

/// What the program that watches for idleness calls, when the time has come to sleep.
#[tokio::test]
async fn the_command_for_automatic_sleep_asks_the_daemon() -> Result<()> {
    let session = Session::new().await?;
    services::serve(&session).await?;
    let run = async || -> Result<String> {
        let mut command = session.command(Path::new(env!("CARGO_BIN_EXE_bar-daemon")));
        command.args(["idle-sleep", "--sleep-minutes", "15"]);
        command.args(["--generation", "1-1", "--episode", "1"]);
        let output = timeout(PATIENCE, command.stdout(Stdio::null()).output()).await??;
        ensure!(!output.status.success(), "it cannot sleep here");
        Ok(String::from_utf8(output.stderr)?)
    };
    let nobody = run().await?;
    assert!(
        nobody.contains("automatic sleep failed") || nobody.contains("not running"),
        "{nobody}"
    );
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let refused = run().await?;
    assert!(refused.contains("automatic sleep failed"), "{refused}");
    let mut states = peer.watch::<SleepPolicyChanged>(&()).await?;
    let state = states.until(|it| it.last_error.is_some()).await?;
    assert!(
        state
            .last_error
            .as_deref()
            .unwrap()
            .contains("Home Manager")
    );
    terminate(&mut daemon).await
}

/// What no typed caller sends is refused, and one that does not read any more harms only itself.
#[tokio::test]
async fn nonsense_is_refused_and_a_caller_that_hangs_harms_nobody() -> Result<()> {
    let session = Session::new().await?;
    let desktop = services::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let most = Start::MOST_PARAMS;
    let mut named = that();
    named.battery_id = Some("x".repeat(most as usize));
    let too_large = Body::write(&Change::ChargeOnce(named), u32::MAX)?;
    for (method, body, expected) in [
        (Start::NUMBER, too_large, NotDone::TooLarge { most }),
        (u16::MAX, Body::write(&(), 0)?, NotDone::NotServed),
        (
            Start::NUMBER,
            Body::write(&[0xff_u8; 3], 3)?,
            NotDone::Unreadable,
        ),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }
    let ended: Ended<Never> = peer
        .watch_raw(u16::MAX, Body::write(&(), 0)?)
        .await?
        .read()?;
    let not_served = Ended::Refused(Refused::NotDone(NotDone::NotServed));
    assert_eq!(ended, not_served);

    let mut hanging = session.peer(PowerDaemon).await?;
    let mut states = hanging.watch::<BatteryChanged>(&()).await?;
    states.state().await?;
    hanging.hang();
    for _ in 0..200 {
        hanging.ask::<Snapshot>(&()).await?;
    }
    let states = peer.watch::<PowerSleepChanged>(&()).await?;
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    peer.stop(states).await?;
    assert_eq!(desktop.writes.load(Ordering::SeqCst), 0);
    drop(peer);
    terminate(&mut daemon).await
}
