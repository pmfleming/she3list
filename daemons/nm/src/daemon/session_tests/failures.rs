//! What NetworkManager could not do, or what the daemon could not write down.

use anyhow::{Context as _, Result, ensure};
use nm_api::{
    events::{Attempt, ConnectStep, HotspotProgress, VpnProgress},
    model::{
        ConnectFailureReason, ConnectivityState, ConnectivityStatus, HotspotUnavailableReason,
        Security, WifiConnectTarget,
    },
    network::{
        ClaimPortal, ConnectVpn, ConnectivityChanged, Deactivate, PreparePortal, StartHotspot,
    },
    params::{
        ClaimParams, ConnectTargetParams, DeactivateParams, HotspotStartParams, PortalMode,
        PrepareParams, ProfileOperationParams as Operation, SetEnabledParams, VpnConnectParams,
    },
    refusals::{NoPortal, Problem},
    replies::ProfileReply,
    wifi::{ConnectTarget, Profile, Saved, SetEnabled},
};
use shelllist_daemon_core::socket::{Refused, Secret};

use super::{
    Peer, give, no, refuse, session, session_with, to_open_network, with,
    work::{begin, connect, outcome},
};
use crate::{
    model::example_connect_target,
    test_support::workflows::{ACTIVE, FakeNm, Outcome, PROFILE},
};

fn failed(why: Problem) -> Refused<Problem> {
    Refused::Said(why)
}

/// Each with what the person is to do about it: another password, another network, later.
#[test]
fn a_connect_says_what_networkmanager_made_of_it() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_connect_says_what_networkmanager_made_of_it"
        ),
        |bus| {
            let script = [
                Outcome::WrongPassword,
                Outcome::Connected,
                Outcome::NotActivated,
            ];
            let fake = with(script)(bus)?;
            fake.state.lock().unwrap().rsn_flags = 0x188;
            Ok(fake)
        },
        async |session| {
            let mut peer = session.peer().await?;
            let params = |password: &str| ConnectTargetParams {
                target: Some(WifiConnectTarget {
                    security: Some(Security::Wpa2Or3),
                    ..example_connect_target(false)
                }),
                password: Some(Secret::new(password.into())),
                ..ConnectTargetParams::default()
            };
            let end = async |peer: &mut Peer, params: &ConnectTargetParams| {
                let (_, mut steps) = begin(peer, params).await?;
                Ok::<_, anyhow::Error>(outcome(&mut steps).await?.step)
            };
            let ConnectStep::Failed(wrong) = end(&mut peer, &params("synthetic-one")).await? else {
                anyhow::bail!("it took a wrong password");
            };
            assert_eq!(wrong.failure.why, failed(Problem::WrongPassword));
            assert_eq!(wrong.reason, Some(ConnectFailureReason::WrongPassword));
            ensure!(matches!(wrong.attempt, Attempt::Tried(_)), "{wrong:?}");

            // The access point would not even look at the same one now.
            let again = refuse::<ConnectTarget>(&mut peer, &params("synthetic-one")).await?;
            let Refused::Said(Problem::RetryLater { after_ms }) = again else {
                anyhow::bail!("{again:?}");
            };
            ensure!((1..=10_000).contains(&after_ms), "{after_ms}");
            assert_eq!(session.state().activations.len(), 1);
            let other = end(&mut peer, &params("synthetic-two")).await?;
            ensure!(matches!(other, ConnectStep::Connected(_)), "{other:?}");

            session.state().rsn_flags = 0;
            session.state().current = None;
            let down = end(&mut peer, &to_open_network()).await?;
            let ConnectStep::Failed(down) = down else {
                anyhow::bail!("{down:?}");
            };
            assert_eq!(down.failure.why, failed(Problem::NotActivated));

            // It is looked for first, and the scan does not see it.
            session.state().scans = Some(true);
            let hidden = ConnectTargetParams {
                target: Some(WifiConnectTarget {
                    ssid: crate::model::Ssid::from_display("Hidden".into())?,
                    key_mgmt: Some("leap".into()),
                    ..example_connect_target(true)
                }),
                ..ConnectTargetParams::default()
            };
            let ConnectStep::Failed(odd) = end(&mut peer, &hidden).await? else {
                anyhow::bail!("nobody can do that");
            };
            assert_eq!(odd.failure.why, failed(Problem::AuthNotSupported));
            assert_eq!(session.state().activations.len(), 3);
            Ok(())
        },
    )
}

#[test]
fn a_vpn_that_takes_too_long_is_given_up() -> Result<()> {
    session(
        concat!(module_path!(), "::a_vpn_that_takes_too_long_is_given_up"),
        |bus| FakeNm::vpn_on_bus(bus, [Outcome::AwaitingSecrets]),
        async |session| {
            let mut peer = session.peer().await?;
            let params = VpnConnectParams {
                uuid: Some("test-vpn".into()),
                timeout: Some(1),
                ..VpnConnectParams::default()
            };
            let mut asked = peer.ask::<ConnectVpn>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let over = |now: &_| !matches!(now, VpnProgress::Preparing | VpnProgress::Activating);
            let last = asked.then().until(over).await?;
            let VpnProgress::Failed(failure) = last else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(failure.why, failed(Problem::TimedOut));
            Ok(())
        },
    )
}

#[test]
fn a_hotspot_says_why_there_can_be_none() -> Result<()> {
    session(
        concat!(module_path!(), "::a_hotspot_says_why_there_can_be_none"),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            let start = async |peer: &mut Peer| {
                let params = HotspotStartParams::default();
                let mut asked = peer.ask::<StartHotspot>(&params).await?;
                asked.answer().await?.map_err(no)?;
                let over = |now: &_| {
                    !matches!(
                        now,
                        HotspotProgress::Preparing | HotspotProgress::Activating
                    )
                };
                asked.then().until(over).await
            };
            let none = async |peer: &mut Peer, reason| {
                let last = start(peer).await?;
                let HotspotProgress::Failed(failure) = last else {
                    anyhow::bail!("{last:?}");
                };
                assert_eq!(failure.why, failed(Problem::NoHotspot(reason)));
                Ok(())
            };
            let radio = |enabled| SetEnabledParams { enabled };
            give::<SetEnabled>(&mut peer, &radio(false)).await?;
            none(&mut peer, HotspotUnavailableReason::WifiDisabled).await?;
            give::<SetEnabled>(&mut peer, &radio(true)).await?;
            let last = start(&mut peer).await?;
            ensure!(matches!(last, HotspotProgress::Started(_)), "{last:?}");
            none(&mut peer, HotspotUnavailableReason::DeviceBusy).await?;
            assert_eq!(session.state().activations.len(), 1);
            Ok(())
        },
    )
}

const MANUAL: PrepareParams = PrepareParams {
    mode: PortalMode::Manual,
    connect_request_id: None,
    fallback: false,
};

/// After a restart nobody would know that the page was open already, so it is not opened.
#[test]
fn a_page_that_cannot_be_written_down_is_not_opened() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_page_that_cannot_be_written_down_is_not_opened"
        ),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            session.state().captive = true;
            connect(&mut peer).await?;
            let prepared = give::<PreparePortal>(&mut peer, &MANUAL).await?;
            let claim = ClaimParams {
                launch_id: prepared.intent.context("nothing to open")?.launch_id,
            };
            let ledger = crate::Config::from_environment().portal_ledger;
            let ledger = ledger.context("a ledger")?;
            // Nothing can be written in the place of a folder.
            std::fs::remove_file(&ledger)?;
            std::fs::create_dir(&ledger)?;
            let refused = refuse::<ClaimPortal>(&mut peer, &claim).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotRecorded));
            // What is in the file now is not certain, so it stays like this until a restart.
            std::fs::remove_dir(&ledger)?;
            for refused in [
                refuse::<ClaimPortal>(&mut peer, &claim).await?,
                refuse::<PreparePortal>(&mut peer, &MANUAL).await?,
            ] {
                assert_eq!(refused, Refused::Said(NoPortal::NotRecorded));
            }
            Ok(())
        },
    )
}

#[test]
fn without_a_place_for_the_pages_none_is_opened() -> Result<()> {
    session_with(
        concat!(
            module_path!(),
            "::without_a_place_for_the_pages_none_is_opened"
        ),
        with([Outcome::Connected]),
        |config| {
            config.portal_ledger = Some("/dev/null/portal.json".into());
            Ok(())
        },
        async |session| {
            let mut peer = session.peer().await?;
            session.state().captive = true;
            connect(&mut peer).await?;
            let refused = refuse::<PreparePortal>(&mut peer, &MANUAL).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotRecorded));
            Ok(())
        },
    )
}

#[test]
fn a_profile_is_deleted_by_its_path() -> Result<()> {
    session(
        concat!(module_path!(), "::a_profile_is_deleted_by_its_path"),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            assert_eq!(give::<Saved>(&mut peer, &()).await?.len(), 1);
            let path = PROFILE.parse()?;
            let done = give::<Profile>(&mut peer, &Operation::Delete { path }).await?;
            ensure!(matches!(done, ProfileReply::Done { .. }), "{done:?}");
            assert_eq!(session.state().deleted, 1);
            assert_eq!(give::<Saved>(&mut peer, &()).await?, []);
            Ok(())
        },
    )
}

/// The one watch that says by itself that there is a page to sign in to, and that it is gone.
#[test]
fn how_far_the_connection_reaches_is_told_when_it_changes() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::how_far_the_connection_reaches_is_told_when_it_changes"
        ),
        with([Outcome::Connected]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let mut reach = peer.watch::<ConnectivityChanged>(&()).await?;
            let first = reach.state().await?.context("no connectivity")?;
            assert_eq!(first.state, ConnectivityState::Unknown);
            ensure!(!first.captive_portal, "{first:?}");

            session.state().captive = true;
            connect(&mut other).await?;
            let page = |now: &Option<ConnectivityStatus>| {
                now.as_ref()
                    .is_some_and(|now| now.captive_portal && now.primary_connection.is_some())
            };
            let captive = reach.until(page).await?.context("no connectivity")?;
            assert_eq!(captive.state, ConnectivityState::Portal);
            let primary = captive.primary_connection.context("no connection")?;
            assert_eq!(primary.path, ACTIVE);

            session.state().captive = false;
            let which = DeactivateParams {
                path: Some(ACTIVE.into()),
                uuid: None,
            };
            give::<Deactivate>(&mut other, &which).await?;
            let gone = reach.until(|now| *now == Some(first.clone())).await?;
            ensure!(gone.is_some());
            // Nobody asked the internet for it.
            assert_eq!(session.state().connectivity_checks, 0);
            Ok(())
        },
    )
}
