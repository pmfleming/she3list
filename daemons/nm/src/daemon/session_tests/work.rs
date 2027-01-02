//! What goes on after its answer: each kind to its end, cancelled, and ended by its connection.
use anyhow::{Context as _, Result, ensure};
use nm_api::{
    NmDaemon,
    events::{
        Attempt, BandStep, ConnectProgress, ConnectStep, HotspotProgress, ScanProgress,
        StatisticsStep, VpnProgress,
    },
    model::{
        ConnectFailureReason, ConnectStatus, DisconnectStatus, HotspotSecurity, HotspotStopStatus,
        WifiBand,
    },
    network::{
        ClaimPortal, CompletePortal, ConnectVpn, Connectivity, Deactivate, DisconnectVpn, Hotspot,
        HotspotStatus, PreparePortal, StartHotspot, Statistics, StopHotspot, VpnList, VpnStatus,
        WatchStatistics,
    },
    operations::{Cancel, Status as OperationStatus},
    params::{
        BandSetParams, ClaimParams, CompleteParams, ConnectTargetParams, DeactivateParams,
        HotspotStartParams, OperationParams, PortalMode, PortalOutcome, PrepareParams,
        QrConnectParams, ScanParams, StatisticsWatchParams, VpnConnectParams, VpnSelectParams,
    },
    refusals::{NoOperation, NoPortal, Problem},
    replies::{OperationKind, PortalChoice, RequestStatus, Started},
    wifi::{ConnectQr, ConnectTarget, Connecting, Disconnect, Networks, Saved, Scan, SetBand},
};
use shelllist_daemon_core::{
    api::{Call, CallTo},
    field_name,
    socket::{Ended, Refused, Rule, Secret},
};

use super::{Peer, Session, give, no, refuse, session, to_open_network, until, with};
use crate::{
    nm::NM_DEST,
    test_support::{
        peer::Watching,
        workflows::{ACTIVE, ACTIVE2, DEVICE, FakeNm, Outcome, PROFILE},
    },
    variant::{owned_value, value_map},
};

const NOT_KNOWN: Refused<NoOperation> = Refused::Said(NoOperation::NotKnown);

pub(super) fn which(id: &str) -> OperationParams {
    OperationParams {
        request_id: id.into(),
    }
}

/// Begins a connect to the open network, and gives its name and how it goes on.
pub(super) async fn begin(
    peer: &mut Peer,
    params: &ConnectTargetParams,
) -> Result<(String, Watching<Connecting>)> {
    let mut asked = peer.ask::<ConnectTarget>(params).await?;
    let begun = asked.answer().await?.map_err(no)?;
    Ok((begun.request_id, asked.then()))
}

/// How a connect ended, and that nothing comes after it.
pub(super) async fn outcome(steps: &mut Watching<Connecting>) -> Result<ConnectProgress> {
    let last = steps.until(|now| now.step.is_over()).await?;
    assert_eq!(steps.end().await?, Ended::Finished);
    Ok(last)
}

pub(super) async fn connect(peer: &mut Peer) -> Result<()> {
    let (_, mut steps) = begin(peer, &to_open_network()).await?;
    let last = outcome(&mut steps).await?;
    let ConnectStep::Connected(result) = last.step else {
        anyhow::bail!("{last:?}");
    };
    assert_eq!(result.status, ConnectStatus::Connected);
    Ok(())
}

fn waits(session: &Session<'_>) -> bool {
    session.state().current == Some(Outcome::AwaitingSecrets)
}

/// The status has the same as the stream, also for who did not listen, and nobody else
/// hears of it.
#[test]
fn a_connect_is_told_to_its_end_and_only_to_who_began_it() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_connect_is_told_to_its_end_and_only_to_who_began_it"
        ),
        with([Outcome::AwaitingSecrets, Outcome::Connected]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let (id, mut steps) = begin(&mut peer, &to_open_network()).await?;
            let first = steps.state().await?;
            ensure!(!first.step.is_over(), "{first:?}");
            assert_eq!(first.target.ssid_bytes, b"Example");
            until("the prompt", || waits(session)).await?;
            let now = give::<OperationStatus>(&mut peer, &which(&id)).await?;
            let RequestStatus::Running {
                kind,
                last: Some(last),
                cancellation_requested: false,
                timed_out: false,
                ..
            } = now
            else {
                anyhow::bail!("{now:?}");
            };
            assert_eq!(kind, OperationKind::Connect);
            ensure!(last.revision >= first.revision);
            // Two connects to one network would take it from each other.
            let refused = refuse::<ConnectTarget>(&mut peer, &to_open_network()).await?;
            assert_eq!(refused, Refused::Said(Problem::AlreadyConnecting));

            let theirs = give::<OperationStatus>(&mut other, &which(&id)).await?;
            assert_eq!(theirs, RequestStatus::Unknown);
            let refused = refuse::<Cancel>(&mut other, &which(&id)).await?;
            assert_eq!(refused, NOT_KNOWN);
            let mut theirs = other.watch::<Connecting>(&id).await?;
            assert_eq!(theirs.end().await?, Ended::Refused(NOT_KNOWN));
            ensure!(session.state().deactivated.is_empty());

            give::<Cancel>(&mut peer, &which(&id)).await?;
            let last = outcome(&mut steps).await?;
            assert_eq!(last.step, ConnectStep::Cancelled { timed_out: false });
            ensure!(!session.state().deactivated.is_empty(), "it was given up");

            let (id, mut steps) = begin(&mut peer, &to_open_network()).await?;
            let last = outcome(&mut steps).await?;
            let now = give::<OperationStatus>(&mut peer, &which(&id)).await?;
            let RequestStatus::Finished { revision, outcome } = now else {
                anyhow::bail!("{now:?}");
            };
            assert_eq!((revision, &*outcome), (last.revision, &last));
            // Whoever listens late hears the same end.
            let mut later = peer.watch::<Connecting>(&id).await?;
            assert_eq!(later.state().await?, last);
            assert_eq!(later.end().await?, Ended::Finished);
            assert_eq!(session.state().activations.len(), 2);
            Ok(())
        },
    )
}

async fn start_hotspot(peer: &mut Peer) -> Result<()> {
    let mut asked = peer
        .ask::<StartHotspot>(&HotspotStartParams::default())
        .await?;
    asked.answer().await?.map_err(no)?;
    let over = |now: &HotspotProgress| matches!(now, HotspotProgress::Started(_));
    asked.then().until(over).await?;
    Ok(())
}

/// It ended by itself in the moment before. That is what the person wanted, so it is no failure.
#[test]
fn what_has_just_ended_is_ended_already() -> Result<()> {
    session(
        concat!(module_path!(), "::what_has_just_ended_is_ended_already"),
        with([Outcome::Connected, Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            session.state().ends_by_itself = true;
            let ended = give::<Disconnect>(&mut peer, &()).await?;
            assert_eq!(ended.status, DisconnectStatus::Noop);
            // This one names what it ends, and has no word for that.
            let named = DeactivateParams {
                path: Some(ACTIVE.into()),
                uuid: None,
            };
            let refused = refuse::<Deactivate>(&mut peer, &named).await?;
            assert_eq!(refused, Refused::Said(Problem::NotFound));

            session.state().ends_by_itself = false;
            give::<Disconnect>(&mut peer, &()).await?;
            start_hotspot(&mut peer).await?;
            session.state().ends_by_itself = true;
            let stopped = give::<StopHotspot>(&mut peer, &()).await?;
            assert_eq!(stopped.status, HotspotStopStatus::Noop);
            assert_eq!(session.state().deleted, 1, "its passphrase goes with it");
            Ok(())
        },
    )
}

/// As long as the profile of a hotspot is there, and its passphrase in it, it is not taken away.
#[test]
fn a_hotspot_whose_profile_stays_is_not_told_as_stopped() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_hotspot_whose_profile_stays_is_not_told_as_stopped"
        ),
        with([Outcome::Connected, Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut wrong = Vec::new();
            for ends_by_itself in [false, true] {
                session.state().ends_by_itself = false;
                start_hotspot(&mut peer).await?;
                {
                    let mut state = session.state();
                    (state.keeps_profiles, state.ends_by_itself) = (true, ends_by_itself);
                }
                let told = peer.call::<StopHotspot>(&()).await?;
                if told != Err(Refused::Said(Problem::NotAllowed)) {
                    wrong.push(format!("ends by itself: {ends_by_itself}: {told:?}"));
                }
                assert_eq!(session.state().deleted, 0);
                let mut state = session.state();
                (state.keeps_profiles, state.current) = (false, None);
            }
            ensure!(wrong.is_empty(), "{wrong:#?}");
            Ok(())
        },
    )
}

/// The hotspot has ended, and what could not be taken away of it is asked for again as often as
/// somebody stops it. After that it is forgotten, and a profile that a person saved by then stays.
#[test]
fn a_profile_that_was_left_is_taken_away_later() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_profile_that_was_left_is_taken_away_later"
        ),
        with([Outcome::Connected, Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut wrong = Vec::new();
            for is_saved in [false, true] {
                start_hotspot(&mut peer).await?;
                (session.state().keeps_profiles, session.state().deleted) = (true, 0);
                for time in ["first", "second", "third"] {
                    let told = peer.call::<StopHotspot>(&()).await?;
                    if told != Err(Refused::Said(Problem::NotAllowed)) {
                        wrong.push(format!("saved: {is_saved}, {time}: {told:?}"));
                    }
                }
                session.state().keeps_profiles = false;
                if is_saved {
                    session.state().persist = None;
                }
                for time in ["taken", "forgotten"] {
                    let told = give::<StopHotspot>(&mut peer, &()).await?.status;
                    let did = (told, session.state().deleted);
                    if did != (HotspotStopStatus::Noop, usize::from(!is_saved)) {
                        wrong.push(format!("saved: {is_saved}, {time}: {did:?}"));
                    }
                }
            }
            ensure!(wrong.is_empty(), "{wrong:#?}");
            Ok(())
        },
    )
}

/// It ends while the daemon reads what it is, and what is read next is not there any more. That
/// is no hotspot, and nothing that the person or the journal has to know.
#[test]
fn a_hotspot_that_ends_while_it_is_read_is_none() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_hotspot_that_ends_while_it_is_read_is_none"
        ),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            start_hotspot(&mut peer).await?;
            let mut wrong = Vec::new();
            for what in ["no profile", "the profile", "not allowed", "the connection"] {
                {
                    let mut state = session.state();
                    state.names_no_profile = what == "no profile";
                    state.profile_is_gone = what == "the profile";
                    state.hides_profiles = what == "not allowed";
                }
                if what == "the connection" {
                    session.fake.forget_connection().await?;
                }
                let status = peer.call::<HotspotStatus>(&()).await?;
                let stopped = peer.call::<StopHotspot>(&()).await?;
                let told = (
                    status.map(|now| now.active),
                    stopped.map(|stopped| stopped.status),
                );
                let refused = Refused::Said(Problem::NotAllowed);
                // To read it was refused, which says nothing of whether it is there.
                let right = if what == "not allowed" {
                    (Err(refused.clone()), Err(refused))
                } else {
                    (Ok(false), Ok(HotspotStopStatus::Noop))
                };
                if told != right {
                    wrong.push(format!("{what}: {told:?}"));
                }
            }
            let log = session.log.0.lock().unwrap().clone();
            let log = String::from_utf8_lossy(&log);
            if log.contains("no such object or method") {
                wrong.push("the journal has a warning".into());
            }
            ensure!(wrong.is_empty(), "{wrong:#?}");
            Ok(())
        },
    )
}

/// A hotspot that a person saved ends and stays saved. What is no hotspot goes on, also when the
/// device was one a moment ago.
#[test]
fn a_profile_that_a_person_saved_is_not_taken_with_the_hotspot() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_profile_that_a_person_saved_is_not_taken_with_the_hotspot"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut wrong = Vec::new();
            for (mode, persist, status, ended) in [
                (Some("ap"), None, HotspotStopStatus::Stopped, 1),
                (Some("infrastructure"), None, HotspotStopStatus::Noop, 0),
                // It is this where a profile does not say.
                (None, None, HotspotStopStatus::Noop, 0),
                // One that is used once.
                (None, Some("volatile"), HotspotStopStatus::Noop, 0),
            ] {
                let mut wireless = value_map([("ssid", b"Example".to_vec().into())])?;
                if let Some(mode) = mode {
                    wireless.insert("mode".into(), owned_value(mode)?);
                }
                {
                    let mut state = session.state();
                    state.settings = [("802-11-wireless".to_owned(), wireless)].into();
                    state.persist = persist.map(str::to_owned);
                    (state.hotspot, state.current) = (true, Some(Outcome::Connected));
                    state.deactivated.clear();
                }
                let told = give::<StopHotspot>(&mut peer, &()).await?;
                let state = session.state();
                let did = (told.status, state.deactivated.len(), state.deleted);
                if did != (status, ended, 0) {
                    wrong.push(format!("{mode:?}, {persist:?}: {did:?}"));
                }
            }
            ensure!(wrong.is_empty(), "{wrong:#?}");
            Ok(())
        },
    )
}

#[test]
fn a_vpn_that_has_just_ended_is_ended_already() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_vpn_that_has_just_ended_is_ended_already"
        ),
        |bus| FakeNm::vpn_on_bus(bus, [Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            let params = VpnConnectParams {
                uuid: Some("test-vpn".into()),
                ..VpnConnectParams::default()
            };
            give::<ConnectVpn>(&mut peer, &params).await?;
            let connected = || session.state().current == Some(Outcome::Connected);
            until("the VPN", connected).await?;
            session.state().ends_by_itself = true;
            let any = VpnSelectParams::default();
            let ended = give::<DisconnectVpn>(&mut peer, &any).await?;
            assert_eq!(ended.status, DisconnectStatus::Noop);
            assert_eq!(ended.uuid.as_deref(), Some("test-vpn"));
            Ok(())
        },
    )
}

/// The Wi-Fi device was not ready in all the time that the scan had.
#[test]
fn a_scan_without_a_ready_device_says_so() -> Result<()> {
    session(
        concat!(module_path!(), "::a_scan_without_a_ready_device_says_so"),
        with([]),
        async |session| {
            session.state().unavailable = true;
            let mut peer = session.peer().await?;
            for strict in [true, false] {
                let params = ScanParams {
                    strict,
                    timeout: Some(1),
                    ..ScanParams::default()
                };
                let mut asked = peer.ask::<Scan>(&params).await?;
                asked.answer().await?.map_err(no)?;
                let mut steps = asked.then();
                let over = |now: &ScanProgress| !matches!(now, ScanProgress::Scanning { .. });
                let why = match steps.until(over).await? {
                    ScanProgress::Failed(why) if strict => why,
                    ScanProgress::Complete {
                        warning: Some(why), ..
                    } if !strict => why,
                    other => anyhow::bail!("{other:?}"),
                };
                assert_eq!(why.why, Refused::Said(Problem::WifiUnavailable));
            }
            Ok(())
        },
    )
}

/// NetworkManager does not scan again at once. The device is ready, so there was not time enough.
#[test]
fn a_scan_that_has_to_wait_too_long_has_timed_out() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_scan_that_has_to_wait_too_long_has_timed_out"
        ),
        with([]),
        async |session| {
            session.state().has_just_scanned = true;
            let mut peer = session.peer().await?;
            let params = ScanParams {
                strict: true,
                timeout: Some(1),
                ..ScanParams::default()
            };
            let mut asked = peer.ask::<Scan>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let over = |now: &ScanProgress| !matches!(now, ScanProgress::Scanning { .. });
            let last = asked.then().until(over).await?;
            let ScanProgress::Failed(why) = last else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(why.why, Refused::Said(Problem::TimedOut));
            Ok(())
        },
    )
}

/// What its connection began ends with that, and is not begun again.
#[test]
fn a_connect_ends_with_its_connection() -> Result<()> {
    session(
        concat!(module_path!(), "::a_connect_ends_with_its_connection"),
        with([Outcome::AwaitingSecrets]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let (_, steps) = begin(&mut peer, &to_open_network()).await?;
            until("the prompt", || waits(session)).await?;
            // To stop listening does not end it.
            peer.stop(steps).await?;
            let refused = refuse::<ConnectTarget>(&mut other, &to_open_network()).await?;
            assert_eq!(refused, Refused::Said(Problem::AlreadyConnecting));
            ensure!(session.state().deactivated.is_empty());
            drop(peer);
            // The one who ends it is the cancellation or the connect itself, which takes the
            // profile it made away. Whichever comes first leaves nothing for the other to find.
            until("the end", || {
                let state = session.state();
                !state.deactivated.is_empty() || state.deleted == 1
            })
            .await?;
            give::<Connectivity>(&mut other, &()).await?;
            assert_eq!(session.state().activations.len(), 1);
            Ok(())
        },
    )
}

/// Nobody cancelled it, so nobody is told that it was cancelled. What became of it only the next
/// NetworkManager knows.
#[test]
fn a_connect_that_loses_networkmanager_was_not_cancelled() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_connect_that_loses_networkmanager_was_not_cancelled"
        ),
        with([Outcome::AwaitingSecrets]),
        async |session| {
            let mut peer = session.peer().await?;
            let (id, mut steps) = begin(&mut peer, &to_open_network()).await?;
            until("the prompt", || waits(session)).await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let last = outcome(&mut steps).await?;
            assert_eq!(last.step, ConnectStep::Lost);
            let now = give::<OperationStatus>(&mut peer, &which(&id)).await?;
            let RequestStatus::Finished { outcome, .. } = now else {
                anyhow::bail!("{now:?}");
            };
            assert_eq!(*outcome, last);
            Ok(())
        },
    )
}

/// The same while a method is asked: what it was about to answer is of a NetworkManager that is
/// not there any more.
#[test]
fn an_answer_of_the_networkmanager_before_is_none() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::an_answer_of_the_networkmanager_before_is_none"
        ),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            session.state().unanswered = Some(0);
            let mut asked = peer.ask::<Saved>(&()).await?;
            until("the call", || session.state().unanswered > Some(0)).await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let next = zbus::Connection::system().await?;
            next.request_name(NM_DEST).await?;
            session.state().unanswered = None;
            let refused = asked.answer().await?.err().context("it is taken")?;
            assert_eq!(refused, Refused::Said(Problem::Cancelled));
            Ok(())
        },
    )
}

/// What began and waits for NetworkManager, and is given up when its connection ends.
async fn ends_with_its_connection<C>(session: &Session<'_>, params: C::Params) -> Result<()>
where
    C: CallTo<NmDaemon> + Call<Result = Started>,
    C::Refused: std::fmt::Debug,
{
    let mut other = session.peer().await?;
    let mut peer = session.peer().await?;
    give::<C>(&mut peer, &params).await?;
    until("the activation", || waits(session)).await?;
    let before = session.state().deactivated.len();
    drop(peer);
    let given_up = || session.state().deactivated.len() > before;
    until("the end", given_up).await?;
    give::<Connectivity>(&mut other, &()).await?;
    Ok(())
}

#[test]
fn a_hotspot_ends_with_its_connection() -> Result<()> {
    session(
        concat!(module_path!(), "::a_hotspot_ends_with_its_connection"),
        with([Outcome::AwaitingSecrets]),
        async |session| {
            let params = HotspotStartParams::default();
            ends_with_its_connection::<StartHotspot>(session, params).await?;
            // Nothing of it is left.
            until("the profile", || session.state().deleted == 1).await?;
            assert_eq!(session.state().activations.len(), 1);
            Ok(())
        },
    )
}

#[test]
fn a_vpn_ends_with_its_connection() -> Result<()> {
    session(
        concat!(module_path!(), "::a_vpn_ends_with_its_connection"),
        |bus| FakeNm::vpn_on_bus(bus, [Outcome::AwaitingSecrets]),
        async |session| {
            let params = VpnConnectParams {
                uuid: Some("test-vpn".into()),
                timeout: Some(300),
                ..VpnConnectParams::default()
            };
            ends_with_its_connection::<ConnectVpn>(session, params).await?;
            // Its profile is a saved one.
            assert_eq!(session.state().deleted, 0);
            assert_eq!(session.state().activations.len(), 1);
            Ok(())
        },
    )
}

#[test]
fn a_change_of_the_band_ends_with_its_connection() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_change_of_the_band_ends_with_its_connection"
        ),
        with([
            Outcome::Connected,
            Outcome::AwaitingSecrets,
            Outcome::Connected,
        ]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            let band = || {
                let state = session.state();
                let wireless = state.settings.get("802-11-wireless")?;
                crate::variant::setting::<&str>(wireless, "band").map(str::to_owned)
            };
            assert_eq!(band(), None);
            let params = BandSetParams {
                path: PROFILE.parse()?,
                band: WifiBand::Ghz5,
            };
            let mut going = session.peer().await?;
            give::<SetBand>(&mut going, &params).await?;
            until("the activation", || waits(session)).await?;
            assert_eq!(band().as_deref(), Some("a"));
            drop(going);
            // The profile is as it was before.
            until("the way back", || band().is_none()).await?;
            Ok(())
        },
    )
}

#[test]
fn the_transfer_of_a_device_ends_with_its_connection() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::the_transfer_of_a_device_ends_with_its_connection"
        ),
        with([]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let every = |interval_ms| StatisticsWatchParams {
                device: Some("test-wifi".into()),
                interval_ms: Some(interval_ms),
            };
            give::<WatchStatistics>(&mut peer, &every(200)).await?;
            until("the rate", || session.state().refresh_rate == 200).await?;
            drop(peer);
            until("the end", || session.state().refresh_rate == 0).await?;
            give::<WatchStatistics>(&mut other, &every(500)).await?;
            until("the next", || session.state().refresh_rate == 500).await?;
            Ok(())
        },
    )
}

#[test]
fn a_connect_says_why_it_failed_and_what_to_ask() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_connect_says_why_it_failed_and_what_to_ask"
        ),
        with([Outcome::DhcpFailed, Outcome::NoSecrets]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut fail = async |params: &ConnectTargetParams| {
                let (_, mut steps) = begin(&mut peer, params).await?;
                match outcome(&mut steps).await?.step {
                    ConnectStep::Failed(failed) => Ok(failed),
                    other => anyhow::bail!("{other:?}"),
                }
            };
            let failed = fail(&to_open_network()).await?;
            assert_eq!(failed.failure.why, Refused::Said(Problem::NoAddress));
            assert_eq!(failed.reason, Some(ConnectFailureReason::DhcpFailed));
            let Attempt::Tried(result) = &failed.attempt else {
                anyhow::bail!("{failed:?}");
            };
            assert_eq!(result.attempts.len(), 1);

            let elsewhere = ConnectTargetParams {
                key: Some("ssid-hex:4e6f74206865726521|security:personal".into()),
                ..ConnectTargetParams::default()
            };
            let failed = fail(&elsewhere).await?;
            assert_eq!(failed.failure.why, Refused::Said(Problem::NotFound));

            let failed = fail(&to_open_network()).await?;
            let unavailable = Refused::Said(Problem::SecretUnavailable);
            assert_eq!(failed.failure.why, unavailable);
            // What failed is not tried again without another secret.
            let refused = refuse::<ConnectTarget>(&mut peer, &to_open_network()).await?;
            assert_eq!(refused, Refused::Said(Problem::SecretRequired));
            assert_eq!(session.state().activations.len(), 2);
            Ok(())
        },
    )
}

#[test]
fn a_connect_by_its_code() -> Result<()> {
    session(
        concat!(module_path!(), "::a_connect_by_its_code"),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            let params = QrConnectParams {
                payload: Secret::new("WIFI:T:nopass;S:Example;;".into()),
                remember: Some(false),
                ifname: None,
            };
            let mut asked = peer.ask::<ConnectQr>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let last = outcome(&mut asked.then()).await?;
            ensure!(matches!(last.step, ConnectStep::Connected(_)), "{last:?}");
            assert_eq!(session.state().persist.as_deref(), Some("volatile"));
            Ok(())
        },
    )
}

#[test]
fn a_scan_warns_fails_is_cancelled_and_ends_with_its_connection() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_scan_warns_fails_is_cancelled_and_ends_with_its_connection"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let brief = ScanParams {
                timeout: Some(1),
                ..ScanParams::default()
            };
            session.state().scans = Some(true);
            let mut asked = peer.ask::<Scan>(&brief).await?;
            asked.answer().await?.map_err(no)?;
            let ended = |now: &ScanProgress| !matches!(now, ScanProgress::Scanning { .. });
            let last = asked.then().until(ended).await?;
            let complete = matches!(last, ScanProgress::Complete { warning: None, .. });
            ensure!(complete, "{last:?}");

            // One that does not end in time, and what is known is good enough.
            session.state().scans = Some(false);
            let mut asked = peer.ask::<Scan>(&brief).await?;
            asked.answer().await?.map_err(no)?;
            let mut steps = asked.then();
            let last = steps.until(ended).await?;
            let ScanProgress::Complete {
                warning: Some(_),
                access_points: 2,
                networks,
                ..
            } = last
            else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(networks.len(), 1);
            assert_eq!(steps.end().await?, Ended::Finished);
            // Unless the caller wants a scan and nothing else.
            let strict = ScanParams {
                strict: true,
                ..brief.clone()
            };
            let mut asked = peer.ask::<Scan>(&strict).await?;
            asked.answer().await?.map_err(no)?;
            let last = asked.then().until(ended).await?;
            ensure!(matches!(last, ScanProgress::Failed(_)), "{last:?}");

            let long = ScanParams {
                timeout: Some(30),
                ..ScanParams::default()
            };
            let mut asked = peer.ask::<Scan>(&long).await?;
            let id = asked.answer().await?.map_err(no)?.request_id;
            let mut steps = asked.then();
            give::<Cancel>(&mut peer, &which(&id)).await?;
            assert_eq!(steps.until(ended).await?, ScanProgress::Cancelled);
            assert_eq!(steps.end().await?, Ended::Finished);
            // It waits for 30 s, unless whoever wanted it goes.
            let mut going = session.peer().await?;
            going.call::<Scan>(&long).await?.map_err(no)?;
            drop(going);
            give::<Networks>(&mut peer, &Default::default()).await?;
            Ok(())
        },
    )
}

#[test]
fn the_transfer_of_a_device_is_told_until_it_is_cancelled() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::the_transfer_of_a_device_is_told_until_it_is_cancelled"
        ),
        with([]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let params = StatisticsWatchParams {
                device: Some("test-wifi".into()),
                interval_ms: Some(200),
            };
            let mut asked = peer.ask::<WatchStatistics>(&params).await?;
            let begun = asked.answer().await?.map_err(no)?;
            assert_eq!((&*begun.device_path, begun.interval_ms), (DEVICE, 200));
            let mut steps = asked.then();
            let sampled = |sample: bool| {
                move |now: &nm_api::events::StatisticsProgress| match &now.step {
                    StatisticsStep::Sampled(one) => one.rx_bytes_per_second.is_some() == sample,
                    _ => false,
                }
            };
            let first = steps.until(sampled(false)).await?;
            let StatisticsStep::Sampled(sample) = first.step else {
                anyhow::bail!("{first:?}");
            };
            assert_eq!(sample.rx_bytes, 4_294_967_296);
            // The second knows how fast it goes.
            steps.until(sampled(true)).await?;
            let mut theirs = other.watch::<Statistics>(&begun.request_id).await?;
            assert_eq!(theirs.end().await?, Ended::Refused(NOT_KNOWN));
            give::<Cancel>(&mut peer, &which(&begun.request_id)).await?;
            let over = |now: &nm_api::events::StatisticsProgress| {
                matches!(now.step, StatisticsStep::Cancelled)
            };
            steps.until(over).await?;
            assert_eq!(steps.end().await?, Ended::Finished);
            Ok(())
        },
    )
}

#[test]
fn a_hotspot_starts_with_its_passphrase_and_only_its_caller_hears_it() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_hotspot_starts_with_its_passphrase_and_only_its_caller_hears_it"
        ),
        with([Outcome::Connected]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let params = HotspotStartParams {
                ssid: Some("sample-hotspot".into()),
                passphrase: Some(Secret::new("synthetic-passphrase".into())),
                security: Some(HotspotSecurity::WpaPsk),
                device: Some(DEVICE.into()),
                ..HotspotStartParams::default()
            };
            let mut asked = peer.ask::<StartHotspot>(&params).await?;
            let id = asked.answer().await?.map_err(no)?.request_id;
            let mut steps = asked.then();
            let over = |now: &_| {
                !matches!(
                    now,
                    HotspotProgress::Preparing | HotspotProgress::Activating
                )
            };
            let last = steps.until(over).await?;
            let HotspotProgress::Started(started) = last else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(started.passphrase.reveal_secret(), "synthetic-passphrase");
            ensure!(!started.generated_passphrase && !started.generated_ssid);
            assert_eq!(steps.end().await?, Ended::Finished);
            let mut theirs = other.watch::<Hotspot>(&id).await?;
            let ended = theirs.end().await?;
            ensure!(
                matches!(ended, Ended::Refused(Refused::Said(_))),
                "{ended:?}"
            );

            let status = give::<HotspotStatus>(&mut other, &()).await?;
            ensure!(status.active, "{status:?}");
            assert_eq!(status.ssid.as_deref(), Some("sample-hotspot"));
            let stopped = give::<StopHotspot>(&mut other, &()).await?;
            assert_eq!(stopped.ssid.as_deref(), Some("sample-hotspot"));
            Ok(())
        },
    )
}

#[test]
fn a_hotspot_that_does_not_start_is_undone() -> Result<()> {
    session(
        concat!(module_path!(), "::a_hotspot_that_does_not_start_is_undone"),
        with([Outcome::DhcpFailed, Outcome::AwaitingSecrets]),
        async |session| {
            let mut peer = session.peer().await?;
            let over = |now: &_| {
                !matches!(
                    now,
                    HotspotProgress::Preparing | HotspotProgress::Activating
                )
            };
            let params = HotspotStartParams::default();
            let mut asked = peer.ask::<StartHotspot>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let last = asked.then().until(over).await?;
            ensure!(matches!(last, HotspotProgress::Failed(_)), "{last:?}");

            let mut asked = peer.ask::<StartHotspot>(&params).await?;
            let id = asked.answer().await?.map_err(no)?.request_id;
            let mut steps = asked.then();
            until("the activation", || waits(session)).await?;
            give::<Cancel>(&mut peer, &which(&id)).await?;
            let last = steps.until(over).await?;
            ensure!(matches!(last, HotspotProgress::Cancelled), "{last:?}");
            ensure!(!session.state().deactivated.is_empty());
            Ok(())
        },
    )
}

#[test]
fn a_vpn_connects_fails_and_is_given_up() -> Result<()> {
    session(
        concat!(module_path!(), "::a_vpn_connects_fails_and_is_given_up"),
        |bus| {
            let script = [
                Outcome::Connected,
                Outcome::DhcpFailed,
                Outcome::AwaitingSecrets,
            ];
            FakeNm::vpn_on_bus(bus, script)
        },
        async |session| {
            let mut peer = session.peer().await?;
            let saved = give::<VpnList>(&mut peer, &()).await?;
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].uuid, "test-vpn");
            let params = VpnConnectParams {
                uuid: Some("test-vpn".into()),
                timeout: Some(5),
                ..VpnConnectParams::default()
            };
            let over = |now: &_| !matches!(now, VpnProgress::Preparing | VpnProgress::Activating);
            let mut asked = peer.ask::<ConnectVpn>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let mut steps = asked.then();
            let last = steps.until(over).await?;
            let VpnProgress::Connected(connected) = last else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(connected.vpn.uuid, "test-vpn");
            assert_eq!(steps.end().await?, Ended::Finished);
            let active = give::<VpnStatus>(&mut peer, &()).await?.active;
            assert_eq!(active.len(), 1);
            let only = VpnSelectParams::default();
            let ended = give::<DisconnectVpn>(&mut peer, &only).await?;
            assert_eq!(ended.uuid.as_deref(), Some("test-vpn"));

            let mut asked = peer.ask::<ConnectVpn>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let last = asked.then().until(over).await?;
            let VpnProgress::Failed(failure) = last else {
                anyhow::bail!("{last:?}");
            };
            ensure!(matches!(failure.why, Refused::Said(_)), "{failure:?}");

            let mut asked = peer.ask::<ConnectVpn>(&params).await?;
            let id = asked.answer().await?.map_err(no)?.request_id;
            let mut steps = asked.then();
            until("the activation", || waits(session)).await?;
            give::<Cancel>(&mut peer, &which(&id)).await?;
            assert_eq!(steps.until(over).await?, VpnProgress::Cancelled);
            Ok(())
        },
    )
}

/// Which of several is meant is no guess of the daemon: the wrong one could be the one that the
/// person works over.
#[test]
fn with_two_vpns_the_caller_has_to_say_which() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::with_two_vpns_the_caller_has_to_say_which"
        ),
        |bus| FakeNm::vpn_on_bus(bus, []),
        async |session| {
            let mut peer = session.peer().await?;
            {
                let mut state = session.state();
                (state.current, state.second) = (Some(Outcome::Connected), true);
            }
            let active = give::<VpnStatus>(&mut peer, &()).await?.active;
            assert_eq!(active.len(), 2);
            let any = VpnSelectParams::default();
            let refused = refuse::<DisconnectVpn>(&mut peer, &any).await?;
            let (field, rule) = (field_name!("uuid"), Rule::Missing);
            assert_eq!(refused, Refused::Invalid { field, rule });
            ensure!(session.state().deactivated.is_empty());
            let second = VpnSelectParams {
                uuid: Some("test-vpn-2".into()),
                path: None,
            };
            let ended = give::<DisconnectVpn>(&mut peer, &second).await?;
            assert_eq!(ended.path.as_deref(), Some(ACTIVE2));
            // One is left, and there is nothing to choose.
            let ended = give::<DisconnectVpn>(&mut peer, &any).await?;
            assert_eq!(ended.path.as_deref(), Some(ACTIVE));
            assert_eq!(session.state().deactivated, [ACTIVE2, ACTIVE]);
            Ok(())
        },
    )
}

#[test]
fn a_change_of_the_band() -> Result<()> {
    session(
        concat!(module_path!(), "::a_change_of_the_band"),
        with([Outcome::Connected, Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            let mut change = async |band| {
                let params = BandSetParams {
                    path: PROFILE.parse()?,
                    band,
                };
                let mut asked = peer.ask::<SetBand>(&params).await?;
                asked.answer().await?.map_err(no)?;
                let mut steps = asked.then();
                let over = |now: &nm_api::events::BandProgress| {
                    !matches!(now.step, BandStep::Preparing | BandStep::Applying)
                };
                let last = steps.until(over).await?;
                assert_eq!((&*last.path, last.requested_band), (PROFILE, band));
                assert_eq!(steps.end().await?, Ended::Finished);
                Ok::<_, anyhow::Error>(last.step)
            };
            let BandStep::Failed(failure) = change(WifiBand::Ghz6).await? else {
                anyhow::bail!("there is no such band");
            };
            let missing = Problem::NoSuchBand {
                requested: WifiBand::Ghz6,
                available: vec![WifiBand::Ghz2_4, WifiBand::Ghz5],
            };
            assert_eq!(failure.why, Refused::Said(missing));
            let BandStep::Selected(selected) = change(WifiBand::Ghz5).await? else {
                anyhow::bail!("it is not selected");
            };
            ensure!(selected.band.selected == WifiBand::Ghz5, "{selected:?}");
            Ok(())
        },
    )
}

/// A connection that leads to a sign-in page, and who may open it, and how often.
#[test]
fn a_sign_in_page_is_opened_once() -> Result<()> {
    session(
        concat!(module_path!(), "::a_sign_in_page_is_opened_once"),
        with([Outcome::Connected]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let manual = PrepareParams {
                mode: PortalMode::Manual,
                connect_request_id: None,
                fallback: false,
            };
            let refused = refuse::<PreparePortal>(&mut peer, &manual).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotConnected));
            session.state().captive = true;
            let (id, mut steps) = begin(&mut peer, &to_open_network()).await?;
            let last = outcome(&mut steps).await?;
            let ConnectStep::Connected(result) = last.step else {
                anyhow::bail!("{last:?}");
            };
            ensure!(result.suggest_open_portal, "{result:?}");

            let automatic = |id: &str| PrepareParams {
                mode: PortalMode::Automatic,
                connect_request_id: Some(id.into()),
                fallback: false,
            };
            let refused = refuse::<PreparePortal>(&mut peer, &automatic("connect-0")).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotProven));
            // Only who connected knows that it did.
            let refused = refuse::<PreparePortal>(&mut other, &automatic(&id)).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotProven));
            let prepared = give::<PreparePortal>(&mut peer, &automatic(&id)).await?;
            assert_eq!(prepared.decision, PortalChoice::Launch);
            let launch_id = prepared.intent.context("nothing to open")?.launch_id;
            let again = give::<PreparePortal>(&mut peer, &automatic(&id)).await?;
            assert_eq!(again.decision, PortalChoice::Suppressed);

            let claim = ClaimParams {
                launch_id: launch_id.clone(),
            };
            let opened = CompleteParams {
                launch_id,
                outcome: PortalOutcome::Opened,
            };
            let refused = refuse::<CompletePortal>(&mut peer, &opened).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotClaimed));
            let refused = refuse::<ClaimPortal>(&mut other, &claim).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotKnown));
            // It leads to the internet by now, and then it does not.
            {
                let mut state = session.state();
                (state.captive, state.signed_in) = (false, true);
            }
            let refused = refuse::<ClaimPortal>(&mut peer, &claim).await?;
            assert_eq!(refused, Refused::Said(NoPortal::Changed));
            session.state().captive = true;
            let claimed = give::<ClaimPortal>(&mut peer, &claim).await?;
            assert_eq!(claimed.intent.launch_id, claim.launch_id);
            let refused = refuse::<ClaimPortal>(&mut peer, &claim).await?;
            assert_eq!(refused, Refused::Said(NoPortal::Over));
            let done = give::<CompletePortal>(&mut peer, &opened).await?;
            assert_eq!(done.outcome, PortalOutcome::Opened);
            let missing = CompleteParams {
                launch_id: "missing".into(),
                outcome: PortalOutcome::Failed,
            };
            let refused = refuse::<CompletePortal>(&mut peer, &missing).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotKnown));

            // The person may open it as often as they like, one after the other.
            let prepared = give::<PreparePortal>(&mut peer, &manual).await?;
            ensure!(prepared.intent.is_some(), "nothing to open");
            let refused = refuse::<PreparePortal>(&mut other, &manual).await?;
            assert_eq!(refused, Refused::Said(NoPortal::Busy));
            Ok(())
        },
    )
}
