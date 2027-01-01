use crate::auth::Credentials;
use crate::error::{
    DomainError, ErrorCodeExt, ErrorOperation, ErrorReport, FieldName, Rule, best_effort,
    cancellation_requested, check_cancellation, ensure_domain, field_name, operation_result,
};
use crate::model::{
    AccessPoint, ActiveConnectionSelector, AttemptStatus, ConnectAttemptSummary,
    ConnectCandidateInfo, ConnectFailureReason, ConnectPhase, ConnectResult, ConnectResultExt,
    ConnectTargetIdentity, ConnectTargetIdentityExt, ConnectivityStatus, DisconnectResult,
    DisconnectStatus, HotspotCapabilities, HotspotStartResult, HotspotStatus, HotspotStopResult,
    InterfaceName, NetworkConnectionSummary, NetworkDeactivateResult, NetworkDeviceSummary,
    NetworkEntry, NetworkInventory, NetworkSnapshotMetadata, NetworkSnapshotMetadataExt,
    NetworkSnapshotSource, NetworkStateSummary, ProfileActivationResult, ProfileSelector,
    RadioPowerResult, SSID_LENGTH, SavedWifiConnection, ScanRequestOptions, VpnActivationResult,
    VpnDisconnectResult, VpnProfileSummary, VpnSelector, VpnStatus, WifiBand, WifiBandExt,
    WifiBandSelectionResult, WifiBandStatus, WifiConnectTarget, WifiConnectTargetExt,
    WifiPowerResult, WifiProfileDetails, WifiStatus, connect_target_for_network,
    connect_target_for_network_access_point, connect_target_for_network_key, validate_ssid_bytes,
};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::generated::{REQUEST_TIMEOUT_MAX, SCAN_DEFAULT_TIMEOUT};
use crate::nm::{HotspotRequest, Nm};
use crate::{cache, connect};
use anyhow::Result;
use nm_api::params::{NetworksParams, ProfileOperationParams};
use nm_api::replies::{NetworksReply, ProfileReply};

/// Transport-neutral operations layer; boundaries only translate requests and results.
pub(crate) struct Application<'a> {
    nm: &'a Nm,
    background_scans: Option<&'a dyn BackgroundScanScheduler>,
}

impl<'a> Application<'a> {
    pub(crate) fn new(nm: &'a Nm) -> Self {
        Self {
            nm,
            background_scans: None,
        }
    }

    pub(crate) fn with_background_scans(
        mut self,
        scheduler: &'a dyn BackgroundScanScheduler,
    ) -> Self {
        self.background_scans = Some(scheduler);
        self
    }

    pub(crate) fn status(&self) -> Result<WifiStatus> {
        let status = self.status_snapshot()?;
        self.persist_status(&status);
        Ok(status)
    }

    pub(crate) fn status_snapshot(&self) -> Result<WifiStatus> {
        operation_result(ErrorOperation::Status, self.nm.wifi_status())
    }

    pub(crate) fn persist_status(&self, status: &WifiStatus) {
        best_effort("failed to cache active Wi-Fi status", || {
            self.nm.cache().cache_connected_network_status(status)
        });
    }

    pub(crate) fn connectivity(&self) -> Result<ConnectivityStatus> {
        operation_result(ErrorOperation::Connectivity, self.nm.connectivity_check())
    }

    pub(crate) fn discover_services(
        &self,
        query: &crate::discovery::ServiceQuery,
    ) -> Result<crate::model::DiscoverySnapshot> {
        operation_result(
            ErrorOperation::Discovery,
            // Discovery runs on a daemon blocking worker with the Tokio timer
            // driver active; keep the D-Bus requests cancellable at the deadline.
            futures::executor::block_on(crate::discovery::resolve_services(
                self.nm.connection().inner().clone(),
                query,
            )),
        )
    }

    pub(crate) fn hotspot_capabilities(&self) -> Result<HotspotCapabilities> {
        operation_result(
            ErrorOperation::HotspotOperation,
            self.nm.hotspot_capabilities(),
        )
    }

    pub(crate) fn hotspot_status(&self) -> Result<HotspotStatus> {
        operation_result(ErrorOperation::HotspotOperation, self.nm.hotspot_status())
    }

    pub(crate) fn start_hotspot(
        &self,
        request: &HotspotRequest,
        cancellation: Option<&AtomicBool>,
    ) -> Result<HotspotStartResult> {
        operation_result(
            ErrorOperation::HotspotOperation,
            self.nm.start_hotspot(request, cancellation),
        )
    }

    pub(crate) fn stop_hotspot(&self) -> Result<HotspotStopResult> {
        operation_result(ErrorOperation::HotspotOperation, self.nm.stop_hotspot())
    }

    pub(crate) fn vpn_profiles(&self) -> Result<Vec<VpnProfileSummary>> {
        operation_result(ErrorOperation::VpnOperation, self.nm.vpn_profiles())
    }

    pub(crate) fn vpn_status(&self) -> Result<VpnStatus> {
        operation_result(ErrorOperation::VpnOperation, self.nm.vpn_status())
    }

    pub(crate) fn connect_vpn(
        &self,
        selector: &VpnSelector,
        timeout: Duration,
        cancellation: Option<&AtomicBool>,
    ) -> Result<VpnActivationResult> {
        operation_result(
            ErrorOperation::VpnOperation,
            self.nm.activate_vpn(selector, timeout, cancellation),
        )
    }

    pub(crate) fn disconnect_vpn(&self, selector: &VpnSelector) -> Result<VpnDisconnectResult> {
        operation_result(
            ErrorOperation::VpnOperation,
            self.nm.deactivate_vpn(selector),
        )
    }

    pub(crate) fn network_inventory(&self) -> Result<NetworkInventory> {
        operation_result(ErrorOperation::Inventory, self.nm.network_inventory())
    }

    pub(crate) fn network_devices(&self) -> Result<Vec<NetworkDeviceSummary>> {
        operation_result(ErrorOperation::Inventory, self.nm.network_devices())
    }

    pub(crate) fn network_connections(&self) -> Result<Vec<NetworkConnectionSummary>> {
        operation_result(ErrorOperation::Inventory, self.nm.network_connections())
    }

    pub(crate) fn network_state(&self) -> Result<NetworkStateSummary> {
        operation_result(ErrorOperation::Inventory, self.nm.network_state())
    }

    pub(crate) fn activate_network_profile(
        &self,
        selector: &ProfileSelector,
    ) -> Result<ProfileActivationResult> {
        operation_result(
            ErrorOperation::Connect,
            self.nm.activate_network_profile(selector),
        )
    }

    pub(crate) fn deactivate_network_connection(
        &self,
        selector: &ActiveConnectionSelector,
    ) -> Result<NetworkDeactivateResult> {
        operation_result(
            ErrorOperation::Disconnect,
            self.nm.deactivate_network_connection(selector),
        )
    }

    pub(crate) fn band_status(&self, path: &str) -> Result<WifiBandStatus> {
        operation_result(
            ErrorOperation::BandOperation,
            self.nm.wifi_band_status(path),
        )
    }

    pub(crate) fn select_band(
        &self,
        path: &str,
        band: WifiBand,
        cancellation: Option<&AtomicBool>,
    ) -> Result<WifiBandSelectionResult> {
        operation_result(
            ErrorOperation::BandOperation,
            self.nm.select_wifi_band(path, band, cancellation),
        )
    }

    pub(crate) fn set_wifi_enabled(&self, enabled: bool) -> Result<WifiPowerResult> {
        operation_result(
            ErrorOperation::Status,
            self.nm.set_wireless_enabled(enabled),
        )
    }

    pub(crate) fn set_wwan_enabled(&self, enabled: bool) -> Result<RadioPowerResult> {
        operation_result(ErrorOperation::Status, self.nm.set_wwan_enabled(enabled))
    }

    pub(crate) fn set_airplane_mode(&self, enabled: bool) -> Result<RadioPowerResult> {
        operation_result(ErrorOperation::Status, self.nm.set_airplane_mode(enabled))
    }

    pub(crate) fn networks(&self, params: &NetworksParams) -> Result<NetworksReply> {
        operation_result(
            ErrorOperation::Networks,
            (|| {
                let request = NetworksRequest::of(params)?;
                let loaded = self.load_networks(&request)?;
                let networks = self.enrich_access_points(loaded.access_points)?;
                Ok(NetworksReply {
                    networks,
                    snapshot: loaded.snapshot,
                })
            })(),
        )
    }

    pub(crate) fn network_snapshot(
        &self,
        access_points: Vec<AccessPoint>,
    ) -> Result<NetworksReply> {
        operation_result(
            ErrorOperation::Networks,
            (|| {
                Ok(NetworksReply {
                    networks: self.enrich_access_points(access_points)?,
                    snapshot: NetworkSnapshotMetadata::live(NetworkSnapshotSource::Scan),
                })
            })(),
        )
    }

    pub(crate) fn scan(
        &self,
        request: ScanRequest,
        cancellation: Option<&AtomicBool>,
        warned: impl FnOnce(&ErrorReport),
    ) -> Result<Vec<AccessPoint>> {
        self.scan_prepared(request.prepare()?, cancellation, warned)
    }

    /// `warned` hears at once that NetworkManager did not scan, when what it knew before is
    /// good enough.
    pub(crate) fn scan_prepared(
        &self,
        request: PreparedScanRequest,
        cancellation: Option<&AtomicBool>,
        warned: impl FnOnce(&ErrorReport),
    ) -> Result<Vec<AccessPoint>> {
        operation_result(
            ErrorOperation::Scan,
            self.scan_prepared_inner(request, cancellation, warned),
        )
    }

    fn scan_prepared_inner(
        &self,
        request: PreparedScanRequest,
        cancellation: Option<&AtomicBool>,
        warned: impl FnOnce(&ErrorReport),
    ) -> Result<Vec<AccessPoint>> {
        check_scan_cancelled(cancellation)?;
        let options = ScanRequestOptions {
            timeout: request.timeout,
            ifname: request.ifname,
            ssid_bytes: request.ssid_bytes,
        };
        if let Some(warning) = self.scan_warning(options, request.strict, cancellation)? {
            warned(&warning);
        }
        check_scan_cancelled(cancellation)?;
        self.finish_scan(request.cache)
    }

    fn scan_warning(
        &self,
        options: ScanRequestOptions,
        strict: bool,
        cancellation: Option<&AtomicBool>,
    ) -> Result<Option<ErrorReport>> {
        let warning = match self.nm.scan_with_options(options, cancellation) {
            Ok(()) => None,
            Err(err) if cancellation_requested(cancellation) => return Err(err),
            Err(err) => {
                let err = ensure_domain(ErrorOperation::Scan, err);
                if strict {
                    return Err(err);
                }
                Some(ErrorReport::from_error(&err, ErrorOperation::Scan))
            }
        };
        Ok(warning)
    }

    fn finish_scan(&self, cache_result: bool) -> Result<Vec<AccessPoint>> {
        let access_points = self.nm.list_all_access_points()?;
        if cache_result {
            self.nm
                .cache()
                .write_live_scan_snapshot(false, &access_points)?;
            self.nm.cache().write_complete(access_points.len())?;
        }
        Ok(access_points)
    }

    pub(crate) fn connect_request_for_key(
        &self,
        key: &str,
        credentials: Credentials,
        enterprise_identity: Option<String>,
    ) -> Result<ConnectRequest> {
        operation_result(
            ErrorOperation::Connect,
            (|| {
                let networks = self
                    .nm
                    .network_entries_for_access_points(self.nm.list_all_access_points()?)?;
                let network = networks.iter().find(|network| network.key == key);
                let (candidate, mut alternatives) =
                    resolve_connect_candidates(network, key, enterprise_identity)?;
                if let Some(network) = network {
                    constrain_alternatives_to_saved_profile(self.nm, network, &mut alternatives);
                }
                let request = ConnectRequest {
                    network_key: Some(key.to_string()),
                    credentials,
                    candidate,
                    alternatives,
                };
                request.validate()?;
                Ok(request)
            })(),
        )
    }

    /// `tell` hears how far it is, and not how it ends: that is what this gives.
    pub(crate) fn connect(
        &self,
        request: &ConnectRequest,
        cancellation: Option<&AtomicBool>,
        tell: impl FnMut(Connecting),
    ) -> Result<ConnectOutcome> {
        operation_result(
            ErrorOperation::Connect,
            self.connect_inner(request, cancellation, tell),
        )
    }

    fn connect_inner(
        &self,
        request: &ConnectRequest,
        cancellation: Option<&AtomicBool>,
        mut tell: impl FnMut(Connecting),
    ) -> Result<ConnectOutcome> {
        tell(Connecting::of(ConnectPhase::Starting));
        if cancellation_requested(cancellation) {
            return Ok(ConnectOutcome::Cancelled);
        }
        // A network-key request represents a roaming-compatible AP group. Try
        // at most one alternate candidate; explicit legacy BSSID/AP requests
        // remain strict and therefore contain no alternatives.
        let mut alternative = request.alternatives.first();
        let total = 1 + usize::from(alternative.is_some());
        let mut attempts = Vec::with_capacity(total);
        let mut candidate = &request.candidate;
        let mut attempt = 1;
        loop {
            let candidate_info = candidate.info(attempt, total);
            let trying = |phase| Connecting {
                phase,
                candidate: Some(candidate_info.clone()),
                previous_reason: None,
            };
            tell(trying(ConnectPhase::TryingAccessPoint));
            let started_at = Instant::now();
            let result = self.run_connect_candidate(
                request,
                candidate,
                total == 1,
                cancellation,
                &mut |phase| tell(trying(phase)),
            );

            if cancellation_requested(cancellation) {
                return Ok(ConnectOutcome::Cancelled);
            }
            let error = match result {
                Ok(result) => {
                    return Ok(self.successful_connect_outcome(
                        result,
                        candidate_info,
                        started_at,
                        attempts,
                    ));
                }
                Err(error) => error,
            };
            let report = ErrorReport::from_error(&error, ErrorOperation::Connect);
            if report.code == crate::error::ErrorCode::Cancelled {
                return Ok(ConnectOutcome::Cancelled);
            }
            let credential_failure = report.detail("credential_outcome").is_some();
            let reason = record_failed_attempt(&mut attempts, &candidate_info, started_at, report);
            if !credential_failure
                && retryable_candidate_failure(reason)
                && let Some(next) = alternative.take()
            {
                tell(Connecting {
                    phase: ConnectPhase::RetryingAlternative,
                    candidate: Some(next.info(2, total)),
                    previous_reason: Some(reason),
                });
                candidate = next;
                attempt += 1;
                continue;
            }
            let publish = total > 1;
            return Ok(failed_connect_outcome(
                self.nm, request, error, attempts, publish,
            ));
        }
    }

    fn run_connect_candidate(
        &self,
        request: &ConnectRequest,
        candidate: &ConnectCandidate,
        publish_failure: bool,
        cancellation: Option<&AtomicBool>,
        progress: &mut dyn FnMut(ConnectPhase),
    ) -> Result<ConnectResult> {
        connect::connect_target(
            self.nm,
            &candidate.target,
            &request.credentials,
            cancellation,
            progress,
            publish_failure,
        )
    }

    fn successful_connect_outcome(
        &self,
        mut result: ConnectResult,
        candidate: ConnectCandidateInfo,
        started_at: Instant,
        mut attempts: Vec<ConnectAttemptSummary>,
    ) -> ConnectOutcome {
        let actual =
            active_candidate_info(self.nm, candidate.attempt, candidate.total).unwrap_or(candidate);
        attempts.push(connect_attempt_summary(
            &actual,
            AttemptStatus::Connected,
            None,
            started_at,
            result.message.clone(),
        ));
        result.fallback_used = actual.attempt > 1;
        result.attempts = attempts;
        if result.fallback_used {
            result.message = recovery_message(&result.ssid, &result.attempts);
            best_effort("failed to cache recovered Wi-Fi status", || {
                self.nm.cache().write_status("connected", &result.message)
            });
        }
        ConnectOutcome::Succeeded(result)
    }

    pub(crate) fn saved_profiles(&self) -> Result<Vec<SavedWifiConnection>> {
        operation_result(
            ErrorOperation::ProfileOperation,
            self.nm.saved_wifi_connections(),
        )
    }

    pub(crate) fn profile_operation(
        &self,
        operation: ProfileOperationParams,
    ) -> Result<ProfileReply> {
        operation_result(
            ErrorOperation::ProfileOperation,
            self.profile_operation_inner(operation),
        )
    }

    fn profile_operation_inner(&self, operation: ProfileOperationParams) -> Result<ProfileReply> {
        use ProfileOperationParams as Params;
        let message = match operation {
            Params::Details { path } => {
                return self
                    .nm
                    .wifi_profile_details_by_path(path.as_str())
                    .map(|details| ProfileReply::Details(Box::new(details)));
            }
            Params::RevealSecret { path } => {
                return self
                    .nm
                    .wifi_profile_secret_by_path(path.as_str())
                    .map(ProfileReply::Secret);
            }
            Params::Share { path } => {
                return self
                    .nm
                    .wifi_share_payload_by_path(path.as_str())
                    .map(ProfileReply::Share);
            }
            Params::Update { path, settings } => {
                self.nm
                    .update_wifi_profile_by_path(path.as_str(), &settings)?;
                "Saved Wi-Fi profile settings updated"
            }
            Params::Delete { path } => {
                tracing::info!(
                    profile_path = path.as_str(),
                    "deleting saved Wi-Fi profile by explicit path"
                );
                self.nm.delete_connection_by_path(path.as_str())?;
                tracing::info!(
                    profile_path = path.as_str(),
                    "saved Wi-Fi profile deleted by explicit path"
                );
                "Saved Wi-Fi profile deleted"
            }
            // It also ends the connects to the network, and only the daemon knows of those.
            Params::Forget { .. } => {
                return Err(DomainError::internal(
                    ErrorOperation::ProfileOperation,
                    "only the daemon can forget a network",
                )
                .into());
            }
            Params::SetRemember { path, enabled } => self
                .nm
                .set_connection_remember_by_path(path.as_str(), enabled)?,
            Params::SetAutoconnect { path, enabled } => {
                self.nm
                    .set_connection_autoconnect_by_path(path.as_str(), enabled)?;
                "Saved Wi-Fi profile autoconnect updated"
            }
            Params::SetCasting { path, enabled } => {
                self.nm
                    .set_connection_casting_by_path(path.as_str(), enabled)?;
                "Saved Wi-Fi profile Cast discovery updated"
            }
            Params::SetMacRandomization { path, randomized } => {
                self.nm
                    .set_connection_mac_randomization_by_path(path.as_str(), randomized)?;
                "Saved Wi-Fi profile MAC privacy updated"
            }
            Params::SetSendHostname { path, enabled } => {
                self.nm
                    .set_connection_send_hostname_by_path(path.as_str(), enabled)?;
                "Saved Wi-Fi profile DHCP hostname privacy updated"
            }
        };
        Ok(ProfileReply::Done {
            message: message.into(),
        })
    }

    pub(crate) fn disconnect(&self) -> Result<DisconnectResult> {
        let result = operation_result(ErrorOperation::Disconnect, self.nm.disconnect_wifi())?;
        best_effort("failed to clear active Wi-Fi cache", || {
            self.nm.cache().clear_active_connection_cache()
        });
        Ok(result)
    }

    pub(crate) fn disconnect_wifi_for_ssid(&self, ssid: &[u8]) -> Result<DisconnectResult> {
        let result = operation_result(
            ErrorOperation::Disconnect,
            self.nm.disconnect_wifi_for_ssid(ssid),
        )?;
        self.clear_disconnected_cache(&result);
        Ok(result)
    }

    fn clear_disconnected_cache(&self, result: &DisconnectResult) {
        if result.status == DisconnectStatus::Disconnected {
            best_effort("failed to clear active Wi-Fi cache", || {
                self.nm.cache().clear_active_connection_cache()
            });
        }
    }

    fn load_networks(&self, request: &NetworksRequest) -> Result<LoadedNetworks> {
        if let Some(cached) = self.cached_networks(request)? {
            return Ok(cached);
        }
        let networks = self.nm.list_all_access_points()?;
        let refresh_requested = self.schedule_requested_refresh(request, true);
        let mut snapshot = NetworkSnapshotMetadata::live(NetworkSnapshotSource::NetworkManager);
        snapshot.refresh_requested = refresh_requested;
        Ok(LoadedNetworks {
            access_points: networks,
            snapshot,
        })
    }

    fn cached_networks(&self, request: &NetworksRequest) -> Result<Option<LoadedNetworks>> {
        if !request.cached {
            return Ok(None);
        }
        self.read_cached_networks(request)
    }

    fn read_cached_networks(&self, request: &NetworksRequest) -> Result<Option<LoadedNetworks>> {
        match self.nm.cache().read_snapshot()? {
            cache::CacheRead::Available(snapshot) => {
                let mut metadata = snapshot.metadata(false);
                metadata.refresh_requested =
                    self.schedule_requested_refresh(request, metadata.stale);
                Ok(Some(LoadedNetworks {
                    access_points: snapshot.into_networks(),
                    snapshot: metadata,
                }))
            }
            cache::CacheRead::Missing => {
                tracing::debug!("Wi-Fi scan cache is missing");
                Ok(None)
            }
            state => {
                log_unavailable_cache(&state);
                Ok(None)
            }
        }
    }

    fn schedule_requested_refresh(&self, request: &NetworksRequest, refresh_needed: bool) -> bool {
        if !request.refresh_cache {
            return false;
        }
        if !refresh_needed {
            tracing::debug!(
                "skipped background Wi-Fi refresh because the cached snapshot is fresh"
            );
            return false;
        }
        self.schedule_cache_refresh(request.refresh_timeout);
        true
    }

    fn enrich_access_points(&self, access_points: Vec<AccessPoint>) -> Result<Vec<NetworkEntry>> {
        let mut networks = self.nm.network_entries_for_access_points(access_points)?;
        match self.nm.cache().attach_connection_details(&mut networks)? {
            cache::CacheRead::Available(_) => {}
            cache::CacheRead::Missing => {
                tracing::debug!("known-connections cache is missing");
            }
            state => tracing::warn!(
                message = %state.unavailable_message("known-connections cache").unwrap_or_default(),
                "connection details are unavailable"
            ),
        }
        Ok(networks)
    }

    fn schedule_cache_refresh(&self, timeout: Duration) {
        if let Some(scheduler) = self.background_scans {
            scheduler.schedule_scan(timeout);
        } else {
            tracing::warn!("background cache refresh requested without a configured scheduler");
        }
    }
}

pub(crate) trait BackgroundScanScheduler {
    fn schedule_scan(&self, timeout: Duration);
}

#[derive(Debug)]
struct NetworksRequest {
    cached: bool,
    refresh_cache: bool,
    refresh_timeout: Duration,
}

impl NetworksRequest {
    fn of(params: &NetworksParams) -> Result<Self> {
        let refresh_timeout = params
            .refresh_timeout
            .map_or(SCAN_DEFAULT_TIMEOUT, Duration::from_secs);
        validate_request_timeout(
            refresh_timeout,
            ErrorOperation::Networks,
            field_name!("refresh_timeout"),
        )?;
        Ok(Self {
            cached: params.cached,
            refresh_cache: params.refresh_cache,
            refresh_timeout,
        })
    }
}

#[derive(Debug)]
struct LoadedNetworks {
    access_points: Vec<AccessPoint>,
    snapshot: NetworkSnapshotMetadata,
}

#[derive(Debug)]
pub(crate) struct ScanRequest {
    pub(crate) timeout: Duration,
    pub(crate) strict: bool,
    pub(crate) cache: bool,
    pub(crate) ifname: Option<InterfaceName>,
    pub(crate) ssids: Vec<String>,
}

impl ScanRequest {
    pub(crate) fn prepare(self) -> Result<PreparedScanRequest> {
        validate_request_timeout(self.timeout, ErrorOperation::Scan, field_name!("timeout"))?;
        Ok(PreparedScanRequest {
            timeout: self.timeout,
            strict: self.strict,
            cache: self.cache,
            ifname: self.ifname,
            ssid_bytes: validated_ssids(self.ssids)?,
        })
    }
}

#[derive(Debug)]
pub(crate) struct PreparedScanRequest {
    timeout: Duration,
    strict: bool,
    cache: bool,
    ifname: Option<InterfaceName>,
    ssid_bytes: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectCandidate {
    pub(crate) target: WifiConnectTarget,
    pub(crate) band: Option<String>,
    pub(crate) channel: Option<u32>,
    pub(crate) strength: Option<u8>,
}

impl ConnectCandidate {
    fn from_access_point(target: WifiConnectTarget, access_point: &AccessPoint) -> Self {
        Self {
            target,
            band: (!access_point.band.is_empty()).then(|| access_point.band.clone()),
            channel: (access_point.channel != 0).then_some(access_point.channel),
            strength: Some(access_point.strength),
        }
    }

    fn from_target(target: WifiConnectTarget) -> Self {
        Self {
            target,
            band: None,
            channel: None,
            strength: None,
        }
    }

    fn info(&self, attempt: usize, total: usize) -> ConnectCandidateInfo {
        ConnectCandidateInfo {
            attempt,
            total,
            bssid: self
                .target
                .bssid
                .as_ref()
                .map(|value| value.as_str().to_string()),
            band: self.band.clone(),
            channel: self.channel,
            strength: self.strength,
        }
    }
}

pub(crate) struct ConnectRequest {
    pub(crate) network_key: Option<String>,
    pub(crate) credentials: Credentials,
    pub(crate) candidate: ConnectCandidate,
    pub(crate) alternatives: Vec<ConnectCandidate>,
}

impl ConnectRequest {
    pub(crate) fn single(target: WifiConnectTarget, credentials: Credentials) -> Self {
        Self {
            network_key: None,
            credentials,
            candidate: ConnectCandidate::from_target(target),
            alternatives: Vec::new(),
        }
    }

    pub(crate) fn identity(&self) -> ConnectTargetIdentity {
        ConnectTargetIdentity::from_target(&self.candidate.target, self.network_key.as_deref())
    }

    pub(crate) fn validate(&self) -> Result<()> {
        self.candidate.target.validate(ErrorOperation::Connect)
    }
}

/// How far a connect is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Connecting {
    pub(crate) phase: ConnectPhase,
    pub(crate) candidate: Option<ConnectCandidateInfo>,
    pub(crate) previous_reason: Option<ConnectFailureReason>,
}

impl Connecting {
    const fn of(phase: ConnectPhase) -> Self {
        Self {
            phase,
            candidate: None,
            previous_reason: None,
        }
    }
}

#[derive(Debug)]
pub(crate) enum ConnectOutcome {
    Succeeded(ConnectResult),
    Failed {
        result: ConnectResult,
        error: ErrorReport,
    },
    Cancelled,
}

fn validate_request_timeout(
    timeout: Duration,
    operation: ErrorOperation,
    field: FieldName,
) -> Result<()> {
    if timeout.is_zero() || timeout > REQUEST_TIMEOUT_MAX {
        let most = REQUEST_TIMEOUT_MAX.as_secs();
        let rule = Rule::Range {
            least: 1,
            most: most.cast_signed(),
        };
        let message = format!("the time must be between 1 and {most} seconds");
        return Err(DomainError::validation(operation, field, rule, message).into());
    }
    Ok(())
}

fn validated_ssids(ssids: Vec<String>) -> Result<Vec<Vec<u8>>> {
    ssids
        .into_iter()
        .map(|ssid| {
            let bytes = ssid.into_bytes();
            validate_ssid_bytes(&bytes).map_err(|error| {
                let (operation, field) = (ErrorOperation::Scan, field_name!("ssids"));
                DomainError::validation(operation, field, SSID_LENGTH, &error).with_cause(error)
            })?;
            Ok(bytes)
        })
        .collect()
}

fn connect_error(target: &WifiConnectTarget, error: &ErrorReport) -> ConnectResult {
    ConnectResult::failed(
        target.ssid.to_string(),
        error
            .code
            .connect_reason()
            .unwrap_or(crate::model::ConnectFailureReason::Unknown),
        error.message.clone(),
    )
}

fn check_scan_cancelled(cancellation: Option<&AtomicBool>) -> Result<()> {
    check_cancellation(cancellation, ErrorOperation::Scan, "Wi-Fi scan cancelled")
}

fn retryable_candidate_failure(reason: ConnectFailureReason) -> bool {
    matches!(
        reason,
        ConnectFailureReason::DhcpFailed
            | ConnectFailureReason::NotFound
            | ConnectFailureReason::Timeout
            | ConnectFailureReason::ActivationFailed
    )
}

fn connect_attempt_summary(
    candidate: &ConnectCandidateInfo,
    status: AttemptStatus,
    reason: Option<ConnectFailureReason>,
    started_at: Instant,
    message: String,
) -> ConnectAttemptSummary {
    ConnectAttemptSummary {
        attempt: candidate.attempt,
        status,
        reason,
        bssid: candidate.bssid.clone(),
        band: candidate.band.clone(),
        channel: candidate.channel,
        duration_ms: crate::deadline::duration_ms(started_at.elapsed()),
        message,
    }
}

fn record_failed_attempt(
    attempts: &mut Vec<ConnectAttemptSummary>,
    candidate: &ConnectCandidateInfo,
    started_at: Instant,
    report: ErrorReport,
) -> ConnectFailureReason {
    let reason = report
        .code
        .connect_reason()
        .unwrap_or(ConnectFailureReason::Unknown);
    attempts.push(connect_attempt_summary(
        candidate,
        AttemptStatus::Failed,
        Some(reason),
        started_at,
        report.message,
    ));
    reason
}

fn failed_connect_outcome(
    nm: &Nm,
    request: &ConnectRequest,
    error: anyhow::Error,
    attempts: Vec<ConnectAttemptSummary>,
    publish_failure: bool,
) -> ConnectOutcome {
    if publish_failure {
        connect::publish_final_connect_failure(nm, &request.candidate.target, &error);
    }
    let error = ErrorReport::from_error(&error, ErrorOperation::Connect);
    let mut result = connect_error(&request.candidate.target, &error);
    result.fallback_used = attempts.len() > 1;
    result.attempts = attempts;
    ConnectOutcome::Failed { result, error }
}

fn active_candidate_info(nm: &Nm, attempt: usize, total: usize) -> Option<ConnectCandidateInfo> {
    let access_point = nm.wifi_status().ok()?.access_point?;
    Some(ConnectCandidateInfo {
        attempt,
        total,
        bssid: (!access_point.bssid.is_empty()).then_some(access_point.bssid),
        band: (!access_point.band.is_empty()).then_some(access_point.band),
        channel: (access_point.channel != 0).then_some(access_point.channel),
        strength: Some(access_point.strength),
    })
}

fn recovery_message(ssid: &str, attempts: &[ConnectAttemptSummary]) -> String {
    let failed_band = attempts
        .iter()
        .find(|attempt| attempt.status == AttemptStatus::Failed)
        .and_then(|attempt| attempt.band.as_deref())
        .unwrap_or("first access point");
    let connected_band = attempts
        .last()
        .and_then(|attempt| attempt.band.as_deref())
        .unwrap_or("alternate access point");
    format!("Connected to {ssid} on {connected_band} after {failed_band} failed")
}

fn log_unavailable_cache<T>(state: &cache::CacheRead<T>) {
    tracing::warn!(
        message = %state.unavailable_message("Wi-Fi scan cache").unwrap_or_default(),
        "Wi-Fi scan cache is unavailable"
    );
}

fn resolve_connect_candidates(
    network: Option<&NetworkEntry>,
    key: &str,
    enterprise_identity: Option<String>,
) -> Result<(ConnectCandidate, Vec<ConnectCandidate>)> {
    let Some(network) = network else {
        if !key.contains('|') {
            // A key with nothing but the SSID has no trustworthy group of access points
            // from which to build alternate candidates.
            return Ok((
                ConnectCandidate::from_target(connect_target_for_network_key(
                    ErrorOperation::Connect,
                    key,
                    enterprise_identity,
                )?),
                Vec::new(),
            ));
        }
        return Err(DomainError::not_found(
            ErrorOperation::Connect,
            "selected Wi-Fi network is no longer available; refresh the network list",
        )
        .with_detail("network_key", key)
        .into());
    };

    let target = connect_target_for_network(network, enterprise_identity.clone())?;
    let candidate = ConnectCandidate::from_access_point(target, &network.access_point);
    let alternatives = ranked_alternatives(&network.access_point, &network.access_points)
        .into_iter()
        .map(|access_point| {
            let target = connect_target_for_network_access_point(
                network,
                access_point,
                enterprise_identity.clone(),
            )?;
            Ok(ConnectCandidate::from_access_point(target, access_point))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((candidate, alternatives))
}

/// Selection order is independent of execution: another band first, then
/// strongest signal, then BSSID. Execution still tries at most one alternate.
fn ranked_alternatives<'a>(
    primary: &AccessPoint,
    access_points: &'a [AccessPoint],
) -> Vec<&'a AccessPoint> {
    let mut alternatives = access_points
        .iter()
        .filter(|ap| ap.path != primary.path || !ap.bssid.eq_ignore_ascii_case(&primary.bssid))
        .collect::<Vec<_>>();
    alternatives.sort_by_key(|ap| {
        (
            ap.band == primary.band,
            std::cmp::Reverse(ap.strength),
            &ap.bssid,
        )
    });
    alternatives
}

fn constrain_alternatives_to_saved_profile(
    nm: &Nm,
    network: &NetworkEntry,
    alternatives: &mut Vec<ConnectCandidate>,
) {
    let Some(profile) = network.primary_profile.as_ref() else {
        return;
    };
    let details = match nm.wifi_profile_details_by_path(&profile.path) {
        Ok(details) => details,
        Err(error) => {
            tracing::warn!(
                profile_path = %profile.path,
                error = %crate::error::err_chain(&error),
                "could not inspect saved Wi-Fi profile restrictions; disabling AP fallback"
            );
            alternatives.clear();
            return;
        }
    };
    alternatives.retain(|candidate| candidate_matches_profile_restrictions(candidate, &details));
}

fn candidate_matches_profile_restrictions(
    candidate: &ConnectCandidate,
    profile: &WifiProfileDetails,
) -> bool {
    profile.bssid.as_deref().is_none_or(|bssid| {
        candidate
            .target
            .bssid
            .as_ref()
            .is_some_and(|candidate| candidate.as_str().eq_ignore_ascii_case(bssid))
    }) && (profile.band == WifiBand::Auto
        || candidate
            .band
            .as_deref()
            .and_then(WifiBand::from_frequency_label)
            == Some(profile.band))
        && profile
            .channel
            .is_none_or(|channel| candidate.channel == Some(channel))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::ScanRequest;

    #[test]
    fn scan_ssids_are_validated_once_at_the_application_boundary() {
        let request = |ssids| ScanRequest {
            timeout: Duration::from_secs(1),
            strict: false,
            cache: false,
            ifname: None,
            ssids,
        };
        assert_eq!(
            request(vec!["one".to_string(), "two".to_string()])
                .prepare()
                .unwrap()
                .ssid_bytes,
            vec![b"one".to_vec(), b"two".to_vec()]
        );
        assert!(request(vec![String::new()]).prepare().is_err());
        assert!(request(vec!["x".repeat(33)]).prepare().is_err());

        let excessive = ScanRequest {
            timeout: Duration::from_secs(u64::MAX),
            strict: false,
            cache: false,
            ifname: None,
            ssids: Vec::new(),
        };
        let error = excessive.prepare().unwrap_err();
        let report =
            crate::error::ErrorReport::from_error(&error, crate::error::ErrorOperation::Initialize);
        assert_eq!(report.code, crate::error::ErrorCode::ValidationError);
    }
}
