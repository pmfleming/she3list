//! The daemon's side of `nm-api`: one function for each method.
//!
//! A call runs on a thread that may block, so none of these ever waits as a future.
use std::sync::Arc;

use anyhow::Result;
use nm_api::methods::{Handler, Method};
use nm_api::model;
use nm_api::params::{
    ActivateProfileParams, BandSetParams, BandStatusParams, ClaimParams, CompleteParams,
    ConnectTargetParams, DeactivateParams, DiscoveryServicesParams, EmptyParams,
    HotspotStartParams, LogsParams, NetworksParams, PrepareParams, ProfileOperationParams,
    QrConnectParams, QrPayloadParams, RequestStatusParams, ScanParams, SecretCapabilitiesParams,
    SecretProvideParams, SetEnabledParams, StatisticsWatchParams, VpnConnectParams,
    VpnSelectParams,
};
use nm_api::replies::{
    LogPage, NetworksReply, PortalClaimed, PortalCompleted, PortalDecision, ProfileReply, QrImage,
    RequestStatus, SecretCapabilities, SecretProvided, Started, StatisticsStarted, StatusReading,
    WifiQr,
};
use shelllist_daemon_tokio::EventEmitter;

use crate::application::Application;
use crate::daemon_runtime::DaemonRuntime;
use crate::{
    daemon_band, daemon_connect, daemon_hotspot, daemon_methods, daemon_qr, daemon_scan,
    daemon_secret, daemon_statistics, daemon_vpn, portal,
};

/// One call: where its work runs, and where its events go.
pub(super) struct Calls<'a> {
    pub(super) runtime: &'a Arc<DaemonRuntime>,
    pub(super) emitter: EventEmitter<'static>,
}

impl Calls<'_> {
    fn application<T: Send + 'static>(
        &self,
        method: Method,
        action: impl FnOnce(&Application<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.runtime.call_application(method, action)
    }

    fn events(&self) -> EventEmitter<'static> {
        self.emitter.clone()
    }
}

impl Handler for Calls<'_> {
    type Error = anyhow::Error;

    async fn wifi_status(&self, _: EmptyParams, _: Option<String>) -> Result<StatusReading> {
        self.runtime.call_status()
    }

    async fn wifi_set_enabled(
        &self,
        SetEnabledParams { enabled }: SetEnabledParams,
        _: Option<String>,
    ) -> Result<model::WifiPowerResult> {
        self.application(Method::WifiSetEnabled, move |app| {
            app.set_wifi_enabled(enabled)
        })
    }

    async fn radio_set_wwan_enabled(
        &self,
        SetEnabledParams { enabled }: SetEnabledParams,
        _: Option<String>,
    ) -> Result<model::RadioPowerResult> {
        self.application(Method::RadioSetWwanEnabled, move |app| {
            app.set_wwan_enabled(enabled)
        })
    }

    async fn radio_set_airplane_mode(
        &self,
        SetEnabledParams { enabled }: SetEnabledParams,
        _: Option<String>,
    ) -> Result<model::RadioPowerResult> {
        self.application(Method::RadioSetAirplaneMode, move |app| {
            app.set_airplane_mode(enabled)
        })
    }

    async fn network_connectivity(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::ConnectivityStatus> {
        self.application(Method::NetworkConnectivity, |app| app.connectivity())
    }

    async fn network_portal_prepare(
        &self,
        params: PrepareParams,
        owner: Option<String>,
    ) -> Result<PortalDecision> {
        let result = portal::prepare(self.runtime, owner.as_deref(), params);
        portal::log_refusal("prepare", result)
    }

    async fn network_portal_claim(
        &self,
        params: ClaimParams,
        owner: Option<String>,
    ) -> Result<PortalClaimed> {
        let result = portal::claim(self.runtime, owner.as_deref(), params);
        portal::log_refusal("claim", result)
    }

    async fn network_portal_complete(
        &self,
        params: CompleteParams,
        owner: Option<String>,
    ) -> Result<PortalCompleted> {
        portal::log_refusal(
            "complete",
            portal::complete(self.runtime, owner.as_deref(), params),
        )
    }

    async fn network_inventory(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::NetworkInventory> {
        self.application(Method::NetworkInventory, |app| app.network_inventory())
    }

    async fn network_devices(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<Vec<model::NetworkDeviceSummary>> {
        self.application(Method::NetworkDevices, |app| app.network_devices())
    }

    async fn network_connections(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<Vec<model::NetworkConnectionSummary>> {
        self.application(Method::NetworkConnections, |app| app.network_connections())
    }

    async fn network_state(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::NetworkStateSummary> {
        self.application(Method::NetworkState, |app| app.network_state())
    }

    async fn network_activate_profile(
        &self,
        params: ActivateProfileParams,
        _: Option<String>,
    ) -> Result<model::ProfileActivationResult> {
        daemon_methods::activate_profile(self.runtime, params)
    }

    async fn network_deactivate(
        &self,
        params: DeactivateParams,
        _: Option<String>,
    ) -> Result<model::NetworkDeactivateResult> {
        daemon_methods::deactivate(self.runtime, params)
    }

    async fn network_statistics_watch(
        &self,
        params: StatisticsWatchParams,
        owner: Option<String>,
    ) -> Result<StatisticsStarted> {
        daemon_statistics::start_watch(self.runtime, params, owner, self.events())
    }

    async fn hotspot_capabilities(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::HotspotCapabilities> {
        self.application(Method::HotspotCapabilities, |app| {
            app.hotspot_capabilities()
        })
    }

    async fn hotspot_status(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::HotspotStatus> {
        self.application(Method::HotspotStatus, |app| app.hotspot_status())
    }

    async fn hotspot_start(
        &self,
        params: HotspotStartParams,
        owner: Option<String>,
    ) -> Result<Started> {
        daemon_hotspot::start(self.runtime, params, owner, self.events())
    }

    async fn hotspot_stop(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::HotspotStopResult> {
        self.application(Method::HotspotStop, |app| app.stop_hotspot())
    }

    async fn vpn_list(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<Vec<model::VpnProfileSummary>> {
        self.application(Method::VpnList, |app| app.vpn_profiles())
    }

    async fn vpn_status(&self, _: EmptyParams, _: Option<String>) -> Result<model::VpnStatus> {
        self.application(Method::VpnStatus, |app| app.vpn_status())
    }

    async fn vpn_connect(
        &self,
        params: VpnConnectParams,
        owner: Option<String>,
    ) -> Result<Started> {
        daemon_vpn::start_connect(self.runtime, params, owner, self.events())
    }

    async fn vpn_disconnect(
        &self,
        params: VpnSelectParams,
        _: Option<String>,
    ) -> Result<model::VpnDisconnectResult> {
        daemon_vpn::disconnect(self.runtime, params)
    }

    async fn wifi_qr_parse(&self, params: QrPayloadParams, _: Option<String>) -> Result<WifiQr> {
        daemon_qr::parse(params)
    }

    async fn wifi_qr_render(&self, params: QrPayloadParams, _: Option<String>) -> Result<QrImage> {
        daemon_qr::render(params)
    }

    async fn wifi_qr_connect(
        &self,
        params: QrConnectParams,
        owner: Option<String>,
    ) -> Result<Started> {
        daemon_qr::start_connect(self.runtime, params, owner, self.events())
    }

    async fn wifi_networks(
        &self,
        params: NetworksParams,
        _: Option<String>,
    ) -> Result<NetworksReply> {
        daemon_methods::networks(self.runtime, params)
    }

    async fn wifi_band_status(
        &self,
        params: BandStatusParams,
        _: Option<String>,
    ) -> Result<model::WifiBandStatus> {
        daemon_band::status(self.runtime, params)
    }

    async fn wifi_band_set(&self, params: BandSetParams, owner: Option<String>) -> Result<Started> {
        daemon_band::start_set(self.runtime, params, owner, self.events())
    }

    async fn wifi_saved(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<Vec<model::SavedWifiConnection>> {
        self.application(Method::WifiSaved, |app| app.saved_profiles())
    }

    async fn wifi_scan(&self, params: ScanParams, owner: Option<String>) -> Result<Started> {
        daemon_scan::start_scan(self.runtime, params, owner, self.events())
    }

    async fn wifi_connect_target(
        &self,
        params: ConnectTargetParams,
        owner: Option<String>,
    ) -> Result<Started> {
        daemon_connect::start_connect_target(self.runtime, params, owner, self.events())
    }

    async fn wifi_disconnect(
        &self,
        _: EmptyParams,
        _: Option<String>,
    ) -> Result<model::DisconnectResult> {
        self.application(Method::WifiDisconnect, |app| app.disconnect())
    }

    async fn wifi_profile_operation(
        &self,
        params: ProfileOperationParams,
        _: Option<String>,
    ) -> Result<ProfileReply> {
        daemon_methods::profile_operation(self.runtime, params)
    }

    async fn wifi_secret_capabilities(
        &self,
        _: SecretCapabilitiesParams,
        _: Option<String>,
    ) -> Result<SecretCapabilities> {
        Ok(daemon_secret::capabilities())
    }

    async fn wifi_secret_provide(
        &self,
        params: SecretProvideParams,
        owner: Option<String>,
    ) -> Result<SecretProvided> {
        daemon_secret::provide(owner.as_deref(), params)
    }

    async fn discovery_services(
        &self,
        params: DiscoveryServicesParams,
        _: Option<String>,
    ) -> Result<model::DiscoverySnapshot> {
        daemon_methods::discover_services(self.runtime, params)
    }

    async fn daemon_logs(&self, params: LogsParams, _: Option<String>) -> Result<LogPage> {
        let config = self.runtime.config();
        match &config.logs {
            Some(logs) => logs.read(params),
            None => Err(crate::logging::no_logs(config.log_file.as_deref())),
        }
    }

    async fn operation_status(
        &self,
        params: RequestStatusParams,
        owner: Option<String>,
    ) -> Result<RequestStatus> {
        daemon_methods::request_status(self.runtime, &params, owner.as_deref())
    }
}
