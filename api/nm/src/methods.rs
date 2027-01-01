//! One declaration binds the types, names, examples and replies of a method. The daemon
//! implements [`Handler`]; a caller names the unit struct of the method.
//!
//! The descriptions and examples are in [`crate::registry`], word for word as the daemon
//! has always listed them. This daemon has no policies: it sets no deadline of its own for
//! a call, and runs calls that read and calls that work in two queues.
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    model::{
        self, ConnectivityStatus, DisconnectResult, DiscoverySnapshot, HotspotStopResult,
        NetworkConnectionSummary, NetworkDeactivateResult, NetworkDeviceSummary,
        NetworkStateSummary, ProfileActivationResult, RadioPowerResult, SavedWifiConnection,
        VpnDisconnectResult, VpnProfileSummary, WifiPowerResult,
    },
    params::{
        ActivateProfileParams, BandSetParams, BandStatusParams, ClaimParams, CompleteParams,
        ConnectTargetParams, DeactivateParams, DiscoveryServicesParams, EmptyParams,
        HotspotStartParams, LogsParams, NetworksParams, PrepareParams, ProfileOperationParams,
        QrConnectParams, QrPayloadParams, RequestStatusParams, ScanParams,
        SecretCapabilitiesParams, SecretProvideParams, SetEnabledParams, StatisticsWatchParams,
        VpnConnectParams, VpnSelectParams,
    },
    registry::{Stream, entry, example},
    replies::{
        LogPage, NetworksReply, PortalClaimed, PortalCompleted, PortalDecision, ProfileReply,
        QrImage, RequestStatus, SecretCapabilities, SecretProvided, Started, StatisticsStarted,
        StatusReading, WifiQr,
    },
};

/// The body of a reply. Most have one field, named by the response key of the method.
pub type Reply = Value;

fn one(key: &str, value: &impl Serialize) -> Reply {
    let mut body = json!({});
    body[key] = json!(value);
    body
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::NmDaemon];
    reply: Reply;
    WifiStatus {
        name: "wifi.status", params: EmptyParams, params_optional: true,
        result: StatusReading, handler: wifi_status,
        reply: |it| one("status", &it), response_key: "status",
        stream: Stream::WifiStatus.as_str(), example: example(Method::WifiStatus), registry: entry(Method::WifiStatus),
    }
    WifiSetEnabled {
        name: "wifi.setEnabled", params: SetEnabledParams,
        result: WifiPowerResult, handler: wifi_set_enabled,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::WifiSetEnabled), registry: entry(Method::WifiSetEnabled),
    }
    RadioSetWwanEnabled {
        name: "radio.setWwanEnabled", params: SetEnabledParams,
        result: RadioPowerResult, handler: radio_set_wwan_enabled,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::RadioSetWwanEnabled), registry: entry(Method::RadioSetWwanEnabled),
    }
    RadioSetAirplaneMode {
        name: "radio.setAirplaneMode", params: SetEnabledParams,
        result: RadioPowerResult, handler: radio_set_airplane_mode,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::RadioSetAirplaneMode), registry: entry(Method::RadioSetAirplaneMode),
    }
    NetworkConnectivity {
        name: "network.connectivity", params: EmptyParams, params_optional: true,
        result: ConnectivityStatus, handler: network_connectivity,
        reply: |it| one("connectivity", &it), response_key: "connectivity",
        stream: Stream::NetworkConnectivity.as_str(), example: example(Method::NetworkConnectivity), registry: entry(Method::NetworkConnectivity),
    }
    NetworkPortalPrepare {
        name: "network.portalPrepare", params: PrepareParams,
        result: PortalDecision, handler: network_portal_prepare,
        reply: |it| one("portal", &it), response_key: "portal",
        example: example(Method::NetworkPortalPrepare), registry: entry(Method::NetworkPortalPrepare),
    }
    NetworkPortalClaim {
        name: "network.portalClaim", params: ClaimParams,
        result: PortalClaimed, handler: network_portal_claim,
        reply: |it| one("portal", &it), response_key: "portal",
        example: example(Method::NetworkPortalClaim), registry: entry(Method::NetworkPortalClaim),
    }
    NetworkPortalComplete {
        name: "network.portalComplete", params: CompleteParams,
        result: PortalCompleted, handler: network_portal_complete,
        reply: |it| one("portal", &it), response_key: "portal",
        example: example(Method::NetworkPortalComplete), registry: entry(Method::NetworkPortalComplete),
    }
    NetworkInventory {
        name: "network.inventory", params: EmptyParams, params_optional: true,
        result: model::NetworkInventory, handler: network_inventory,
        reply: |it| one("inventory", &it), response_key: "inventory",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkInventory), registry: entry(Method::NetworkInventory),
    }
    NetworkDevices {
        name: "network.devices", params: EmptyParams, params_optional: true,
        result: Vec<NetworkDeviceSummary>, handler: network_devices,
        reply: |it| one("devices", &it), response_key: "devices",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkDevices), registry: entry(Method::NetworkDevices),
    }
    NetworkConnections {
        name: "network.connections", params: EmptyParams, params_optional: true,
        result: Vec<NetworkConnectionSummary>, handler: network_connections,
        reply: |it| one("connections", &it), response_key: "connections",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkConnections), registry: entry(Method::NetworkConnections),
    }
    NetworkState {
        name: "network.status", params: EmptyParams, params_optional: true,
        result: NetworkStateSummary, handler: network_state,
        reply: |it| one("network", &it), response_key: "network",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkState), registry: entry(Method::NetworkState),
    }
    NetworkActivateProfile {
        name: "network.activateProfile", params: ActivateProfileParams,
        result: ProfileActivationResult, handler: network_activate_profile,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkActivateProfile), registry: entry(Method::NetworkActivateProfile),
    }
    NetworkDeactivate {
        name: "network.deactivate", params: DeactivateParams,
        result: NetworkDeactivateResult, handler: network_deactivate,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::NetworkInventory.as_str(), example: example(Method::NetworkDeactivate), registry: entry(Method::NetworkDeactivate),
    }
    NetworkStatisticsWatch {
        name: "network.statistics.watch", params: StatisticsWatchParams, params_optional: true,
        result: StatisticsStarted, handler: network_statistics_watch,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::NetworkStatistics.as_str(), example: example(Method::NetworkStatisticsWatch), registry: entry(Method::NetworkStatisticsWatch),
    }
    HotspotCapabilities {
        name: "hotspot.capabilities", params: EmptyParams, params_optional: true,
        result: model::HotspotCapabilities, handler: hotspot_capabilities,
        reply: |it| one("hotspot", &it), response_key: "hotspot",
        example: example(Method::HotspotCapabilities), registry: entry(Method::HotspotCapabilities),
    }
    HotspotStatus {
        name: "hotspot.status", params: EmptyParams, params_optional: true,
        result: model::HotspotStatus, handler: hotspot_status,
        reply: |it| one("hotspot", &it), response_key: "hotspot",
        example: example(Method::HotspotStatus), registry: entry(Method::HotspotStatus),
    }
    HotspotStart {
        name: "hotspot.start", params: HotspotStartParams, params_optional: true,
        result: Started, handler: hotspot_start,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::Hotspot.as_str(), example: example(Method::HotspotStart), registry: entry(Method::HotspotStart),
    }
    HotspotStop {
        name: "hotspot.stop", params: EmptyParams, params_optional: true,
        result: HotspotStopResult, handler: hotspot_stop,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::HotspotStop), registry: entry(Method::HotspotStop),
    }
    VpnList {
        name: "vpn.list", params: EmptyParams, params_optional: true,
        result: Vec<VpnProfileSummary>, handler: vpn_list,
        reply: |it| one("vpns", &it), response_key: "vpns",
        example: example(Method::VpnList), registry: entry(Method::VpnList),
    }
    VpnStatus {
        name: "vpn.status", params: EmptyParams, params_optional: true,
        result: model::VpnStatus, handler: vpn_status,
        reply: |it| one("vpn", &it), response_key: "vpn",
        example: example(Method::VpnStatus), registry: entry(Method::VpnStatus),
    }
    VpnConnect {
        name: "vpn.connect", params: VpnConnectParams,
        result: Started, handler: vpn_connect,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::Vpn.as_str(), example: example(Method::VpnConnect), registry: entry(Method::VpnConnect),
    }
    VpnDisconnect {
        name: "vpn.disconnect", params: VpnSelectParams, params_optional: true,
        result: VpnDisconnectResult, handler: vpn_disconnect,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::VpnDisconnect), registry: entry(Method::VpnDisconnect),
    }
    WifiQrParse {
        name: "wifi.qr.parse", params: QrPayloadParams,
        result: WifiQr, handler: wifi_qr_parse,
        reply: |it| one("qr", &it), response_key: "qr",
        example: example(Method::WifiQrParse), registry: entry(Method::WifiQrParse),
    }
    WifiQrRender {
        name: "wifi.qr.render", params: QrPayloadParams,
        result: QrImage, handler: wifi_qr_render,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::WifiQrRender), registry: entry(Method::WifiQrRender),
    }
    WifiQrConnect {
        name: "wifi.qr.connect", params: QrConnectParams,
        result: Started, handler: wifi_qr_connect,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::WifiConnect.as_str(), example: example(Method::WifiQrConnect), registry: entry(Method::WifiQrConnect),
    }
    WifiNetworks {
        name: "wifi.networks", params: NetworksParams, params_optional: true,
        result: NetworksReply, handler: wifi_networks,
        reply: |it| json!(it), response_key: "networks", whole_body: true,
        stream: Stream::WifiNetworks.as_str(), example: example(Method::WifiNetworks), registry: entry(Method::WifiNetworks),
    }
    WifiBandStatus {
        name: "wifi.band.status", params: BandStatusParams,
        result: model::WifiBandStatus, handler: wifi_band_status,
        reply: |it| one("band", &it), response_key: "band",
        example: example(Method::WifiBandStatus), registry: entry(Method::WifiBandStatus),
    }
    WifiBandSet {
        name: "wifi.band.set", params: BandSetParams,
        result: Started, handler: wifi_band_set,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::WifiBand.as_str(), example: example(Method::WifiBandSet), registry: entry(Method::WifiBandSet),
    }
    WifiSaved {
        name: "wifi.saved", params: EmptyParams, params_optional: true,
        result: Vec<SavedWifiConnection>, handler: wifi_saved,
        reply: |it| one("profiles", &it), response_key: "profiles",
        example: example(Method::WifiSaved), registry: entry(Method::WifiSaved),
    }
    WifiScan {
        name: "wifi.scan", params: ScanParams, params_optional: true,
        result: Started, handler: wifi_scan,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::WifiScan.as_str(), example: example(Method::WifiScan), registry: entry(Method::WifiScan),
    }
    WifiConnectTarget {
        name: "wifi.connectTarget", params: ConnectTargetParams,
        result: Started, handler: wifi_connect_target,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::WifiConnect.as_str(), example: example(Method::WifiConnectTarget), registry: entry(Method::WifiConnectTarget),
    }
    WifiDisconnect {
        name: "wifi.disconnect", params: EmptyParams, params_optional: true,
        result: DisconnectResult, handler: wifi_disconnect,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::WifiDisconnect), registry: entry(Method::WifiDisconnect),
    }
    WifiProfileOperation {
        name: "wifi.profile.operation", params: ProfileOperationParams,
        result: ProfileReply, handler: wifi_profile_operation,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::WifiProfileOperation), registry: entry(Method::WifiProfileOperation),
    }
    WifiSecretCapabilities {
        name: "wifi.secret.capabilities", params: SecretCapabilitiesParams, params_optional: true,
        result: SecretCapabilities, handler: wifi_secret_capabilities,
        reply: |it| one("secret_agent", &it), response_key: "secret_agent",
        stream: Stream::WifiSecret.as_str(), example: example(Method::WifiSecretCapabilities), registry: entry(Method::WifiSecretCapabilities),
    }
    WifiSecretProvide {
        name: "wifi.secret.provide", params: SecretProvideParams,
        result: SecretProvided, handler: wifi_secret_provide,
        reply: |it| one("result", &it), response_key: "result",
        stream: Stream::WifiSecret.as_str(), example: example(Method::WifiSecretProvide), registry: entry(Method::WifiSecretProvide),
    }
    DiscoveryServices {
        name: "discovery.services", params: DiscoveryServicesParams,
        result: DiscoverySnapshot, handler: discovery_services,
        reply: |it| one("discovery", &it), response_key: "discovery",
        example: example(Method::DiscoveryServices), registry: entry(Method::DiscoveryServices),
    }
    OperationStatus {
        name: "operation.status", params: RequestStatusParams,
        result: RequestStatus, handler: operation_status,
        reply: |it| one("result", &it), response_key: "result",
        example: example(Method::OperationStatus), registry: entry(Method::OperationStatus),
    }
    DaemonLogs {
        name: "daemon.logs", params: LogsParams, params_optional: true,
        result: LogPage, handler: daemon_logs,
        reply: |it| one("logs", &it), response_key: "logs",
        example: example(Method::DaemonLogs), registry: entry(Method::DaemonLogs),
    }
}
