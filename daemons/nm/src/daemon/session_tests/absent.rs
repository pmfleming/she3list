//! What every method says while NetworkManager does not run. The methods come from the tables
//! of the api, so a new one does not compile here before somebody has said what it answers.
use std::fmt::Debug;

use anyhow::{Result, anyhow, ensure};
use nm_api::{
    NmDaemon,
    model::WifiBand,
    network::{self, *},
    operations,
    params::{
        ActivateProfileParams, AddressFamily, BandSetParams, BandStatusParams, ClaimParams,
        CompleteParams, DeactivateParams, DiscoveryServicesParams, HotspotStartParams, LogsParams,
        NetworksParams, PortalMode, PortalOutcome, PrepareParams,
        ProfileOperationParams as Operation, QrConnectParams, QrPayloadParams, ScanParams,
        SecretProvideParams, SetEnabledParams, StatisticsWatchParams, VpnConnectParams,
        VpnSelectParams,
    },
    refusals::{NoLogs, NoOperation, NoPortal, Problem},
    replies::{RequestStatus, SecretAnswer},
    wifi::{self, *},
};
use shelllist_daemon_core::{
    api::{Call, CallTo},
    socket::{Refused, Secret},
};
use zbus::connection::Builder;

use super::{
    Peer, give, open_network,
    reads::{Resolver, plain_update},
    refuse, session, to_open_network, with,
    work::which,
};
use crate::test_support::workflows::{ACTIVE, PROFILE};

/// Later it may be there again, and nothing of this is the fault of the caller.
#[test]
fn without_a_networkmanager() -> Result<()> {
    session(
        concat!(module_path!(), "::without_a_networkmanager"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.fake.peer.server.inner().clone().close().await?;
            let mut told = Vec::new();
            for method in wifi::Method::ALL {
                told.extend(wifi(&mut peer, *method).await.err());
            }
            for method in network::Method::ALL {
                told.extend(network(&mut peer, *method).await.err());
            }
            for method in operations::Method::ALL {
                told.extend(operations(&mut peer, *method).await.err());
            }
            ensure!(told.is_empty(), "{told:#?}");
            Ok(())
        },
    )
}

/// It is asked and NetworkManager is not there.
async fn gone<C>(peer: &mut Peer, params: C::Params) -> Result<()>
where
    C: CallTo<NmDaemon> + Call<Refused = Problem>,
{
    says::<C>(peer, params, Problem::NoNetworkManager).await
}

async fn says<C>(peer: &mut Peer, params: C::Params, why: C::Refused) -> Result<()>
where
    C: CallTo<NmDaemon, Refused: Debug + PartialEq>,
{
    let told = refuse::<C>(peer, &params).await?;
    ensure!(told == Refused::Said(why), "{}: {told:?}", C::NAME);
    Ok(())
}

async fn wifi(peer: &mut Peer, method: wifi::Method) -> Result<()> {
    use wifi::Method;
    let on = SetEnabledParams { enabled: true };
    let code = || Secret::new("WIFI:T:nopass;S:Example;;".to_owned());
    match method {
        // The one that says so in its result: it is a state, and the stream has it too.
        Method::Status => {
            let mut now = peer.call::<Status>(&()).await?;
            // It went while the daemon looked. That is over as soon as the daemon knows.
            while matches!(now, Err(Refused::Said(Problem::Changed))) {
                now = peer.call::<Status>(&()).await?;
            }
            let now = now.map_err(|why| anyhow!("{}: {why:?}", Status::NAME))?;
            ensure!(now.status().is_none(), "{now:?}");
            Ok(())
        }
        Method::SetEnabled => gone::<SetEnabled>(peer, on).await,
        Method::Networks => gone::<Networks>(peer, NetworksParams::default()).await,
        Method::BandStatus => {
            let path = PROFILE.parse()?;
            gone::<BandStatus>(peer, BandStatusParams { path }).await
        }
        Method::SetBand => {
            let (path, band) = (PROFILE.parse()?, WifiBand::Ghz5);
            gone::<SetBand>(peer, BandSetParams { path, band }).await
        }
        Method::Saved => gone::<Saved>(peer, ()).await,
        Method::Scan => gone::<Scan>(peer, ScanParams::default()).await,
        Method::ConnectTarget => gone::<ConnectTarget>(peer, to_open_network()).await,
        Method::Disconnect => gone::<Disconnect>(peer, ()).await,
        Method::Profile => {
            for operation in profile_operations()? {
                gone::<Profile>(peer, operation).await?;
            }
            Ok(())
        }
        // These read a code and nothing else.
        Method::ParseQr => {
            give::<ParseQr>(peer, &QrPayloadParams { payload: code() }).await?;
            Ok(())
        }
        Method::RenderQr => {
            give::<RenderQr>(peer, &QrPayloadParams { payload: code() }).await?;
            Ok(())
        }
        Method::ConnectQr => {
            let params = QrConnectParams {
                payload: code(),
                remember: None,
                ifname: None,
            };
            gone::<ConnectQr>(peer, params).await
        }
        Method::CanAskSecrets => {
            let now = give::<CanAskSecrets>(peer, &()).await?;
            ensure!(!now.registered, "{now:?}");
            Ok(())
        }
        Method::ProvideSecret => {
            let params = SecretProvideParams {
                request_id: "secret-0".into(),
                save: false,
                password: None,
                values: [].into(),
                cancel: true,
            };
            let told = give::<ProvideSecret>(peer, &params).await?;
            assert_eq!(told.status, SecretAnswer::Unavailable);
            Ok(())
        }
    }
}

/// One of each.
fn profile_operations() -> Result<[Operation; 11]> {
    let path = || PROFILE.parse();
    let enabled = true;
    Ok([
        Operation::Details { path: path()? },
        Operation::Update {
            path: path()?,
            settings: Box::new(plain_update()),
        },
        Operation::RevealSecret { path: path()? },
        Operation::Delete { path: path()? },
        Operation::Forget {
            request_id: "forget-1".into(),
            key: None,
            target: Some(Box::new(open_network())),
        },
        Operation::SetRemember {
            path: path()?,
            enabled,
        },
        Operation::SetAutoconnect {
            path: path()?,
            enabled,
        },
        Operation::SetCasting {
            path: path()?,
            enabled,
        },
        Operation::SetMacRandomization {
            path: path()?,
            randomized: true,
        },
        Operation::Share { path: path()? },
        Operation::SetSendHostname {
            path: path()?,
            enabled,
        },
    ])
}

async fn network(peer: &mut Peer, method: network::Method) -> Result<()> {
    use network::Method;
    let on = SetEnabledParams { enabled: true };
    match method {
        Method::SetWwanEnabled => gone::<SetWwanEnabled>(peer, on).await,
        Method::SetAirplaneMode => gone::<SetAirplaneMode>(peer, on).await,
        Method::Connectivity => gone::<Connectivity>(peer, ()).await,
        Method::PreparePortal => {
            let params = PrepareParams {
                mode: PortalMode::Manual,
                connect_request_id: None,
                fallback: false,
            };
            let why = NoPortal::Network(Problem::NoNetworkManager);
            says::<PreparePortal>(peer, params, why).await
        }
        Method::ClaimPortal => {
            let launch_id = "missing".into();
            let why = NoPortal::Network(Problem::NoNetworkManager);
            says::<ClaimPortal>(peer, ClaimParams { launch_id }, why).await
        }
        // What was claimed is over, whatever became of NetworkManager.
        Method::CompletePortal => {
            let (launch_id, outcome) = ("missing".into(), PortalOutcome::Failed);
            let params = CompleteParams { launch_id, outcome };
            says::<CompletePortal>(peer, params, NoPortal::NotKnown).await
        }
        Method::Inventory => gone::<Inventory>(peer, ()).await,
        Method::Devices => gone::<Devices>(peer, ()).await,
        Method::Connections => gone::<Connections>(peer, ()).await,
        Method::State => gone::<State>(peer, ()).await,
        Method::ActivateProfile => {
            let params = ActivateProfileParams {
                path: Some(PROFILE.into()),
                ..ActivateProfileParams::default()
            };
            gone::<ActivateProfile>(peer, params).await
        }
        Method::Deactivate => {
            let (path, uuid) = (Some(ACTIVE.into()), None);
            gone::<Deactivate>(peer, DeactivateParams { path, uuid }).await
        }
        Method::WatchStatistics => {
            gone::<WatchStatistics>(peer, StatisticsWatchParams::default()).await
        }
        Method::HotspotCapabilities => gone::<HotspotCapabilities>(peer, ()).await,
        Method::HotspotStatus => gone::<HotspotStatus>(peer, ()).await,
        Method::StartHotspot => gone::<StartHotspot>(peer, HotspotStartParams::default()).await,
        Method::StopHotspot => gone::<StopHotspot>(peer, ()).await,
        Method::VpnList => gone::<VpnList>(peer, ()).await,
        Method::VpnStatus => gone::<VpnStatus>(peer, ()).await,
        Method::ConnectVpn => {
            let params = VpnConnectParams {
                uuid: Some("test-vpn".into()),
                ..VpnConnectParams::default()
            };
            gone::<ConnectVpn>(peer, params).await
        }
        Method::DisconnectVpn => gone::<DisconnectVpn>(peer, VpnSelectParams::default()).await,
        Method::DiscoverServices => services(peer).await,
    }
}

/// It asks the resolver of the system and not NetworkManager, so that one is missed alone.
async fn services(peer: &mut Peer) -> Result<()> {
    let params = || DiscoveryServicesParams {
        service_type: "_googlecast._tcp".into(),
        name: None,
        interface_index: None,
        family: AddressFamily::Any,
    };
    says::<DiscoverServices>(peer, params(), Problem::NoResolver).await?;
    let _resolver = Builder::system()
        .serve_at("/org/freedesktop/resolve1", Resolver)
        .name("org.freedesktop.resolve1")
        .build()
        .await?;
    give::<DiscoverServices>(peer, &params()).await?;
    Ok(())
}

/// None of them asks NetworkManager.
async fn operations(peer: &mut Peer, method: operations::Method) -> Result<()> {
    use operations::{Cancel, Logs, Method, Status};
    match method {
        Method::Status => {
            let now = give::<Status>(peer, &which("connect-0")).await?;
            assert_eq!(now, RequestStatus::Unknown);
            Ok(())
        }
        Method::Cancel => says::<Cancel>(peer, which("connect-0"), NoOperation::NotKnown).await,
        Method::Logs => says::<Logs>(peer, LogsParams::default(), NoLogs::NotKept).await,
    }
}
