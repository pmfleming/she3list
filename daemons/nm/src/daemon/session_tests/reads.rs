//! What only reads, the saved profile, and the watches that begin with how things are.
use anyhow::{Context as _, Result, ensure};
use nm_api::{
    clock::Revision,
    events::{HealthNews, NetworksNews, SecretEvent},
    model::{
        ActiveState, ConnectivityState, DisconnectStatus, HotspotStopStatus, ShareStatus, WifiBand,
        WifiProfileUpdate,
    },
    network::{
        ActivateProfile, Connections, Connectivity, ConnectivityChanged, Deactivate, Devices,
        DisconnectVpn, DiscoverServices, Health, HotspotCapabilities, HotspotStatus, Inventory,
        InventoryChanged, SetAirplaneMode, SetWwanEnabled, State, StopHotspot, VpnList, VpnStatus,
    },
    params::{
        ActivateProfileParams, AddressFamily, BandStatusParams, DeactivateParams,
        DiscoveryServicesParams, NetworksParams, ProfileOperationParams as Operation,
        QrPayloadParams, SetEnabledParams, VpnSelectParams,
    },
    replies::{ForgetStatus, ProfileReply, WifiQrAuth},
    wifi::{
        BandStatus, CanAskSecrets, Disconnect, Networks, NetworksChanged, ParseQr, Profile,
        RenderQr, Saved, Secrets, SetEnabled, Status, StatusChanged,
    },
};
use shelllist_daemon_core::socket::Secret;

use super::{Peer, give, open_network, session, until, with, work::connect};
use crate::test_support::workflows::{ACTIVE, DEVICE, Outcome, PROFILE};

#[test]
fn a_device_that_is_idle_and_then_connected() -> Result<()> {
    session(
        concat!(module_path!(), "::a_device_that_is_idle_and_then_connected"),
        with([Outcome::Connected; 2]),
        async |session| {
            let mut peer = session.peer().await?;
            idle(&mut peer).await?;
            connect(&mut peer).await?;
            connected(&mut peer).await?;
            ensure!(session.state().activations.len() == 1);

            let which = ActivateProfileParams {
                path: Some(PROFILE.into()),
                device: Some(DEVICE.into()),
                ..ActivateProfileParams::default()
            };
            let activated = give::<ActivateProfile>(&mut peer, &which).await?;
            assert_eq!(activated.profile_path, PROFILE);
            let which = DeactivateParams {
                path: Some(ACTIVE.into()),
                uuid: None,
            };
            let ended = give::<Deactivate>(&mut peer, &which).await?;
            assert_eq!(ended.path, ACTIVE);
            assert_eq!(session.state().deactivated, [ACTIVE]);
            Ok(())
        },
    )
}

async fn idle(peer: &mut Peer) -> Result<()> {
    let status = give::<Status>(peer, &()).await?;
    let status = status.status().context("no status")?;
    ensure!(status.enabled && !status.active, "{status:?}");
    let saved = give::<Saved>(peer, &()).await?;
    assert_eq!(saved, []);
    let networks = give::<Networks>(peer, &NetworksParams::default()).await?;
    let [network] = &networks.networks[..] else {
        anyhow::bail!("{networks:?}");
    };
    assert_eq!(network.access_point.ssid, "Example");
    // Two access points of one name are one network.
    assert_eq!(network.access_points.len(), 2);
    let cached = NetworksParams {
        cached: true,
        ..NetworksParams::default()
    };
    let cached = give::<Networks>(peer, &cached).await?;
    assert_eq!(cached.networks, networks.networks);

    let connectivity = give::<Connectivity>(peer, &()).await?;
    assert_eq!(connectivity.state, ConnectivityState::Full);
    let inventory = give::<Inventory>(peer, &()).await?;
    let devices = give::<Devices>(peer, &()).await?;
    assert_eq!(inventory.devices, devices);
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].interface, "test-wifi");
    let connections = give::<Connections>(peer, &()).await?;
    assert_eq!(inventory.connections, connections);
    assert_eq!(connections, []);
    let state = give::<State>(peer, &()).await?;
    ensure!(state.primary_connection.is_none(), "{state:?}");

    let hotspot = give::<HotspotCapabilities>(peer, &()).await?;
    ensure!(hotspot.supported, "{hotspot:?}");
    assert_eq!(hotspot.devices.len(), 1);
    ensure!(!give::<HotspotStatus>(peer, &()).await?.active);
    let stopped = give::<StopHotspot>(peer, &()).await?;
    assert_eq!(stopped.status, HotspotStopStatus::Noop);
    assert_eq!(give::<VpnList>(peer, &()).await?, []);
    assert_eq!(give::<VpnStatus>(peer, &()).await?.active, []);
    let ended = give::<DisconnectVpn>(peer, &VpnSelectParams::default()).await?;
    assert_eq!(ended.status, DisconnectStatus::Noop);
    let ended = give::<Disconnect>(peer, &()).await?;
    assert_eq!(ended.status, DisconnectStatus::Noop);
    let secrets = give::<CanAskSecrets>(peer, &()).await?;
    ensure!(!secrets.registered, "nobody took the agent");
    Ok(())
}

async fn connected(peer: &mut Peer) -> Result<()> {
    let status = give::<Status>(peer, &()).await?;
    let status = status.status().context("no status")?;
    ensure!(status.active, "{status:?}");
    assert_eq!(status.active_connection_path.as_deref(), Some(ACTIVE));
    assert_eq!(status.profile.as_ref().context("a profile")?.path, PROFILE);
    let saved = give::<Saved>(peer, &()).await?;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].ssid, "Example");
    let connections = give::<Connections>(peer, &()).await?;
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0].active_connection.as_deref(), Some(ACTIVE));
    let inventory = give::<Inventory>(peer, &()).await?;
    let active = &inventory.active_connections[0];
    assert_eq!(active.state_name, ActiveState::Activated);
    let which = BandStatusParams {
        path: PROFILE.parse()?,
    };
    let band = give::<BandStatus>(peer, &which).await?;
    assert_eq!(band.current, WifiBand::Ghz5);
    assert_eq!(band.available, [WifiBand::Ghz2_4, WifiBand::Ghz5]);
    Ok(())
}

/// Everything that can be asked about the one saved profile, and how it ends.
#[test]
fn the_saved_profile() -> Result<()> {
    session(
        concat!(module_path!(), "::the_saved_profile"),
        with([Outcome::Connected]),
        async |session| {
            let mut peer = session.peer().await?;
            connect(&mut peer).await?;
            let path = || PROFILE.parse().unwrap();
            let mut ask = async |operation| give::<Profile>(&mut peer, &operation).await;
            let details = ask(Operation::Details { path: path() }).await?;
            let ProfileReply::Details(details) = details else {
                anyhow::bail!("{details:?}");
            };
            assert_eq!((&*details.path, &*details.ssid), (PROFILE, "Example"));
            let shared = ask(Operation::Share { path: path() }).await?;
            let ProfileReply::Share(shared) = shared else {
                anyhow::bail!("{shared:?}");
            };
            assert_eq!(shared.status, ShareStatus::Ok);
            let code = shared.qr_payload.context("no code")?;
            assert_eq!(code.reveal_secret(), "WIFI:T:nopass;S:Example;;");
            let secret = ask(Operation::RevealSecret { path: path() }).await?;
            let ProfileReply::Secret(secret) = secret else {
                anyhow::bail!("{secret:?}");
            };
            ensure!(!secret.available && secret.primary().is_none());

            let enabled = false;
            let changes = [
                Operation::SetAutoconnect {
                    path: path(),
                    enabled,
                },
                Operation::SetSendHostname {
                    path: path(),
                    enabled,
                },
                Operation::SetMacRandomization {
                    path: path(),
                    randomized: true,
                },
                Operation::SetRemember {
                    path: path(),
                    enabled: true,
                },
            ];
            for change in changes {
                let done = ask(change).await?;
                ensure!(matches!(done, ProfileReply::Done { .. }), "{done:?}");
            }
            let details = ask(Operation::Details { path: path() }).await?;
            let ProfileReply::Details(details) = details else {
                anyhow::bail!("{details:?}");
            };
            ensure!(
                !details.autoconnect && !details.send_hostname,
                "{details:?}"
            );
            let settings = Box::new(WifiProfileUpdate {
                autoconnect: true,
                expected_version: Some(details.version),
                ..plain_update()
            });
            let done = ask(Operation::Update {
                path: path(),
                settings,
            });
            ensure!(matches!(done.await?, ProfileReply::Done { .. }));

            let forget = |request_id: &str| Operation::Forget {
                request_id: request_id.into(),
                key: None,
                target: Some(Box::new(open_network())),
            };
            for (id, status) in [
                ("once", ForgetStatus::Forgotten),
                ("twice", ForgetStatus::NotSaved),
            ] {
                let gone = ask(forget(id)).await?;
                let ProfileReply::Forgotten(gone) = gone else {
                    anyhow::bail!("{gone:?}");
                };
                assert_eq!((gone.request_id.as_str(), gone.status), (id, status));
            }
            assert_eq!(session.state().deleted, 1);
            Ok(())
        },
    )
}

/// The least that an update has to have.
pub(super) fn plain_update() -> WifiProfileUpdate {
    let mut settings = WifiProfileUpdate {
        metered: "auto".into(),
        mac_address_policy: "default".into(),
        ..WifiProfileUpdate::default()
    };
    settings.ipv4.method = Some("auto".into());
    settings.ipv6.method = Some("auto".into());
    settings
}

/// The interface, the class and the type of a record, and its bytes.
type Found = (i32, u16, u16, Vec<u8>);

/// It is there, and has nothing to tell.
pub(super) struct Resolver;
#[zbus::interface(name = "org.freedesktop.resolve1.Manager")]
impl Resolver {
    fn resolve_record(
        &self,
        _interface: i32,
        _name: &str,
        _class: u16,
        _type: u16,
        _flags: u64,
    ) -> (Vec<Found>, u64) {
        (Vec::new(), 0)
    }
}

#[test]
fn radios_codes_and_services() -> Result<()> {
    session(
        concat!(module_path!(), "::radios_codes_and_services"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let (off, on) = (
                SetEnabledParams { enabled: false },
                SetEnabledParams { enabled: true },
            );
            let wwan = give::<SetWwanEnabled>(&mut peer, &on).await?;
            ensure!(wwan.radios.wwan_enabled, "{wwan:?}");
            ensure!(!give::<SetEnabled>(&mut peer, &off).await?.enabled);
            ensure!(give::<SetEnabled>(&mut peer, &on).await?.enabled);
            let radios = give::<SetAirplaneMode>(&mut peer, &on).await?.radios;
            ensure!(radios.airplane_mode && !radios.wireless_enabled && !radios.wwan_enabled);
            // What was on before is on again.
            let radios = give::<SetAirplaneMode>(&mut peer, &off).await?.radios;
            ensure!(!radios.airplane_mode && radios.wireless_enabled && radios.wwan_enabled);

            let code = "WIFI:T:WPA;S:Example;P:synthetic-passphrase;;";
            let payload = QrPayloadParams {
                payload: Secret::new(code.into()),
            };
            let parsed = give::<ParseQr>(&mut peer, &payload).await?;
            assert_eq!((&*parsed.ssid, parsed.auth), ("Example", WifiQrAuth::Wpa));
            ensure!(parsed.has_password);
            let image = give::<RenderQr>(&mut peer, &payload).await?;
            let password = image.password.context("no password")?;
            assert_eq!(password.reveal_secret(), "synthetic-passphrase");
            ensure!(image.qr_svg.reveal_secret().contains("<svg"));

            let bus = session.fake.peer.server.inner();
            let server = bus.object_server();
            server.at("/org/freedesktop/resolve1", Resolver).await?;
            bus.request_name("org.freedesktop.resolve1").await?;
            let which = DiscoveryServicesParams {
                service_type: "_googlecast._tcp".into(),
                name: None,
                interface_index: None,
                family: AddressFamily::Any,
            };
            let found = give::<DiscoverServices>(&mut peer, &which).await?;
            assert_eq!(found.service_type, which.service_type);
            ensure!(found.services.is_empty() && found.warnings.is_empty());
            Ok(())
        },
    )
}

/// A watch has the whole state at once, and then what changes. Another connection has the
/// same, and the same numbers.
#[test]
fn watches_begin_with_how_things_are() -> Result<()> {
    session(
        concat!(module_path!(), "::watches_begin_with_how_things_are"),
        with([Outcome::Connected]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            let mut status = peer.watch::<StatusChanged>(&()).await?;
            let first = status.state().await?;
            ensure!(!first.status().context("no status")?.active);
            let mut networks = peer.watch::<NetworksChanged>(&()).await?;
            let NetworksNews::Changed(all) = networks.state().await? else {
                anyhow::bail!("no networks");
            };
            ensure!(all.initial && all.added.len() == 1, "{all:?}");
            assert_eq!((all.base_revision, all.revision), (None, Revision::FIRST));
            let mut reach = peer.watch::<ConnectivityChanged>(&()).await?;
            let reached = reach.state().await?.context("no connectivity")?;
            assert_eq!(reached.state, ConnectivityState::Unknown);
            // Nobody asks the internet for a watch.
            assert_eq!(session.state().connectivity_checks, 0);
            let mut inventory = peer.watch::<InventoryChanged>(&()).await?;
            let before = inventory.state().await?.context("no inventory")?;
            assert_eq!(before.active_connections, []);
            let mut health = peer.watch::<Health>(&()).await?;
            assert_eq!(health.state().await?, HealthNews::Listening);
            let mut secrets = peer.watch::<Secrets>(&()).await?;
            let asked = secrets.state().await?;
            assert_eq!(asked, SecretEvent::Watching { open: Vec::new() });
            // A read and a watch of somebody else are of the same publication.
            assert_eq!(give::<Status>(&mut other, &()).await?.at, first.at);
            let mut theirs = other.watch::<StatusChanged>(&()).await?;
            assert_eq!(theirs.state().await?.at, first.at);

            connect(&mut other).await?;
            let now = status
                .until(|state| state.status().is_some_and(|status| status.active))
                .await?;
            assert_eq!(now.at.epoch, first.at.epoch);
            ensure!(now.at.revision > first.at.revision);
            let changed = |state: &Option<_>| matches!(state, Some(now) if *now != before);
            let now = inventory.until(changed).await?.context("no inventory")?;
            assert_eq!(now.active_connections.len(), 1);
            let news = networks
                .until(|news| matches!(news, NetworksNews::Changed(delta) if !delta.initial))
                .await?;
            let NetworksNews::Changed(delta) = news else {
                anyhow::bail!("{news:?}");
            };
            assert_eq!(delta.base_revision, Some(all.revision));
            assert_eq!(Some(delta.revision), all.revision.next());
            assert_eq!(delta.epoch, all.epoch);
            for stopped in [peer.stop(status).await, peer.stop(networks).await] {
                stopped?;
            }
            give::<Status>(&mut peer, &()).await?;
            Ok(())
        },
    )
}

#[test]
fn a_change_that_has_a_reason_is_told() -> Result<()> {
    session(
        concat!(module_path!(), "::a_change_that_has_a_reason_is_told"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut health = peer.watch::<Health>(&()).await?;
            assert_eq!(health.state().await?, HealthNews::Listening);
            let mut next = async || match health.state().await? {
                HealthNews::Changed(event) => Ok(event),
                news @ HealthNews::Listening => anyhow::bail!("{news:?}"),
            };
            let failed = (120_u32, 60_u32, 7_u32);
            session
                .emit(DEVICE, "Device", "StateChanged", &failed)
                .await?;
            let event = next().await?;
            assert_eq!(event.device_path.as_deref(), Some(DEVICE));
            let ended = (4_u32, 2_u32);
            session
                .emit(ACTIVE, "Connection.Active", "StateChanged", &ended)
                .await?;
            let event = next().await?;
            assert_eq!(event.active_connection_path.as_deref(), Some(ACTIVE));
            let ended = (6_u32, 9_u32);
            session
                .emit(ACTIVE, "VPN.Connection", "VpnStateChanged", &ended)
                .await?;
            next().await?;
            Ok(())
        },
    )
}

/// The read that repairs what no signal told, and the one that asks the internet.
#[test]
fn a_read_finds_what_no_signal_told() -> Result<()> {
    session(
        concat!(module_path!(), "::a_read_finds_what_no_signal_told"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let first = give::<Status>(&mut peer, &()).await?;
            ensure!(!first.status().context("no status")?.active);
            session.state().current = Some(Outcome::Connected);
            let now = give::<Status>(&mut peer, &()).await?;
            ensure!(now.status().context("no status")?.active);
            assert_eq!(now.at.epoch, first.at.epoch);
            ensure!(now.at.revision > first.at.revision);
            assert_eq!(session.state().connectivity_checks, 0);
            give::<Connectivity>(&mut peer, &()).await?;
            assert_eq!(session.state().connectivity_checks, 1);

            // Without a NetworkManager it is not inactive but unknown, and a watch hears it.
            let mut status = peer.watch::<StatusChanged>(&()).await?;
            status.state().await?;
            session.fake.peer.server.inner().clone().close().await?;
            let unknown = status.until(|state| state.status().is_none()).await?;
            ensure!(unknown.at.revision > now.at.revision, "{unknown:?}");
            assert_eq!(unknown.at.epoch, now.at.epoch);
            assert_eq!(give::<Status>(&mut peer, &()).await?, unknown);
            let state = session.state();
            ensure!(state.activations.is_empty() && state.deactivated.is_empty());
            assert_eq!(state.secret_probes, 0);
            Ok(())
        },
    )
}

/// What `until` is for elsewhere: the agent is registered some time after the start.
#[test]
fn the_agent_is_registered_once_networkmanager_takes_it() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::the_agent_is_registered_once_networkmanager_takes_it"
        ),
        |bus| {
            let fake = with([])(bus)?;
            fake.take_agents()?;
            Ok(fake)
        },
        async |session| {
            until("the agent", || session.state().agent.is_some()).await?;
            let mut peer = session.peer().await?;
            loop {
                let now = give::<CanAskSecrets>(&mut peer, &()).await?;
                if now.registered {
                    assert_eq!(now.storage.provider, "networkmanager");
                    return Ok(());
                }
            }
        },
    )
}
