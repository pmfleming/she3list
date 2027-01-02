use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::sync_dbus::{Connection, Proxy, connection::Builder};
use anyhow::Result;
use zbus::OwnedObjectPath;

use crate::command::{CommandRunner, default_runner};
use crate::error::{ErrorOperation, ensure_domain};
use crate::nl80211::{KernelWirelessTelemetry, WirelessTelemetry};

mod activate;
mod band;
mod connectivity;
mod credential_writer;
mod devices;
mod dns_fallback;
mod events;
mod health;
mod hotspot;
mod inventory;
mod ip_settings;
mod ip_status;
mod profile_policy;
mod scan;
mod scan_schedule;
#[cfg(test)]
pub(crate) use scan_schedule::boottime_ms;
pub(crate) mod settings;
mod statistics;
mod status;
mod vpn;
mod wifi_settings;

pub(crate) use crate::model::HealthSubject;
pub(crate) use events::{ChangeListener, HealthSignal, NetworkChange};
pub(crate) use hotspot::HotspotRequest;
pub(crate) use statistics::{StatisticsDevice, statistics_rates};

pub(crate) const NM_DEST: &str = "org.freedesktop.NetworkManager";
pub(crate) const WIFI_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";

pub(super) const NM_PATH: &str = "/org/freedesktop/NetworkManager";
pub(super) const NM_IFACE: &str = "org.freedesktop.NetworkManager";
pub(super) const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
pub(super) const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
pub(super) const SETTINGS_CONNECTION_IFACE: &str =
    "org.freedesktop.NetworkManager.Settings.Connection";
pub(super) const DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
pub(super) const ACTIVE_CONNECTION_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
pub(super) const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub(super) const NM_DEVICE_TYPE_WIFI: u32 = 2;
pub(super) const NM_DEVICE_TYPE_MODEM: u32 = 8;
pub(super) const NM_DEVICE_STATE_DISCONNECTED: u32 = 30;
pub(crate) const NM_DEVICE_STATE_ACTIVATED: u32 = 100;
pub(super) const NM_ACTIVE_CONNECTION_STATE_ACTIVATED: u32 = 2;

pub(crate) use crate::variant::ConnectionSettings;
pub(super) use crate::variant::owned_value;

#[derive(Debug, Clone)]
pub(crate) struct WifiActivationStatus {
    pub(crate) iface: String,
    pub(crate) device_state: u32,
    pub(crate) device_state_reason: (u32, u32),
    pub(crate) active_connection_path: Option<OwnedObjectPath>,
    pub(crate) active_connection_state: Option<u32>,
}

impl WifiActivationStatus {
    pub(crate) fn activated(&self) -> bool {
        self.device_state == NM_DEVICE_STATE_ACTIVATED
            && self.active_connection_state == Some(NM_ACTIVE_CONNECTION_STATE_ACTIVATED)
    }

    pub(crate) fn terminal_failure_after_progress(&self) -> bool {
        // NetworkManager commonly moves a Wi-Fi device through low states while
        // replacing an existing active connection. The caller applies a grace
        // period before treating this as terminal.
        self.device_state <= NM_DEVICE_STATE_DISCONNECTED
    }
}

#[derive(Debug, Default)]
pub(super) struct RadioRestoreState {
    pub(super) airplane_mode: bool,
    pub(super) wireless_enabled: bool,
    pub(super) wwan_enabled: bool,
}

pub(crate) struct Nm {
    config: Arc<crate::Config>,
    conn: Connection,
    destination: String,
    service_name: String,
    scope: Mutex<Option<Arc<Nm>>>,
    root_proxy: Proxy<'static>,
    settings_proxy: Proxy<'static>,
    commands: Arc<dyn CommandRunner>,
    events: Arc<events::NetworkEvents>,
    wireless_telemetry: Arc<dyn WirelessTelemetry>,
    radio_restore: Mutex<RadioRestoreState>,
    profile_transaction: Mutex<()>,
    /// The profiles of ended hotspots that NetworkManager did not let go.
    left_hotspots: Mutex<Vec<OwnedObjectPath>>,
    statistics: statistics::StatisticsRefresh,
    scan_schedule: scan_schedule::ScanScheduler,
}

impl Nm {
    pub(crate) fn new(config: crate::Config) -> Result<Self> {
        Self::over(Connection::system(), config)
    }

    /// For the daemon, which NetworkManager calls too.
    pub(crate) fn of_daemon(config: crate::Config) -> Result<Self> {
        Self::over(
            crate::daemon_secret::with_agent(Connection::system()),
            config,
        )
    }

    fn over(system: Builder<'_>, config: crate::Config) -> Result<Self> {
        let conn = system
            .build()
            .map_err(|error| ensure_domain(ErrorOperation::ConnectSystemBus, error.into()))?;
        Self::on(
            config,
            conn,
            default_runner(),
            NM_DEST,
            Arc::new(KernelWirelessTelemetry),
        )
    }

    /// With the folders of the test process.
    #[cfg(test)]
    pub(crate) fn with_connection_runner_destination_and_telemetry(
        conn: Connection,
        commands: Arc<dyn CommandRunner>,
        destination: impl Into<String>,
        wireless_telemetry: Arc<dyn WirelessTelemetry>,
    ) -> Result<Self> {
        let config = crate::Config::from_environment();
        Self::on(config, conn, commands, destination, wireless_telemetry)
    }

    fn on(
        config: crate::Config,
        conn: Connection,
        commands: Arc<dyn CommandRunner>,
        destination: impl Into<String>,
        wireless_telemetry: Arc<dyn WirelessTelemetry>,
    ) -> Result<Self> {
        let destination = destination.into();
        let events = events::NetworkEvents::start(conn.clone(), destination.clone());
        Self::from_parts(
            Arc::new(config),
            conn,
            commands,
            destination.clone(),
            destination,
            wireless_telemetry,
            events,
        )
    }

    fn from_parts(
        config: Arc<crate::Config>,
        conn: Connection,
        commands: Arc<dyn CommandRunner>,
        destination: String,
        service_name: String,
        wireless_telemetry: Arc<dyn WirelessTelemetry>,
        events: Arc<events::NetworkEvents>,
    ) -> Result<Self> {
        let root_proxy = uncached_proxy(&conn, &destination, NM_PATH, NM_IFACE)?;
        let settings_proxy = uncached_proxy(&conn, &destination, SETTINGS_PATH, SETTINGS_IFACE)?;
        Ok(Self {
            config,
            events,
            conn,
            destination,
            service_name,
            scope: Mutex::new(None),
            root_proxy,
            settings_proxy,
            commands,
            wireless_telemetry,
            radio_restore: Mutex::new(RadioRestoreState::default()),
            profile_transaction: Mutex::new(()),
            left_hotspots: Mutex::new(Vec::new()),
            statistics: statistics::StatisticsRefresh::default(),
            scan_schedule: scan_schedule::ScanScheduler::default(),
        })
    }

    pub(crate) fn config(&self) -> &crate::Config {
        &self.config
    }

    fn user(&self) -> Option<&str> {
        self.config.user.as_deref()
    }

    pub(crate) fn cache(&self) -> crate::cache::Cache {
        crate::cache::Cache::new(&self.config)
    }

    /// Resolve without activating NM. An operation retains this unique owner
    /// through retries, cancellation and rollback, including time spent queued.
    pub(crate) fn scoped(&self) -> Result<Arc<Self>> {
        let owner = self.current_owner()?;
        let mut scope = recover_lock(&self.scope);
        if let Some(nm) = scope.as_ref().filter(|nm| nm.destination == owner) {
            return Ok(Arc::clone(nm));
        }
        let nm = Arc::new(Self::from_parts(
            Arc::clone(&self.config),
            self.conn.clone(),
            Arc::clone(&self.commands),
            owner,
            self.service_name.clone(),
            Arc::clone(&self.wireless_telemetry),
            Arc::clone(&self.events),
        )?);
        *scope = Some(Arc::clone(&nm));
        Ok(nm)
    }

    pub(crate) fn current_owner(&self) -> Result<String> {
        // An explicitly supplied unique peer cannot be replaced. This also
        // supports point-to-point test transports without a bus daemon.
        if self.service_name.starts_with(':') {
            return Ok(self.service_name.clone());
        }
        let bus = crate::sync_dbus::fdo::DBusProxy::new(&self.conn)?;
        let owner = bus
            .get_name_owner(self.service_name.as_str().try_into()?)
            .map_err(|error| match error {
                // Keep transport failures, a timeout among them, classifiable.
                zbus::fdo::Error::ZBus(error) => anyhow::Error::from(error),
                error => error.into(),
            })?;
        Ok(owner.to_string())
    }

    pub(crate) fn destination(&self) -> &str {
        &self.destination
    }

    pub(crate) fn ensure_current_owner(&self) -> Result<()> {
        if self.destination.starts_with(':') && self.current_owner()? != self.destination {
            return Err(crate::error::DomainError::cancelled(
                "NetworkManager changed during the operation",
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn cached_scope(&self) -> Option<Arc<Self>> {
        recover_lock(&self.scope).as_ref().map(Arc::clone)
    }

    pub(crate) fn invalidate_owner_state(&self, owner: Option<&str>) {
        self.events.clear_health();
        let mut scope = recover_lock(&self.scope);
        if scope
            .as_ref()
            .is_some_and(|nm| Some(nm.destination()) != owner)
        {
            scope.take();
        }
        drop(scope);
        self.wake_waiters();
    }

    pub(crate) fn connection(&self) -> Connection {
        self.conn.clone()
    }

    /// Version of the running D-Bus peer, not the installed client/package.
    pub(crate) fn version(&self) -> Result<String> {
        self.ensure_current_owner()?;
        let version = self.root_proxy().get_property("Version")?;
        self.ensure_current_owner()?;
        Ok(version)
    }

    pub(crate) fn command_runner(&self) -> &dyn CommandRunner {
        self.commands.as_ref()
    }

    pub(crate) fn wireless_telemetry(&self) -> &dyn WirelessTelemetry {
        self.wireless_telemetry.as_ref()
    }

    pub(super) fn begin_profile_transaction(&self) -> MutexGuard<'_, ()> {
        recover_lock(&self.profile_transaction)
    }

    /// A path is not used again as long as this NetworkManager runs, and its successor has none
    /// of them.
    pub(super) fn left_hotspots(&self) -> MutexGuard<'_, Vec<OwnedObjectPath>> {
        recover_lock(&self.left_hotspots)
    }

    pub(super) fn radio_restore_state(&self) -> MutexGuard<'_, RadioRestoreState> {
        recover_lock(&self.radio_restore)
    }

    pub(crate) fn event_generation(&self) -> u64 {
        self.events.generation()
    }

    pub(crate) fn wait_for_event(&self, observed: u64, timeout: Duration) -> u64 {
        self.events.wait_for_change(observed, timeout)
    }

    pub(crate) fn subscribe_events(&self, listener: ChangeListener) {
        self.events.subscribe(listener);
    }

    pub(crate) fn subscribe_health(&self, listener: Arc<dyn Fn(HealthSignal) + Send + Sync>) {
        self.events.subscribe_health(listener);
    }

    pub(crate) fn latest_health_signal(
        &self,
        subject: HealthSubject,
        path: &str,
    ) -> Option<HealthSignal> {
        self.events
            .latest_health(subject, path)
            .filter(|signal| signal.owner == self.destination)
    }

    pub(crate) fn latest_detailed_health_signal(
        &self,
        subject: HealthSubject,
        path: &str,
    ) -> Option<HealthSignal> {
        self.events
            .latest_detailed_health(subject, path)
            .filter(|signal| signal.owner == self.destination)
    }

    pub(crate) fn wake_waiters(&self) {
        self.events.notify();
        self.scan_schedule.notify_waiters();
    }

    pub(super) fn root_proxy(&self) -> Proxy<'static> {
        self.root_proxy.clone()
    }

    /// Ends this active connection. `false`: it had ended by itself in the moment before.
    pub(super) fn deactivate(&self, active: &OwnedObjectPath) -> zbus::Result<bool> {
        let root = self.root_proxy();
        match root.call::<_, _, ()>("DeactivateConnection", &(active,)) {
            Ok(()) => Ok(true),
            Err(error) if crate::error::had_ended(&error) => {
                tracing::debug!(%active, "the connection had ended already");
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Sets a property. A NetworkManager that stops takes none any more, and does not say why in
    /// this answer. Its answer to a method does, so that is asked before a caller is told to wait
    /// for the next one.
    pub(super) fn set_property<T>(&self, of: &Proxy<'_>, name: &str, value: T) -> zbus::Result<()>
    where
        T: serde::Serialize + zbus::Type,
    {
        let Err(error) = of.set_property(name, value) else {
            return Ok(());
        };
        if crate::error::takes_no_property(&error) {
            let root = self.root_proxy();
            let asked = root.call::<_, _, Vec<OwnedObjectPath>>("GetDevices", &());
            if let Err(away) = asked.map(drop)
                && crate::error::networkmanager_is_away(&away)
            {
                return Err(away);
            }
        }
        Err(error.into())
    }

    pub(super) fn settings_proxy(&self) -> Proxy<'static> {
        self.settings_proxy.clone()
    }

    pub(super) fn proxy<'a>(&'a self, path: &'a str, iface: &'a str) -> Result<Proxy<'a>> {
        self.ensure_current_owner()?;
        uncached_proxy(&self.conn, &self.destination, path, iface)
    }

    pub(super) fn owned_proxy(&self, path: &str, iface: &str) -> Result<Proxy<'static>> {
        self.ensure_current_owner()?;
        uncached_proxy(&self.conn, &self.destination, path, iface)
    }

    pub(super) fn proxy_path<'a>(
        &'a self,
        path: &'a OwnedObjectPath,
        iface: &'a str,
    ) -> Result<Proxy<'a>> {
        self.proxy(path.as_str(), iface)
    }
}

/// Best-effort optional text: missing, malformed, and empty values are absent.
/// Preserve whitespace; this is not a user-input normalization boundary.
fn nonempty_string(proxy: &Proxy<'_>, name: &str) -> Option<String> {
    proxy
        .get_property::<String>(name)
        .ok()
        .filter(|value| !value.is_empty())
}

fn uncached_proxy(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> Result<Proxy<'static>> {
    // Invalid names stay plain zbus errors for the caller to classify, as they
    // were when the builder setters reported them.
    let destination = zbus::names::BusName::try_from(destination.to_owned())?;
    let path = zbus::ObjectPath::try_from(path.to_owned())?;
    let interface = zbus::names::InterfaceName::try_from(interface.to_owned())?;
    crate::sync_dbus::proxy::Builder::new(conn)
        .destination(destination)
        .path(path)
        .interface(interface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .map_err(|error| ensure_domain(ErrorOperation::CreateDbusProxy, error.into()))
}

fn recover_lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
