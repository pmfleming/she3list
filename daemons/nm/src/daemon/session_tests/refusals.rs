//! What is refused, by the words that the types have for it.
use std::fmt::Debug;

use anyhow::{Result, ensure};
use nm_api::{
    NmDaemon,
    events::{BandStep, ConnectStep, HotspotProgress},
    model::{EnterpriseAuth, TargetIpAddress, WifiBand, WifiConnectTarget, WifiProfileUpdate},
    network::{
        ActivateProfile, ClaimPortal, ConnectVpn, Connections, Connectivity, Deactivate, Devices,
        DisconnectVpn, DiscoverServices, HotspotCapabilities, HotspotStatus, Inventory,
        PreparePortal, SetAirplaneMode, SetWwanEnabled, StartHotspot, State, VpnList, VpnStatus,
        WatchStatistics,
    },
    operations::{Cancel, Logs, Status as OperationStatus},
    params::{
        ActivateProfileParams, AddressFamily, BandSetParams, BandStatusParams, ClaimParams,
        ConnectTargetParams, DeactivateParams, DiscoveryServicesParams, HotspotStartParams,
        LogsParams, NetworksParams, PortalMode, PrepareParams, ProfileOperationParams as Operation,
        QrConnectParams, QrPayloadParams, ScanParams, SecretProvideParams, SetEnabledParams,
        StatisticsWatchParams, VpnConnectParams, VpnSelectParams,
    },
    refusals::{NoLogs, NoOperation, NoPortal, Problem},
    replies::{RequestStatus, SecretAnswer},
    wifi::{
        BandStatus, ConnectQr, ConnectTarget, Connecting, Disconnect, Networks, ParseQr, Profile,
        ProvideSecret, RenderQr, Saved, Scan, SetBand, SetEnabled, Status,
    },
};
use shelllist_daemon_core::{
    api::{Call, CallTo, Watch as _},
    field_name,
    socket::{Answer, Body, Ended, FieldName, Never, NotDone, Refused, Rule, Secret},
};

use super::{
    NETWORK_KEY, Peer, give, no, open_network,
    reads::plain_update,
    refuse, session, with,
    work::{begin, connect, which},
};
use crate::test_support::workflows::{Outcome, PROFILE};

/// The parameter and the rule that it breaks.
async fn breaks<C: CallTo<NmDaemon>>(
    peer: &mut Peer,
    params: &C::Params,
    (field, rule): (FieldName, Rule),
) -> Result<()>
where
    C::Refused: Debug + PartialEq,
{
    let refused = refuse::<C>(peer, params).await?;
    assert_eq!(refused, Refused::Invalid { field, rule }, "{}", C::NAME);
    Ok(())
}

async fn says<C>(peer: &mut Peer, params: &C::Params, why: Problem) -> Result<()>
where
    C: CallTo<NmDaemon> + Call<Refused = Problem>,
{
    assert_eq!(
        refuse::<C>(peer, params).await?,
        Refused::Said(why),
        "{}",
        C::NAME
    );
    Ok(())
}

const fn range(least: i64, most: i64) -> Rule {
    Rule::Range { least, most }
}

#[test]
fn parameters_that_break_a_rule() -> Result<()> {
    session(
        concat!(module_path!(), "::parameters_that_break_a_rule"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            network(&mut peer).await?;
            wifi(&mut peer).await?;
            codes(&mut peer).await?;
            profile(&mut peer).await?;
            let state = session.state();
            ensure!(
                state.activations.is_empty() && state.updates == 0,
                "nothing happened"
            );
            Ok(())
        },
    )
}

async fn network(peer: &mut Peer) -> Result<()> {
    let missing = || (field_name!("uuid"), Rule::Missing);
    let blank = ActivateProfileParams {
        uuid: Some(" ".into()),
        path: Some(String::new()),
        device: None,
    };
    breaks::<ActivateProfile>(peer, &blank, missing()).await?;
    breaks::<Deactivate>(peer, &DeactivateParams::default(), missing()).await?;
    breaks::<ConnectVpn>(peer, &VpnConnectParams::default(), missing()).await?;
    for interval in [199, 60_001] {
        let params = StatisticsWatchParams {
            device: None,
            interval_ms: Some(interval),
        };
        let broken = (field_name!("interval_ms"), range(200, 60_000));
        breaks::<WatchStatistics>(peer, &params, broken).await?;
    }
    for timeout in [0, 301] {
        let params = VpnConnectParams {
            uuid: Some("test-vpn".into()),
            path: None,
            timeout: Some(timeout),
        };
        breaks::<ConnectVpn>(peer, &params, (field_name!("timeout"), range(1, 300))).await?;
    }
    let service = |service_type: &str| DiscoveryServicesParams {
        service_type: service_type.into(),
        name: None,
        interface_index: None,
        family: AddressFamily::Any,
    };
    let broken = (field_name!("service_type"), Rule::Form);
    breaks::<DiscoverServices>(peer, &service("http"), broken).await?;
    let params = DiscoveryServicesParams {
        interface_index: Some(-1),
        ..service("_http._tcp")
    };
    let broken = (field_name!("interface_index"), range(0, i32::MAX.into()));
    breaks::<DiscoverServices>(peer, &params, broken).await?;
    let params = DiscoveryServicesParams {
        name: Some("n".repeat(64)),
        ..service("_http._tcp")
    };
    let broken = (field_name!("name"), Rule::Length { least: 1, most: 63 });
    breaks::<DiscoverServices>(peer, &params, broken).await?;

    let portal = |mode, request: Option<&str>| PrepareParams {
        mode,
        connect_request_id: request.map(Into::into),
        fallback: false,
    };
    let broken = (field_name!("connect_request_id"), Rule::Missing);
    breaks::<PreparePortal>(peer, &portal(PortalMode::Automatic, None), broken).await?;

    for limit in [0, 501] {
        let params = LogsParams {
            limit,
            ..LogsParams::default()
        };
        // This daemon keeps no log, and that is all there is to say.
        let refused = refuse::<Logs>(peer, &params).await?;
        assert_eq!(refused, Refused::Said(NoLogs::NotKept));
    }
    Ok(())
}

async fn wifi(peer: &mut Peer) -> Result<()> {
    let params = NetworksParams {
        refresh_timeout: Some(u64::MAX),
        ..NetworksParams::default()
    };
    let refused = refuse::<Networks>(peer, &params).await?;
    ensure!(breaks_range(&refused, "refresh_timeout"), "{refused:?}");
    for timeout in [0, u64::MAX] {
        let params = ScanParams {
            timeout: Some(timeout),
            ..ScanParams::default()
        };
        let refused = refuse::<Scan>(peer, &params).await?;
        ensure!(breaks_range(&refused, "timeout"), "{refused:?}");
    }

    let both = ConnectTargetParams {
        key: Some(NETWORK_KEY.into()),
        target: Some(open_network()),
        ..ConnectTargetParams::default()
    };
    let other = field_name!("key");
    let broken = (field_name!("target"), Rule::Against { other });
    breaks::<ConnectTarget>(peer, &both, broken).await?;
    let neither = ConnectTargetParams::default();
    let broken = (field_name!("key"), Rule::Missing);
    breaks::<ConnectTarget>(peer, &neither, broken).await?;
    for key in ["nothing", "ssid-hex:616", "ssid-hex:zz"] {
        let params = ConnectTargetParams {
            key: Some(key.into()),
            ..ConnectTargetParams::default()
        };
        breaks::<ConnectTarget>(peer, &params, (field_name!("key"), Rule::Form)).await?;
    }
    let pin = ConnectTargetParams {
        pin: Some(Secret::new("synthetic".into())),
        ..super::to_open_network()
    };
    let broken = (field_name!("target.enterprise"), Rule::Missing);
    breaks::<ConnectTarget>(peer, &pin, broken).await?;

    let given = SecretProvideParams {
        request_id: "secret-0".into(),
        save: false,
        password: Some(Secret::new("synthetic".into())),
        values: [("psk".to_owned(), Secret::new("synthetic".into()))].into(),
        cancel: false,
    };
    let answer = give::<ProvideSecret>(peer, &given).await?;
    ensure!(!answer.accepted, "nobody asked");
    assert_eq!(answer.status, SecretAnswer::Unavailable);
    Ok(())
}

fn breaks_range<E>(refused: &Refused<E>, name: &str) -> bool {
    matches!(refused, Refused::Invalid { field, rule: Rule::Range { .. } } if field.as_str() == name)
}

async fn codes(peer: &mut Peer) -> Result<()> {
    for payload in [
        "not a code",
        "WIFI:T:WPA;P:synthetic;;",
        "WIFI:T:WPA2-EAP;S:Example;P:synthetic;;",
        "WIFI:T:WPA9;S:Example;P:synthetic;;",
        "WIFI:T:WPA;S:Example;P:syn;;",
        "WIFI:T:WPA;S:Example;;",
    ] {
        let code = || Secret::new(payload.to_owned());
        let parse = refuse::<ParseQr>(peer, &QrPayloadParams { payload: code() }).await?;
        let Refused::Invalid { field, rule } = parse else {
            anyhow::bail!("{parse:?}");
        };
        assert_eq!(field.as_str(), "payload");
        let params = QrPayloadParams { payload: code() };
        breaks::<RenderQr>(peer, &params, (field.clone(), rule.clone())).await?;
        let params = QrConnectParams {
            payload: code(),
            remember: None,
            ifname: None,
        };
        breaks::<ConnectQr>(peer, &params, (field, rule)).await?;
    }
    Ok(())
}

async fn profile(peer: &mut Peer) -> Result<()> {
    let forget = |key: Option<&str>, target: Option<WifiConnectTarget>| Operation::Forget {
        request_id: "forget-1".into(),
        key: key.map(Into::into),
        target: target.map(Box::new),
    };
    let broken = (field_name!("key"), Rule::Missing);
    breaks::<Profile>(peer, &forget(None, None), broken).await?;
    let other = field_name!("key");
    let broken = (field_name!("target"), Rule::Against { other });
    breaks::<Profile>(
        peer,
        &forget(Some(NETWORK_KEY), Some(open_network())),
        broken,
    )
    .await?;

    type Change = fn(&mut WifiProfileUpdate);
    let wrong: [(Change, FieldName, Rule); 5] = [
        (
            |it| it.metered = "maybe".into(),
            field_name!("settings.metered"),
            Rule::Form,
        ),
        (
            |it| it.mac_address_policy = "other".into(),
            field_name!("settings.mac_address_policy"),
            Rule::Form,
        ),
        (
            |it| it.ipv4.method = Some("manual".into()),
            field_name!("settings.ipv4.addresses"),
            Rule::Missing,
        ),
        (
            |it| {
                it.ipv6.addresses = vec![TargetIpAddress {
                    address: "2001:db8::1".into(),
                    prefix: 129,
                }];
            },
            field_name!("settings.ipv6.addresses.prefix"),
            range(0, 128),
        ),
        (
            |it| it.ipv4.dns = vec!["2001:db8::1".into()],
            field_name!("settings.ipv4.dns"),
            Rule::Form,
        ),
    ];
    for (change, field, rule) in wrong {
        let mut settings = Box::new(plain_update());
        change(&mut settings);
        let path = PROFILE.parse()?;
        let params = Operation::Update { path, settings };
        breaks::<Profile>(peer, &params, (field, rule)).await?;
    }
    Ok(())
}

/// What was named is not there.
#[test]
fn what_is_not_there_is_not_found() -> Result<()> {
    session(
        concat!(module_path!(), "::what_is_not_there_is_not_found"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let missing = || Some("/missing".to_owned());
            let params = ActivateProfileParams {
                path: missing(),
                ..ActivateProfileParams::default()
            };
            says::<ActivateProfile>(&mut peer, &params, Problem::NotFound).await?;
            let params = DeactivateParams {
                path: missing(),
                uuid: None,
            };
            says::<Deactivate>(&mut peer, &params, Problem::NotFound).await?;
            let params = StatisticsWatchParams {
                device: Some("missing0".into()),
                interval_ms: None,
            };
            says::<WatchStatistics>(&mut peer, &params, Problem::NotFound).await?;
            let params = BandStatusParams {
                path: "/missing".parse()?,
            };
            says::<BandStatus>(&mut peer, &params, Problem::NotFound).await?;
            let path = "/missing".parse()?;
            says::<Profile>(&mut peer, &Operation::Details { path }, Problem::NotFound).await?;
            let params = BandSetParams {
                path: "/missing".parse()?,
                band: WifiBand::Ghz5,
            };
            let mut asked = peer.ask::<SetBand>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let over = |now: &nm_api::events::BandProgress| {
                !matches!(now.step, BandStep::Preparing | BandStep::Applying)
            };
            let last = asked.then().until(over).await?;
            let BandStep::Failed(failure) = last.step else {
                anyhow::bail!("{last:?}");
            };
            assert_eq!(failure.why, Refused::Said(Problem::NotFound));

            let known = give::<OperationStatus>(&mut peer, &which("connect-0")).await?;
            assert_eq!(known, RequestStatus::Unknown);
            let refused = refuse::<Cancel>(&mut peer, &which("connect-0")).await?;
            assert_eq!(refused, Refused::Said(NoOperation::NotKnown));
            let claim = ClaimParams {
                launch_id: "missing".into(),
            };
            let refused = refuse::<ClaimPortal>(&mut peer, &claim).await?;
            assert_eq!(refused, Refused::Said(NoPortal::NotConnected));
            Ok(())
        },
    )
}

/// NetworkManager does not let this user do it, or the profile is not as the caller saw it.
#[test]
fn what_networkmanager_does_not_do() -> Result<()> {
    session(
        concat!(module_path!(), "::what_networkmanager_does_not_do"),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            session.state().denied = true;
            let off = SetEnabledParams { enabled: false };
            says::<SetEnabled>(&mut peer, &off, Problem::NotAllowed).await?;
            let on = SetEnabledParams { enabled: true };
            says::<SetWwanEnabled>(&mut peer, &on, Problem::NotAllowed).await?;
            says::<SetAirplaneMode>(&mut peer, &on, Problem::NotAllowed).await?;

            let params = HotspotStartParams {
                passphrase: Some(Secret::new("syn".into())),
                ..HotspotStartParams::default()
            };
            let mut asked = peer.ask::<StartHotspot>(&params).await?;
            asked.answer().await?.map_err(no)?;
            let over = |now: &_| {
                !matches!(
                    now,
                    HotspotProgress::Preparing | HotspotProgress::Activating
                )
            };
            let last = asked.then().until(over).await?;
            let HotspotProgress::Failed(failure) = last else {
                anyhow::bail!("{last:?}");
            };
            let Refused::Invalid { field, .. } = failure.why else {
                anyhow::bail!("{failure:?}");
            };
            assert_eq!(field.as_str(), "passphrase");

            connect(&mut peer).await?;
            let path = || PROFILE.parse().unwrap();
            let settings = Box::new(WifiProfileUpdate {
                expected_version: Some("stale".into()),
                ..plain_update()
            });
            let params = Operation::Update {
                path: path(),
                settings,
            };
            says::<Profile>(&mut peer, &params, Problem::Changed).await?;
            // The firewall for this is not there.
            let params = Operation::SetCasting {
                path: path(),
                enabled: true,
            };
            says::<Profile>(&mut peer, &params, Problem::SavedNotApplied).await?;

            // A login that is not whole.
            let mut target = open_network();
            target.security = None;
            target.enterprise = Some(EnterpriseAuth {
                eap: vec!["peap".into()],
                ..EnterpriseAuth::default()
            });
            let params = ConnectTargetParams {
                target: Some(target),
                ..ConnectTargetParams::default()
            };
            let (_, mut steps) = begin(&mut peer, &params).await?;
            let last = steps.until(|now| now.step.is_over()).await?;
            ensure!(matches!(last.step, ConnectStep::Failed(_)), "{last:?}");
            Ok(())
        },
    )
}

/// Later it may be there again, and nothing of this is the fault of the caller.
#[test]
fn without_a_networkmanager() -> Result<()> {
    session(
        concat!(module_path!(), "::without_a_networkmanager"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.fake.peer.server.inner().clone().close().await?;
            ensure!(give::<Status>(&mut peer, &()).await?.status().is_none());
            let peer = &mut peer;
            let gone = || Problem::NoNetworkManager;
            says::<Saved>(peer, &(), gone()).await?;
            says::<Connectivity>(peer, &(), gone()).await?;
            says::<Inventory>(peer, &(), gone()).await?;
            says::<Devices>(peer, &(), gone()).await?;
            says::<Connections>(peer, &(), gone()).await?;
            says::<State>(peer, &(), gone()).await?;
            says::<VpnList>(peer, &(), gone()).await?;
            says::<VpnStatus>(peer, &(), gone()).await?;
            says::<DisconnectVpn>(peer, &VpnSelectParams::default(), gone()).await?;
            says::<HotspotCapabilities>(peer, &(), gone()).await?;
            says::<HotspotStatus>(peer, &(), gone()).await?;
            says::<Disconnect>(peer, &(), gone()).await?;
            says::<SetEnabled>(peer, &SetEnabledParams { enabled: true }, gone()).await?;
            says::<WatchStatistics>(peer, &StatisticsWatchParams::default(), gone()).await?;
            let manual = PrepareParams {
                mode: PortalMode::Manual,
                connect_request_id: None,
                fallback: false,
            };
            let refused = refuse::<PreparePortal>(peer, &manual).await?;
            assert_eq!(refused, Refused::Said(NoPortal::Network(gone())));
            Ok(())
        },
    )
}

/// A body that is no value of the type, and a number that nobody has. The connection stays.
#[test]
fn what_no_caller_of_this_build_sends() -> Result<()> {
    session(
        concat!(module_path!(), "::what_no_caller_of_this_build_sends"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let noise = || Body::write(&[0xff_u8; 24], 24);
            for (method, why) in [
                (ConnectTarget::NUMBER, NotDone::Unreadable),
                (u16::MAX, NotDone::NotServed),
            ] {
                let answer: Answer<(), Never> = peer.call_raw(method, noise()?).await?.read()?;
                assert_eq!(answer, Err(Refused::NotDone(why)));
            }
            let ended: Ended<Never> = peer.watch_raw(Connecting::NUMBER, noise()?).await?.read()?;
            assert_eq!(ended, Ended::Refused(Refused::NotDone(NotDone::Unreadable)));
            give::<Connectivity>(&mut peer, &()).await?;
            Ok(())
        },
    )
}
