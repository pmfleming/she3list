//! Connections of every type, the radios, how far the connection reaches and its sign-in
//! page, VPNs, the hotspot, and the services of the local network.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use crate::{
    EFFECT, OPERATION, READ,
    events::{HealthNews, HotspotProgress, StatisticsProgress, VpnProgress},
    examples,
    model::{
        self, ConnectivityStatus, DiscoverySnapshot, HotspotStopResult, NetworkConnectionSummary,
        NetworkDeactivateResult, NetworkDeviceSummary, NetworkInventory, NetworkStateSummary,
        ProfileActivationResult, RadioPowerResult, VpnDisconnectResult, VpnProfileSummary,
    },
    params::{
        ActivateProfileParams, AddressFamily, ClaimParams, CompleteParams, DeactivateParams,
        DiscoveryServicesParams, HotspotStartParams, PortalMode, PortalOutcome, PrepareParams,
        SetEnabledParams, StatisticsWatchParams, VpnConnectParams, VpnSelectParams,
    },
    refusals::{NoOperation, NoPortal, Problem},
    replies::{PortalClaimed, PortalCompleted, PortalDecision, Started, StatisticsStarted},
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::NmDaemon];
    table: 1;
    methods {
        /// The radio for mobile data.
        SetWwanEnabled {
            name: "radio.setWwanEnabled", params: SetEnabledParams, result: RadioPowerResult,
            refuses: Problem, handler: radio_set_wwan_enabled, policy: EFFECT,
            example: SetEnabledParams { enabled: true },
        }
        /// Turns all radios off, or on again.
        SetAirplaneMode {
            name: "radio.setAirplaneMode", params: SetEnabledParams, result: RadioPowerResult,
            refuses: Problem, handler: radio_set_airplane_mode, policy: EFFECT,
            example: SetEnabledParams { enabled: true },
        }
        /// How far the connection reaches, and whether a sign-in page stands before it.
        Connectivity {
            name: "network.connectivity", params: (), result: ConnectivityStatus,
            refuses: Problem, handler: network_connectivity, policy: READ, example: (),
            result_example: examples::connectivity(),
        }
        /// Whether the sign-in page of the connection is to be opened now. The daemon opens
        /// nothing: whoever asked does, after [`ClaimPortal`].
        PreparePortal {
            name: "network.portalPrepare", params: PrepareParams, result: PortalDecision,
            refuses: NoPortal, handler: network_portal_prepare, policy: EFFECT,
            example: PrepareParams {
                mode: PortalMode::Manual, connect_request_id: None, fallback: false,
            },
            result_example: examples::portal(),
        }
        /// Takes the page, once, directly before it is opened. The daemon looks again whether
        /// it still belongs to the connection.
        ClaimPortal {
            name: "network.portalClaim", params: ClaimParams, result: PortalClaimed,
            refuses: NoPortal, handler: network_portal_claim, policy: EFFECT,
            example: ClaimParams { launch_id: "opaque-launch-id".into() },
        }
        /// Says what became of it. Whatever it was, an automatic page is not opened again for
        /// this connection.
        CompletePortal {
            name: "network.portalComplete", params: CompleteParams, result: PortalCompleted,
            refuses: NoPortal, handler: network_portal_complete, policy: EFFECT,
            example: CompleteParams {
                launch_id: "opaque-launch-id".into(), outcome: PortalOutcome::Opened,
            },
        }
        /// Devices, saved profiles and active connections, all read at once.
        Inventory {
            name: "network.inventory", params: (), result: NetworkInventory, refuses: Problem,
            handler: network_inventory, policy: READ, example: (),
            result_example: examples::inventory(),
        }
        Devices {
            name: "network.devices", params: (), result: Vec<NetworkDeviceSummary>,
            refuses: Problem, handler: network_devices, policy: READ, example: (),
        }
        Connections {
            name: "network.connections", params: (), result: Vec<NetworkConnectionSummary>,
            refuses: Problem, handler: network_connections, policy: READ, example: (),
        }
        State {
            name: "network.status", params: (), result: NetworkStateSummary, refuses: Problem,
            handler: network_state, policy: READ, example: (),
        }
        /// Connects a saved profile of any type. The answer comes when NetworkManager has
        /// begun, and not when the connection stands.
        ActivateProfile {
            name: "network.activateProfile", params: ActivateProfileParams,
            result: ProfileActivationResult, refuses: Problem,
            handler: network_activate_profile, policy: EFFECT,
            example: ActivateProfileParams {
                uuid: Some("0f6c0000-0000-4000-8000-000000000001".into()),
                ..ActivateProfileParams::default()
            },
        }
        Deactivate {
            name: "network.deactivate", params: DeactivateParams,
            result: NetworkDeactivateResult, refuses: Problem,
            handler: network_deactivate, policy: EFFECT,
            example: DeactivateParams {
                path: Some("/org/freedesktop/NetworkManager/ActiveConnection/1".into()),
                uuid: None,
            },
        }
        /// Reads what a device sent and received, again and again until it is cancelled.
        WatchStatistics {
            name: "network.statistics.watch", params: StatisticsWatchParams,
            result: StatisticsStarted, refuses: Problem, then: Statistics,
            handler: network_statistics_watch, policy: OPERATION,
            example: StatisticsWatchParams {
                device: Some("wlan0".into()), interval_ms: Some(1000),
            },
        }
        /// Whether a hotspot can be started, and why not.
        HotspotCapabilities {
            name: "hotspot.capabilities", params: (), result: model::HotspotCapabilities,
            refuses: Problem, handler: hotspot_capabilities, policy: READ, example: (),
        }
        HotspotStatus {
            name: "hotspot.status", params: (), result: model::HotspotStatus, refuses: Problem,
            handler: hotspot_status, policy: READ, example: (),
            result_example: examples::hotspot(),
        }
        /// Its profile is not saved.
        StartHotspot {
            name: "hotspot.start", params: HotspotStartParams, result: Started,
            refuses: Problem, then: Hotspot, handler: hotspot_start, policy: OPERATION,
            example: HotspotStartParams::default(),
        }
        StopHotspot {
            name: "hotspot.stop", params: (), result: HotspotStopResult, refuses: Problem,
            handler: hotspot_stop, policy: EFFECT, example: (),
        }
        /// Saved VPN and WireGuard profiles.
        VpnList {
            name: "vpn.list", params: (), result: Vec<VpnProfileSummary>, refuses: Problem,
            handler: vpn_list, policy: READ, example: (),
        }
        /// Those that are connected.
        VpnStatus {
            name: "vpn.status", params: (), result: model::VpnStatus, refuses: Problem,
            handler: vpn_status, policy: READ, example: (),
            result_example: examples::vpn(),
        }
        ConnectVpn {
            name: "vpn.connect", params: VpnConnectParams, result: Started, refuses: Problem,
            then: Vpn, handler: vpn_connect, policy: OPERATION,
            example: VpnConnectParams {
                uuid: Some("0a1c0000-0000-4000-8000-000000000001".into()),
                path: None, timeout: Some(45),
            },
        }
        DisconnectVpn {
            name: "vpn.disconnect", params: VpnSelectParams, result: VpnDisconnectResult,
            refuses: Problem, handler: vpn_disconnect, policy: EFFECT,
            example: VpnSelectParams::default(),
        }
        /// Services of one type that announce themselves on the local network.
        DiscoverServices {
            name: "discovery.services", params: DiscoveryServicesParams,
            result: DiscoverySnapshot, refuses: Problem,
            handler: discovery_services, policy: READ,
            example: DiscoveryServicesParams {
                service_type: "_googlecast._tcp".into(), name: None, interface_index: None,
                family: AddressFamily::Any,
            },
        }
    }
    streams {
        /// `None`: it cannot be read now. NetworkManager does not run, or does not answer.
        ConnectivityChanged {
            name: "network.connectivity", state: Option<ConnectivityStatus>,
            handler: network_connectivity_changed, example: Some(examples::connectivity()),
        }
        /// `None` as in [`ConnectivityChanged`].
        InventoryChanged {
            name: "network.inventory", state: Option<NetworkInventory>,
            handler: network_inventory_changed, example: Some(examples::inventory()),
        }
        /// One [`WatchStatistics`], until it is cancelled. The part is its `request_id`.
        Statistics {
            name: "network.statistics", part: String, part_example: "statistics-1".into(),
            state: StatisticsProgress, refuses: NoOperation, handler: network_statistics,
            example: examples::statistics(),
        }
        /// What happens to the connections, with the reason of NetworkManager.
        Health {
            name: "network.health", state: HealthNews, handler: network_health,
            example: examples::health(),
        }
        /// One [`StartHotspot`], from how it is now to its end. The hotspot itself goes on.
        Hotspot {
            name: "hotspot", part: String, part_example: "hotspot-1".into(),
            state: HotspotProgress, refuses: NoOperation, handler: hotspot_starting,
            example: examples::hotspot_started(),
        }
        /// The same for [`ConnectVpn`].
        Vpn {
            name: "vpn", part: String, part_example: "vpn-1".into(), state: VpnProgress,
            refuses: NoOperation, handler: vpn_connecting,
            example: VpnProgress::Activating,
        }
    }
}
