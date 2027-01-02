//! What the daemon does for each method and each stream: from the message to the work and back.
//!
//! The work blocks. So a method waits for a thread of the lane for requests, and whoever asks
//! while that is full is turned away.
use std::sync::Arc;

use anyhow::Result;
use futures::stream;
use nm_api::events::{HealthNews, HotspotProgress, NetworksNews, SecretEvent};
use nm_api::refusals::{NoLogs, NoOperation, NoPortal, NotDelivered, Problem};
use nm_api::replies::{
    LogPage, NetworksReply, Observed, PortalClaimed, PortalCompleted, PortalDecision, ProfileReply,
    QrImage, RequestStatus, SecretCapabilities, SecretProvided, Started, StatisticsStarted, WifiQr,
};
use nm_api::{model, network, operations, params, wifi};
use shelllist_daemon_core::api::{Watch, ended};
use shelllist_daemon_core::socket::{Answer, Ended, Never, NotDone, Refused, Unknown};
use shelllist_daemon_tokio::frames::{Asker, Change, States, new_ticket, refusal};
use shelllist_daemon_tokio::{BlockingLane, LaneError};
use tokio::sync::broadcast::error::RecvError;

use crate::application::Application;
use crate::daemon_runtime::{DaemonRuntime, Progress};
use crate::daemon_status::network_updates::NetworkUpdates;
use crate::error::{ErrorOperation, err_chain, find_domain_error, is_from_dbus, refused};
use crate::{
    daemon_band, daemon_connect, daemon_hotspot, daemon_methods, daemon_qr, daemon_scan,
    daemon_secret, daemon_statistics, daemon_vpn, portal,
};

/// The daemon as its callers meet it.
pub(crate) struct NmDaemon {
    pub(crate) runtime: Arc<DaemonRuntime>,
    pub(crate) requests: BlockingLane,
    /// Cleaning up stays possible while ordinary calls fill their lane.
    pub(crate) controls: BlockingLane,
}

impl NmDaemon {
    async fn on_requests<T: Send + 'static, E>(
        &self,
        work: impl FnOnce(&Arc<DaemonRuntime>) -> T + Send + 'static,
    ) -> Answer<T, E> {
        let runtime = Arc::clone(&self.runtime);
        let done = self.requests.call_async(move || work(&runtime)).await;
        done.map_err(not_called)
    }

    async fn ask<T: Send + 'static>(
        &self,
        operation: ErrorOperation,
        work: impl FnOnce(&Arc<DaemonRuntime>) -> Result<T> + Send + 'static,
    ) -> Answer<T, Problem> {
        let done = self.on_requests(work).await?;
        done.map_err(|error| refused(operation, &error))
    }

    /// For what only reads, and may take its time beside what changes something.
    async fn read<T: Send + 'static>(
        &self,
        operation: ErrorOperation,
        work: impl FnOnce(&Application<'_>) -> Result<T> + Send + 'static,
    ) -> Answer<T, Problem> {
        self.ask(operation, move |runtime| {
            runtime.call_read(operation, move |nm| work(&Application::new(nm)))
        })
        .await
    }

    /// One after the other with everything else that has to be.
    async fn change<T: Send + 'static>(
        &self,
        operation: ErrorOperation,
        work: impl FnOnce(&Application<'_>) -> Result<T> + Send + 'static,
    ) -> Answer<T, Problem> {
        self.ask(operation, move |runtime| {
            runtime.call(operation, move |nm| work(&Application::new(nm)))
        })
        .await
    }

    async fn portal<T: Send + 'static>(
        &self,
        step: &'static str,
        work: impl FnOnce(&DaemonRuntime) -> Result<T> + Send + 'static,
    ) -> Answer<T, NoPortal> {
        let done = self.on_requests(move |runtime| work(runtime)).await?;
        done.map_err(|error| {
            // A refused step explains a sign-in page that never opened.
            tracing::warn!(step, error = %err_chain(&error), "portal launch refused");
            refused_otherwise(ErrorOperation::Connectivity, error, |problem| {
                Some(NoPortal::Network(problem))
            })
        })
    }

    /// An operation from how it is now to its end.
    fn steps<W>(&self, id: &str, asker: &Asker) -> Answer<States<W>, NoOperation>
    where
        W: Watch<Refused = NoOperation, State: Progress + Clone>,
    {
        let told = self.runtime.operations().told(id, asker.caller().id());
        States::of(told.ok_or(Refused::Said(NoOperation::NotKnown))?)
    }
}

fn not_called<E>(error: LaneError) -> Refused<E> {
    match error {
        LaneError::Full => Refused::NotDone(NotDone::Busy),
        LaneError::Closed => Refused::NotDone(NotDone::Stopping),
        LaneError::Panicked => {
            let ticket = new_ticket();
            tracing::error!(ticket, "the work of a method panicked");
            Refused::Unknown(Unknown::Broke { ticket })
        }
    }
}

/// What to answer where a method has refusals of its own. `said` puts a problem of
/// NetworkManager among them, if it has a place there.
fn refused_otherwise<E: Send + Sync + 'static>(
    operation: ErrorOperation,
    error: anyhow::Error,
    said: impl FnOnce(Problem) -> Option<E>,
) -> Refused<E> {
    // What D-Bus says comes as it is; what the method says itself has no place in a domain.
    if find_domain_error(&error).is_none() && !is_from_dbus(&error) {
        return refusal(error);
    }
    match refused(operation, &error) {
        Refused::Said(problem) => match said(problem) {
            Some(why) => Refused::Said(why),
            None => refusal(error),
        },
        Refused::Invalid { field, rule } => Refused::Invalid { field, rule },
        Refused::NotDone(why) => Refused::NotDone(why),
        Refused::Unknown(why) => Refused::Unknown(why),
        Refused::Failed { ticket } => Refused::Failed { ticket },
    }
}

impl wifi::Handler for NmDaemon {
    type Caller = Asker;

    async fn wifi_status(&self, (): (), _: Asker) -> Answer<Observed, Problem> {
        self.ask(ErrorOperation::Status, DaemonRuntime::call_status)
            .await
    }

    async fn wifi_set_enabled(
        &self,
        params: params::SetEnabledParams,
        _: Asker,
    ) -> Answer<model::WifiPowerResult, Problem> {
        self.change(ErrorOperation::Status, move |app| {
            app.set_wifi_enabled(params.enabled)
        })
        .await
    }

    async fn wifi_networks(
        &self,
        params: params::NetworksParams,
        _: Asker,
    ) -> Answer<NetworksReply, Problem> {
        self.ask(ErrorOperation::Networks, |runtime| {
            daemon_methods::networks(runtime, params)
        })
        .await
    }

    async fn wifi_band_status(
        &self,
        params: params::BandStatusParams,
        _: Asker,
    ) -> Answer<model::WifiBandStatus, Problem> {
        self.change(ErrorOperation::BandOperation, move |app| {
            app.band_status(params.path.as_str())
        })
        .await
    }

    async fn wifi_band_set(
        &self,
        params: params::BandSetParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::BandOperation, move |runtime| {
                daemon_band::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<wifi::SetBand>(&begun.request_id);
        Ok(begun)
    }

    async fn wifi_saved(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<Vec<model::SavedWifiConnection>, Problem> {
        self.read(ErrorOperation::ProfileOperation, |app| app.saved_profiles())
            .await
    }

    async fn wifi_scan(
        &self,
        params: params::ScanParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::Scan, move |runtime| {
                daemon_scan::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<wifi::Scan>(&begun.request_id);
        Ok(begun)
    }

    async fn wifi_connect_target(
        &self,
        params: params::ConnectTargetParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::Connect, move |runtime| {
                daemon_connect::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<wifi::ConnectTarget>(&begun.request_id);
        Ok(begun)
    }

    async fn wifi_disconnect(&self, (): (), _: Asker) -> Answer<model::DisconnectResult, Problem> {
        self.change(ErrorOperation::Disconnect, |app| app.disconnect())
            .await
    }

    async fn wifi_profile_operation(
        &self,
        params: params::ProfileOperationParams,
        _: Asker,
    ) -> Answer<ProfileReply, Problem> {
        self.ask(ErrorOperation::ProfileOperation, |runtime| {
            daemon_methods::profile_operation(runtime, params)
        })
        .await
    }

    async fn wifi_qr_parse(
        &self,
        params: params::QrPayloadParams,
        _: Asker,
    ) -> Answer<WifiQr, Never> {
        let parsed = self.on_requests(move |_| daemon_qr::parse(&params)).await?;
        parsed.map_err(|error| refused_otherwise(ErrorOperation::QrOperation, error, |_| None))
    }

    async fn wifi_qr_render(
        &self,
        params: params::QrPayloadParams,
        _: Asker,
    ) -> Answer<QrImage, Never> {
        let rendered = self.on_requests(move |_| daemon_qr::render(params)).await?;
        rendered.map_err(|error| refused_otherwise(ErrorOperation::QrOperation, error, |_| None))
    }

    async fn wifi_qr_connect(
        &self,
        params: params::QrConnectParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::QrOperation, move |runtime| {
                daemon_qr::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<wifi::ConnectQr>(&begun.request_id);
        Ok(begun)
    }

    async fn wifi_secret_capabilities(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<SecretCapabilities, Never> {
        Ok(daemon_secret::capabilities())
    }

    async fn wifi_secret_provide(
        &self,
        params: params::SecretProvideParams,
        asker: Asker,
    ) -> Answer<SecretProvided, NotDelivered> {
        daemon_secret::provide(asker.caller().id(), params).map_err(refusal)
    }

    async fn wifi_status_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<wifi::StatusChanged>, Never> {
        let mut seen = self.runtime.shared().status.subscribe();
        self.runtime.refresh_shared().await;
        let first = loop {
            if let Some(status) = seen.borrow_and_update().clone() {
                break status;
            }
            // It changed while it was read, and is read again.
            if seen.changed().await.is_err() {
                return Err(Refused::NotDone(NotDone::Stopping));
            }
        };
        let later = stream::unfold(seen, |mut seen| async move {
            loop {
                seen.changed().await.ok()?;
                let now = seen.borrow_and_update().clone();
                if let Some(now) = now {
                    return Some((now, seen));
                }
            }
        });
        States::new(&first, later)
    }

    async fn wifi_networks_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<wifi::NetworksChanged>, Never> {
        let mut seen = self.runtime.shared().networks.subscribe();
        self.runtime.refresh_shared().await;
        let mut updates = NetworkUpdates::default();
        let first = seen.borrow_and_update().clone();
        let first = first.and_then(|networks| updates.project(&networks));
        let first = first.map_or(NetworksNews::Unavailable, NetworksNews::Changed);
        let later = stream::unfold((seen, updates), |(mut seen, mut updates)| async move {
            loop {
                seen.changed().await.ok()?;
                let now = seen.borrow_and_update().clone();
                let news = now.and_then(|networks| updates.project(&networks));
                if let Some(news) = news {
                    return Some((NetworksNews::Changed(news), (seen, updates)));
                }
            }
        });
        States::new(&first, later)
    }

    async fn wifi_scanning(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<wifi::Scanning>, NoOperation> {
        self.steps(&id, &asker)
    }

    async fn wifi_connecting(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<wifi::Connecting>, NoOperation> {
        self.steps(&id, &asker)
    }

    async fn wifi_setting_band(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<wifi::SettingBand>, NoOperation> {
        self.steps(&id, &asker)
    }

    /// Whoever has this is asked, until it goes.
    async fn wifi_secrets(&self, (): (), asker: Asker) -> Answer<States<wifi::Secrets>, Never> {
        let (open, watching) = daemon_secret::watch(asker.caller().id());
        let events = stream::unfold(watching, |mut watching| async move {
            let change = match watching.events.recv().await {
                Ok(event) => change::<wifi::Secrets>(&event),
                Err(RecvError::Lagged(count)) => Change::Lost(count),
                Err(RecvError::Closed) => return None,
            };
            Some((change, watching))
        });
        States::with(&SecretEvent::Watching { open }, events)
    }
}

impl network::Handler for NmDaemon {
    type Caller = Asker;

    async fn radio_set_wwan_enabled(
        &self,
        params: params::SetEnabledParams,
        _: Asker,
    ) -> Answer<model::RadioPowerResult, Problem> {
        self.change(ErrorOperation::Status, move |app| {
            app.set_wwan_enabled(params.enabled)
        })
        .await
    }

    async fn radio_set_airplane_mode(
        &self,
        params: params::SetEnabledParams,
        _: Asker,
    ) -> Answer<model::RadioPowerResult, Problem> {
        self.change(ErrorOperation::Status, move |app| {
            app.set_airplane_mode(params.enabled)
        })
        .await
    }

    async fn network_connectivity(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<model::ConnectivityStatus, Problem> {
        self.read(ErrorOperation::Connectivity, |app| app.connectivity())
            .await
    }

    async fn network_portal_prepare(
        &self,
        params: params::PrepareParams,
        asker: Asker,
    ) -> Answer<PortalDecision, NoPortal> {
        let owner = asker.caller().id().to_owned();
        self.portal("prepare", move |runtime| {
            portal::prepare(runtime, &owner, &params)
        })
        .await
    }

    async fn network_portal_claim(
        &self,
        params: params::ClaimParams,
        asker: Asker,
    ) -> Answer<PortalClaimed, NoPortal> {
        let owner = asker.caller().id().to_owned();
        self.portal("claim", move |runtime| {
            portal::claim(runtime, &owner, &params)
        })
        .await
    }

    async fn network_portal_complete(
        &self,
        params: params::CompleteParams,
        asker: Asker,
    ) -> Answer<PortalCompleted, NoPortal> {
        let owner = asker.caller().id().to_owned();
        self.portal("complete", move |runtime| {
            portal::complete(runtime, &owner, params)
        })
        .await
    }

    async fn network_inventory(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<model::NetworkInventory, Problem> {
        self.read(ErrorOperation::Inventory, |app| app.network_inventory())
            .await
    }

    async fn network_devices(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<Vec<model::NetworkDeviceSummary>, Problem> {
        self.read(ErrorOperation::Inventory, |app| app.network_devices())
            .await
    }

    async fn network_connections(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<Vec<model::NetworkConnectionSummary>, Problem> {
        self.read(ErrorOperation::Inventory, |app| app.network_connections())
            .await
    }

    async fn network_state(&self, (): (), _: Asker) -> Answer<model::NetworkStateSummary, Problem> {
        self.read(ErrorOperation::Inventory, |app| app.network_state())
            .await
    }

    async fn network_activate_profile(
        &self,
        params: params::ActivateProfileParams,
        _: Asker,
    ) -> Answer<model::ProfileActivationResult, Problem> {
        self.ask(ErrorOperation::Connect, |runtime| {
            let selector = daemon_methods::profile_selector(params)?;
            runtime.call(ErrorOperation::Connect, move |nm| {
                Application::new(nm).activate_network_profile(&selector)
            })
        })
        .await
    }

    async fn network_deactivate(
        &self,
        params: params::DeactivateParams,
        _: Asker,
    ) -> Answer<model::NetworkDeactivateResult, Problem> {
        self.ask(ErrorOperation::Disconnect, |runtime| {
            let selector = daemon_methods::active_selector(params)?;
            runtime.call(ErrorOperation::Disconnect, move |nm| {
                Application::new(nm).deactivate_network_connection(&selector)
            })
        })
        .await
    }

    async fn network_statistics_watch(
        &self,
        params: params::StatisticsWatchParams,
        asker: Asker,
    ) -> Answer<StatisticsStarted, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::Statistics, move |runtime| {
                daemon_statistics::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<network::WatchStatistics>(&begun.request_id);
        Ok(begun)
    }

    async fn hotspot_capabilities(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<model::HotspotCapabilities, Problem> {
        self.change(ErrorOperation::HotspotOperation, |app| {
            app.hotspot_capabilities()
        })
        .await
    }

    async fn hotspot_status(&self, (): (), _: Asker) -> Answer<model::HotspotStatus, Problem> {
        self.change(ErrorOperation::HotspotOperation, |app| app.hotspot_status())
            .await
    }

    async fn hotspot_start(
        &self,
        params: params::HotspotStartParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::HotspotOperation, move |runtime| {
                daemon_hotspot::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<network::StartHotspot>(&begun.request_id);
        Ok(begun)
    }

    async fn hotspot_stop(&self, (): (), _: Asker) -> Answer<model::HotspotStopResult, Problem> {
        self.change(ErrorOperation::HotspotOperation, |app| app.stop_hotspot())
            .await
    }

    async fn vpn_list(&self, (): (), _: Asker) -> Answer<Vec<model::VpnProfileSummary>, Problem> {
        self.change(ErrorOperation::VpnOperation, |app| app.vpn_profiles())
            .await
    }

    async fn vpn_status(&self, (): (), _: Asker) -> Answer<model::VpnStatus, Problem> {
        self.change(ErrorOperation::VpnOperation, |app| app.vpn_status())
            .await
    }

    async fn vpn_connect(
        &self,
        params: params::VpnConnectParams,
        asker: Asker,
    ) -> Answer<Started, Problem> {
        let owner = asker.caller().id().to_owned();
        let begun = self
            .ask(ErrorOperation::VpnOperation, move |runtime| {
                daemon_vpn::start(runtime, params, &owner)
            })
            .await?;
        asker.follow::<network::ConnectVpn>(&begun.request_id);
        Ok(begun)
    }

    async fn vpn_disconnect(
        &self,
        params: params::VpnSelectParams,
        _: Asker,
    ) -> Answer<model::VpnDisconnectResult, Problem> {
        self.change(ErrorOperation::VpnOperation, move |app| {
            app.disconnect_vpn(&daemon_vpn::selector(params))
        })
        .await
    }

    async fn discovery_services(
        &self,
        params: params::DiscoveryServicesParams,
        _: Asker,
    ) -> Answer<model::DiscoverySnapshot, Problem> {
        self.ask(ErrorOperation::Discovery, |runtime| {
            let query = daemon_methods::service_query(params)?;
            runtime.call_read(ErrorOperation::Discovery, move |nm| {
                Application::new(nm).discover_services(&query)
            })
        })
        .await
    }

    async fn network_connectivity_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<network::ConnectivityChanged>, Never> {
        let seen = self.runtime.shared().connectivity.subscribe();
        self.runtime.refresh_shared().await;
        States::of(seen)
    }

    async fn network_inventory_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<network::InventoryChanged>, Never> {
        let seen = self.runtime.shared().inventory.subscribe();
        self.runtime.refresh_shared().await;
        States::of(seen)
    }

    async fn network_statistics(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<network::Statistics>, NoOperation> {
        self.steps(&id, &asker)
    }

    async fn network_health(&self, (): (), asker: Asker) -> Answer<States<network::Health>, Never> {
        let heard = self.runtime.watch_health();
        // Not the runtime itself: a watch must not keep it when the daemon ends.
        let runtime = Arc::downgrade(&self.runtime);
        let events = stream::unfold(
            (heard, runtime, asker),
            |(mut heard, runtime, asker)| async {
                let change = match heard.recv().await {
                    Ok(event) => {
                        let event = runtime.upgrade()?.health_for(asker.caller().id(), &event);
                        change::<network::Health>(&HealthNews::Changed(Box::new(event)))
                    }
                    Err(RecvError::Lagged(count)) => Change::Lost(count),
                    Err(RecvError::Closed) => return None,
                };
                Some((change, (heard, runtime, asker)))
            },
        );
        States::with(&HealthNews::Listening, events)
    }

    async fn hotspot_starting(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<network::Hotspot>, NoOperation> {
        let told = self.runtime.operations().told(&id, asker.caller().id());
        let mut told = told.ok_or(Refused::Said(NoOperation::NotKnown))?;
        let first: Arc<HotspotProgress> = Arc::clone(&told.borrow_and_update());
        let later = stream::unfold(told, |mut told| async move {
            told.changed().await.ok()?;
            let change = change::<network::Hotspot>(&told.borrow_and_update());
            Some((change, told))
        });
        States::with(&*first, later)
    }

    async fn vpn_connecting(
        &self,
        id: String,
        asker: Asker,
    ) -> Answer<States<network::Vpn>, NoOperation> {
        self.steps(&id, &asker)
    }
}

/// A state that cannot be written ends the watch, and says so.
fn change<W: Watch>(state: &W::State) -> Change {
    match W::write_state(state) {
        Ok(event) => Change::Event(Arc::new(event)),
        Err(error) => Change::Ended(ended(&Ended::Refused(Refused::Unknown(error.into())))),
    }
}

impl operations::Handler for NmDaemon {
    type Caller = Asker;

    async fn operation_status(
        &self,
        params: params::OperationParams,
        asker: Asker,
    ) -> Answer<RequestStatus, Never> {
        let operations = self.runtime.operations();
        Ok(operations.status(&params.request_id, asker.caller().id()))
    }

    async fn operation_cancel(
        &self,
        params: params::OperationParams,
        asker: Asker,
    ) -> Answer<(), NoOperation> {
        let runtime = Arc::clone(&self.runtime);
        let cancelled = self
            .controls
            .call_async(move || runtime.cancel(&params.request_id, asker.caller().id()));
        if cancelled.await.map_err(not_called)? {
            return Ok(());
        }
        Err(Refused::Said(NoOperation::NotKnown))
    }

    async fn daemon_logs(&self, params: params::LogsParams, _: Asker) -> Answer<LogPage, NoLogs> {
        let page = self
            .on_requests(move |runtime| {
                let config = runtime.config();
                match &config.logs {
                    Some(logs) => logs.read(params),
                    None => Err(crate::logging::no_logs(config.log_file.as_deref())),
                }
            })
            .await?;
        page.map_err(|error| refused_otherwise(ErrorOperation::Logs, error, |_| None))
    }
}
