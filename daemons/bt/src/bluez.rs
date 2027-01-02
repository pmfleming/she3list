use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use bluer::{
    Adapter as BluezAdapter, Device as BluezDevice, Session,
    agent::{Agent, AgentHandle},
};
use futures::StreamExt;
use sha2::{Digest, Sha256};
use tokio::{
    sync::{Mutex, broadcast},
    task::JoinHandle,
};

use bt_api::{
    bluetooth::After,
    model::{DevicePolicy, LaunchState, Snapshot},
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange},
    refusals::Trouble,
    requests::Stage,
};
use shelllist_daemon_tokio::frames::say;

use crate::{
    Config, RadioSwitch,
    backend::{BluetoothBackend, ObexRemote, ObexTarget, OperationProgress, after},
    fast_pair::FastPairBatteryProvider,
    identity::DeviceIdentityRegistry,
    keyring::Keyring,
    maestro::MaestroBatteryProvider,
    management::ManagementStore,
    rfkill,
    sony::SonyControlProvider,
};

mod disconnect;
mod gone;
mod link_signal;
mod monitor;
mod observations;
mod operations;
mod pairings;
mod recovery;
mod signals;
mod snapshot;

/// Backend wrapper that restores BlueZ state after service-owner changes.
pub use recovery::RecoveringBackend;

const CACHE_TTL: Duration = Duration::from_secs(5 * 60);

async fn open_session() -> Result<Session> {
    Session::new().await.backend_context("open BlueZ session")
}

fn optional_provider<T>(result: Result<T>, name: &str) -> Option<T> {
    result
        .inspect_err(|error| {
            tracing::warn!(%error, "{name} provider is unavailable");
        })
        .ok()
}

/// What talks to devices past BlueZ. Their workers hold them, so that they end only when
/// they are told to: by [`BluezBackend::shutdown`], or by dropping this when a session is
/// given up before it is whole.
#[derive(Default)]
struct Providers {
    fast_pair: Option<Arc<FastPairBatteryProvider>>,
    sony: Option<Arc<SonyControlProvider>>,
    maestro: Option<Arc<MaestroBatteryProvider>>,
}

impl Providers {
    fn abort(&self) {
        if let Some(provider) = &self.fast_pair {
            provider.abort();
        }
        if let Some(provider) = &self.sony {
            provider.abort();
        }
        if let Some(provider) = &self.maestro {
            provider.abort();
        }
    }
}

impl Drop for Providers {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Live BlueZ session with identity, management policy and observation caches.
/// Use `RecoveringBackend` when the session must survive BlueZ restarts.
pub struct BluezBackend {
    session: Session,
    discovery_tasks: Mutex<HashMap<String, JoinHandle<()>>>,
    /// The last search of each adapter that was told to end. BlueZ may not have said yet
    /// that it has.
    ended_discoveries: std::sync::Mutex<HashMap<String, JoinHandle<()>>>,
    changes: broadcast::Sender<()>,
    identities: Arc<DeviceIdentityRegistry>,
    device_cache: Mutex<HashMap<String, snapshot::CachedDevice>>,
    observations: Mutex<observations::Observations>,
    link_signals: Mutex<link_signal::Signals>,
    disconnects: Mutex<disconnect::History>,
    system_bus: zbus::Connection,
    providers: Providers,
    management: Arc<ManagementStore>,
    keyring: Arc<Keyring>,
    pairings: pairings::Pairings,
    /// The devices that somebody else may have had BlueZ remove.
    goings: gone::Goings,
    /// Held by every snapshot, from its question to BlueZ to what it remembers. Whoever removes
    /// a device waits for them: one from before would remember the device again.
    snapshots: tokio::sync::RwLock<()>,
    radio_switch: Option<RadioSwitch>,
    tasks: crate::task::TaskGroup,
    sleeping: tokio::sync::watch::Sender<bool>,
}

impl BluezBackend {
    pub async fn new(config: &Config) -> Result<Self> {
        let identities = DeviceIdentityRegistry::configured(config)?;
        let keyring = Keyring::new(Arc::clone(&identities), broadcast::channel(1).0);
        Self::with_state(
            open_session().await?,
            identities,
            Arc::new(ManagementStore::configured(config)?),
            Arc::new(keyring),
            config,
        )
        .await
    }

    async fn with_state(
        session: Session,
        identities: Arc<DeviceIdentityRegistry>,
        management: Arc<ManagementStore>,
        keyring: Arc<Keyring>,
        config: &Config,
    ) -> Result<Self> {
        tracing::info!("initializing BlueZ backend");
        let (changes, _) = broadcast::channel(64);
        let system_bus = zbus::Connection::system()
            .await
            .context("open system D-Bus for BlueZ compatibility properties")?;
        for name in session
            .adapter_names()
            .await
            .backend_context("list adapters for identity initialization")?
        {
            let adapter = session
                .adapter(&name)
                .backend_context(&format!("open adapter {name} for identity initialization"))?;
            let address = adapter
                .address()
                .await
                .backend_context("read stable adapter identity")?;
            identities.register_adapter(&name, &address.to_string());
        }
        let mut providers = Providers::default();
        providers.fast_pair = optional_provider(
            FastPairBatteryProvider::start(
                session.clone(),
                Arc::clone(&identities),
                Arc::clone(&management),
                Arc::clone(&keyring),
                changes.clone(),
                config,
            )
            .await,
            "Fast Pair component battery",
        );
        providers.sony = optional_provider(
            SonyControlProvider::start(session.clone(), changes.clone()).await,
            "Sony headphones control",
        );
        providers.maestro = optional_provider(
            MaestroBatteryProvider::start(session.clone(), changes.clone()).await,
            "Pixel Buds Maestro battery",
        );
        tracing::info!(
            fast_pair = providers.fast_pair.is_some(),
            sony = providers.sony.is_some(),
            maestro = providers.maestro.is_some(),
            "BlueZ backend initialized"
        );
        Ok(Self {
            session,
            discovery_tasks: Mutex::new(HashMap::new()),
            ended_discoveries: Default::default(),
            changes,
            identities,
            device_cache: Mutex::new(HashMap::new()),
            observations: Mutex::new(observations::Observations::default()),
            link_signals: Mutex::new(link_signal::Signals::default()),
            disconnects: Mutex::new(disconnect::History::default()),
            system_bus,
            providers,
            management,
            keyring,
            pairings: pairings::Pairings::default(),
            goings: gone::Goings::default(),
            snapshots: tokio::sync::RwLock::default(),
            radio_switch: config.radio_switch.clone(),
            tasks: crate::task::TaskGroup::default(),
            sleeping: tokio::sync::watch::channel(false).0,
        })
    }

    pub async fn shutdown(&self) {
        // Close monitoring first so no old lifecycle callback can reconnect.
        self.tasks.shutdown().await;
        self.end_discoveries().await;
        if let Some(provider) = &self.providers.fast_pair {
            provider.shutdown().await;
        }
        if let Some(provider) = &self.providers.sony {
            provider.shutdown().await;
        }
        if let Some(provider) = &self.providers.maestro {
            provider.shutdown().await;
        }
    }

    /// What [`Self::shutdown`] does, without waiting for any of it.
    fn abort(&self) {
        if let Ok(mut discoveries) = self.discovery_tasks.try_lock() {
            discoveries.drain().for_each(|(_, task)| task.abort());
        }
        self.close();
    }

    /// Ends what the daemon does without a caller. The searches are those of callers, and
    /// have their own end.
    fn close(&self) {
        self.tasks.abort();
        self.providers.abort();
    }

    async fn sony_noise_control(&self, address: bluer::Address) -> bool {
        match &self.providers.sony {
            Some(provider) => provider.noise_control(address).await.is_some(),
            None => false,
        }
    }

    pub fn identity_registry(&self) -> Arc<DeviceIdentityRegistry> {
        Arc::clone(&self.identities)
    }

    pub async fn register_agent(&self, agent: Agent) -> Result<AgentHandle> {
        self.session
            .register_agent(agent)
            .await
            .backend_context("register BlueZ pairing agent")
    }

    pub async fn apply_startup_policy(self: &Arc<Self>) {
        let policy = self.management.policy();
        let result = match policy.launch_state {
            LaunchState::Enable => self.set_powered(None, true).await.map(|_| ()),
            LaunchState::Disable => self.set_powered(None, false).await.map(|_| ()),
            LaunchState::Remember => self.restore_runtime_state().await,
        };
        if let Err(error) = result {
            tracing::warn!(%error, launch_state = ?policy.launch_state, "could not apply Bluetooth startup policy");
        }
    }

    pub fn start_lifecycle_monitoring(self: &Arc<Self>) {
        let backend = Arc::clone(self);
        self.tasks.spawn("logind-bluetooth-lifecycle", async move {
            if let Err(error) = backend.monitor_sleep_events().await {
                tracing::warn!(%error, "Bluetooth suspend/resume monitoring stopped");
            }
        });
    }

    async fn monitor_sleep_events(self: &Arc<Self>) -> Result<()> {
        let connection = zbus::Connection::system()
            .await
            .context("connect Bluetooth lifecycle monitor to system D-Bus")?;
        let proxy = zbus::Proxy::new(
            &connection,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        .context("create logind Bluetooth lifecycle proxy")?;
        let mut events = proxy
            .receive_signal("PrepareForSleep")
            .await
            .context("subscribe to logind sleep events")?;
        while let Some(message) = events.next().await {
            let (sleeping,): (bool,) = message
                .body()
                .deserialize()
                .context("decode logind sleep event")?;
            self.sleeping.send_replace(sleeping);
            if sleeping {
                link_signal::suspend(&self.link_signals, &self.changes).await;
                self.remember_runtime_state().await;
            } else if let Err(error) = self.restore_runtime_state().await {
                tracing::warn!(%error, "could not restore Bluetooth state after resume");
            }
        }
        bail!("logind sleep event stream ended")
    }

    async fn remember_runtime_state(&self) {
        if let Err(error) = self.remembered_snapshot().await {
            tracing::warn!(%error, "could not capture Bluetooth runtime state");
        }
    }

    async fn remembered_snapshot(&self) -> Result<Snapshot> {
        let since = self.management.observe();
        let snapshot = self.snapshot().await?;
        self.management.remember_snapshot(since, &snapshot);
        Ok(snapshot)
    }

    /// Of a device that was removed. Gives the state after that.
    async fn nothing_is_left_of(&self, device_key: &str) -> Result<Snapshot> {
        {
            let _nobody_asks = self.snapshots.write().await;
            self.device_cache.lock().await.remove(device_key);
            self.management.forget_device_policy(device_key);
            self.identities.forget_device(device_key);
            // That the device is gone is true also if the disk does not take it.
            if let Err(error) = self.identities.flush().await {
                tracing::warn!(error = %format!("{error:#}"), "a device is removed, and still known on the disk");
            }
        }
        self.remembered_snapshot().await
    }

    /// After a refusal, because what was expected did not come. If BlueZ does not say, it is
    /// again what it was before, and the caller does not wait for that.
    async fn remember_what_is_true(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(1), self.remember_runtime_state()).await;
    }

    async fn restore_runtime_state(self: &Arc<Self>) -> Result<()> {
        let runtime = self.management.runtime();
        self.restore_adapter_power(runtime.adapter_power()).await?;
        for device_key in runtime.connected_device_keys() {
            if self
                .management
                .device_policy(device_key)
                .reconnect_on_resume
            {
                let backend = Arc::clone(self);
                let key = device_key.to_owned();
                self.tasks.spawn("bluetooth-resume-reconnect", async move {
                    if let Err(error) = backend.reconnect_device(&key).await {
                        tracing::warn!(%error, device_key = %key, "Bluetooth reconnection failed");
                    }
                });
            }
        }
        Ok(())
    }

    async fn restore_adapter_power(&self, power: &HashMap<String, bool>) -> Result<()> {
        for adapter in self.adapters().await? {
            let address = adapter
                .address()
                .await
                .backend_context("read adapter identity during restore")?;
            if let Some(powered) = power.get(&opaque_key("adapter", &address.to_string())) {
                adapter
                    .set_powered(*powered)
                    .await
                    .backend_context("restore adapter power")?;
            }
        }
        Ok(())
    }

    async fn reconnect_device(&self, device_key: &str) -> Result<()> {
        let mut sleeping = self.sleeping.subscribe();
        tokio::select! {
            result = self.reconnect_while_awake(device_key) => result,
            _ = sleeping.wait_for(|sleeping| *sleeping) => Ok(()),
        }
    }

    async fn reconnect_while_awake(&self, device_key: &str) -> Result<()> {
        // Give BlueZ/WirePlumber's own restoration time to settle. Retry with
        // bounded backoff rather than racing their first connection attempt.
        for attempt in 0..3 {
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
            if !self
                .management
                .device_policy(device_key)
                .reconnect_on_resume
            {
                return Ok(());
            }
            let Ok((_, device)) = self.find_device(device_key).await else {
                return Ok(());
            };
            if !device.is_paired().await? || device.is_blocked().await? {
                return Ok(());
            }
            let progress: OperationProgress =
                Arc::new(|stage| tracing::debug!(?stage, "Bluetooth reconnect progress"));
            let connect = DeviceOperation::Connect {
                power_on: Some(false),
                trust: false,
                wait_for_services: None,
            };
            match self.device_operation(device_key, &connect, progress).await {
                Ok(_) => return Ok(()),
                Err(error) if attempt < 2 => {
                    tracing::debug!(%error, %device_key, attempt, "Bluetooth reconnection will retry")
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn ensure_operation_adapter_powered(
        &self,
        adapter: &BluezAdapter,
        power_on: bool,
        progress: &OperationProgress,
    ) -> Result<()> {
        if bluez_result(adapter.is_powered().await, "read operation adapter power")? {
            return Ok(());
        }
        if !power_on {
            return Err(say(
                Trouble::PoweredOff,
                "the adapter is off, and is not switched on for this",
            ));
        }
        progress(Stage::PoweringOn);
        self.is_not_held_off(adapter)?;
        let before = self.snapshot().await?;
        self.unblock_rfkill(&before, false)?;
        let asked = self
            .management
            .expect_power(&[adapter_key(adapter).await?], true);
        let set = adapter.set_powered(true).await;
        asked.answered(set.backend_context("power adapter for Bluetooth device operation"))
    }

    fn is_not_held_off(&self, adapter: &BluezAdapter) -> Result<()> {
        if rfkill::is_hard_blocked(self.radio_switch.as_ref(), adapter.name()) {
            return Err(hardware_switch());
        }
        Ok(())
    }

    async fn set_one_adapter_power(&self, key: &str, powered: bool) -> Result<()> {
        let adapter = self.find_adapter(key).await?;
        if powered {
            self.is_not_held_off(&adapter)?;
        }
        let asked = self.management.expect_power(&[key.to_owned()], powered);
        let set = adapter.set_powered(powered).await;
        asked.answered(set.backend_context("set adapter power"))?;
        if !powered {
            self.stop_discovery(Some(adapter.name())).await;
        }
        Ok(())
    }

    async fn set_all_adapter_power(&self, powered: bool) -> Result<()> {
        let before = self.snapshot().await?;
        if powered && before.radio.hard_blocked {
            return Err(hardware_switch());
        }
        let mut adapters = self.adapters().await?;
        if powered {
            // One that a switch holds off stays off, and the others go on.
            adapters.retain(|it| self.is_not_held_off(it).is_ok());
            self.unblock_rfkill(&before, adapters.is_empty())?;
        }
        let mut keys = Vec::new();
        for adapter in &adapters {
            keys.push(adapter_key(adapter).await?);
        }
        let asked = self.management.expect_power(&keys, powered);
        asked.answered(set_adapters_power(adapters, powered).await)?;
        self.update_rfkill(&before, powered);
        if !powered {
            self.stop_discovery(None).await;
        }
        Ok(())
    }

    fn unblock_rfkill(&self, before: &Snapshot, no_adapters: bool) -> Result<()> {
        if !before.radio.rfkill_present || !before.radio.soft_blocked {
            return Ok(());
        }
        let switch = self.radio_switch.as_ref();
        let Err(error) = rfkill::set_bluetooth_soft_blocked(switch, false) else {
            return Ok(());
        };
        if no_adapters {
            return Err(say(
                Trouble::Rejected,
                format!("could not unblock Bluetooth through rfkill: {error:#}"),
            ));
        }
        tracing::warn!(%error, "direct rfkill unblock failed; asking BlueZ to power available adapters");
        Ok(())
    }

    fn update_rfkill(&self, before: &Snapshot, powered: bool) {
        if powered || !before.radio.rfkill_present || before.radio.soft_blocked {
            return;
        }
        let switch = self.radio_switch.as_ref();
        if let Err(error) = rfkill::set_bluetooth_soft_blocked(switch, true) {
            tracing::warn!(%error, "could not soft-block Bluetooth; adapters are powered off");
        }
    }

    /// When this returns, nothing that BlueZ says is missed any more.
    pub async fn start_monitoring(self: &Arc<Self>) -> Result<()> {
        let hearing = monitor::begin(self).await?;
        tracing::info!("BlueZ event monitor started");
        let backend = Arc::clone(self);
        self.tasks.spawn("bluez-link-rssi", async move {
            link_signal::run(&backend).await;
        });
        let backend = Arc::clone(self);
        self.tasks.spawn("bluez-gone-devices", async move {
            gone::run(&backend).await;
        });
        let backend = Arc::clone(self);
        self.tasks.spawn("bluez-monitor", async move {
            let mut first = Some(hearing);
            loop {
                let watched = async {
                    let hearing = match first.take() {
                        Some(hearing) => hearing,
                        None => monitor::begin(&backend).await?,
                    };
                    monitor::run(&backend, hearing).await
                };
                if let Err(error) = watched.await {
                    tracing::warn!(error = %error, "BlueZ event monitor is retrying");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                tracing::trace!("BlueZ change notification received");
                let _ = backend.changes.send(());
            }
        });
        Ok(())
    }

    async fn adapters(&self) -> Result<Vec<BluezAdapter>> {
        let mut adapters = Vec::new();
        for name in self
            .session
            .adapter_names()
            .await
            .backend_context("list BlueZ adapters")?
        {
            adapters.push(
                self.session
                    .adapter(&name)
                    .backend_context(&format!("open adapter {name}"))?,
            );
        }
        Ok(adapters)
    }

    async fn find_adapter(&self, key: &str) -> Result<BluezAdapter> {
        for adapter in self.adapters().await? {
            if adapter_key(&adapter).await? == key {
                return Ok(adapter);
            }
        }
        Err(say(
            Trouble::NotThere,
            "Bluetooth adapter is no longer available",
        ))
    }

    async fn find_device(&self, key: &str) -> Result<(BluezAdapter, BluezDevice)> {
        for adapter in self.adapters().await? {
            for address in adapter
                .device_addresses()
                .await
                .backend_context("list adapter devices")?
            {
                let device = adapter
                    .device(address)
                    .backend_context("open BlueZ device")?;
                if self.identities.device_key(adapter.name(), device.address()) == key {
                    return Ok((adapter, device));
                }
            }
        }
        Err(say(
            Trouble::NotThere,
            "Bluetooth device is no longer available",
        ))
    }

    async fn start_discovery(&self, adapter: BluezAdapter) -> Result<bool> {
        let name = adapter.name().to_string();
        let mut tasks = self.discovery_tasks.lock().await;
        if tasks.get(&name).is_some_and(|task| !task.is_finished()) {
            return Ok(false);
        }
        let mut events = adapter
            .discover_devices()
            .await
            .backend_context(&format!("start discovery on {name}"))?;
        tasks.insert(
            name,
            crate::task::spawn("bluez-discovery", async move {
                while events.next().await.is_some() {}
            }),
        );
        Ok(true)
    }

    /// Returns when BlueZ has ended them.
    async fn end_discoveries(&self) {
        self.stop_discovery(None).await;
        let searches = std::mem::take(&mut *self.ended_discoveries());
        for (name, search) in searches {
            let _ = search.await;
            if let Ok(adapter) = self.session.adapter(&name) {
                // Sends nothing, but waits for the end of the last search. Without that
                // the session could be gone before the answer of BlueZ comes.
                let _ = adapter.set_discovery_filter(Default::default()).await;
            }
        }
    }

    fn ended_discoveries(&self) -> std::sync::MutexGuard<'_, HashMap<String, JoinHandle<()>>> {
        self.ended_discoveries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    async fn stop_discovery(&self, adapter_name: Option<&str>) {
        let mut tasks = self.discovery_tasks.lock().await;
        let stopped: HashMap<_, _> = if let Some(name) = adapter_name {
            tasks.remove_entry(name).into_iter().collect()
        } else {
            std::mem::take(&mut *tasks)
        };
        drop(tasks);
        if !stopped.is_empty() {
            stopped.values().for_each(JoinHandle::abort);
            self.ended_discoveries().extend(stopped);
            let changes = self.changes.clone();
            self.tasks.spawn("bluetooth-cache-expiry", async move {
                tokio::time::sleep(CACHE_TTL).await;
                let _ = changes.send(());
            });
        }
    }
}

#[async_trait]
impl BluetoothBackend for BluezBackend {
    fn subscribe_changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        let _asks = self.snapshots.read().await;
        snapshot::build(self).await
    }

    async fn set_powered(&self, adapter_key: Option<&str>, powered: bool) -> Result<After> {
        tracing::info!(?adapter_key, powered, "setting Bluetooth adapter power");
        let set = match adapter_key {
            Some(key) => self.set_one_adapter_power(key, powered).await,
            None => self.set_all_adapter_power(powered).await,
        };
        if let Err(error) = set {
            self.remember_what_is_true().await;
            return Err(error);
        }
        Ok(after(self.remembered_snapshot().await))
    }

    async fn set_scanning(&self, adapter_key: Option<&str>, enabled: bool) -> Result<Snapshot> {
        tracing::info!(?adapter_key, enabled, "setting Bluetooth discovery state");
        match (adapter_key, enabled) {
            (Some(key), enabled) => {
                set_adapter_scanning(self, self.find_adapter(key).await?, enabled).await?
            }
            (None, true) => start_global_discovery(self).await?,
            (None, false) => self.stop_discovery(None).await,
        }
        self.snapshot().await
    }

    async fn adapter_operation(
        &self,
        adapter_key: &str,
        operation: &AdapterOperation,
    ) -> Result<()> {
        tracing::info!(%adapter_key, setting = setting_name(operation), "Bluetooth adapter operation started");
        let adapter = self.find_adapter(adapter_key).await?;
        let result = match operation {
            AdapterOperation::SetAlias(alias) => adapter.set_alias(alias.clone()).await,
            AdapterOperation::SetDiscoverable(on) => adapter.set_discoverable(*on).await,
            AdapterOperation::SetPairable(on) => adapter.set_pairable(*on).await,
            AdapterOperation::SetDiscoverableTimeout(seconds) => {
                adapter.set_discoverable_timeout(*seconds).await
            }
            AdapterOperation::SetPairableTimeout(seconds) => {
                adapter.set_pairable_timeout(*seconds).await
            }
        };
        let setting = setting_name(operation);
        result.backend_context(&format!("set {setting} of adapter {adapter_key}"))
    }

    async fn update_management(&self, change: &ManagementChange) -> Result<After> {
        self.management.update(change)?;
        let _ = self.changes.send(());
        Ok(after(self.snapshot().await))
    }

    async fn update_device_policy(
        &self,
        device_key: &str,
        change: &DevicePolicyChange,
    ) -> Result<After> {
        let gate = crate::task::device_gate(device_key);
        let _exclusive = gate.lock().await;
        let (_, device) = self.find_device(device_key).await?;
        if !bluez_result(device.is_paired().await, "read paired state for a policy")? {
            return Err(say(
                Trouble::NotPaired,
                "a device that is not paired is not remembered, and so has no policy",
            ));
        }
        // First, so that the policy is found again under this key.
        self.identities
            .promote_device(device.adapter_name(), device.address());
        self.identities.flush().await?;
        self.management.update_device_policy(device_key, change)?;
        let _ = self.changes.send(());
        Ok(after(self.snapshot().await))
    }

    async fn settled(&self, device_key: &str) {
        self.pairings.settled(device_key).await;
    }

    fn remember_audio_profile(&self, device_key: &str, profile_key: &str) -> Result<()> {
        // First, so that the policy is found again under this key.
        self.identities.keep(device_key)?;
        self.management.update_device_policy(
            device_key,
            &DevicePolicyChange {
                preferred_audio_profile_key: Some(Some(profile_key.into())),
                ..DevicePolicyChange::default()
            },
        )?;
        let _ = self.changes.send(());
        Ok(())
    }

    async fn obex_target(
        &self,
        device_key: &str,
        waits: &(dyn Fn() + Send + Sync),
    ) -> Result<ObexTarget> {
        tracing::debug!(%device_key, "resolving outgoing OBEX target");
        let gate = crate::task::device_gate(device_key);
        let _exclusive = match gate.try_lock() {
            Ok(exclusive) => exclusive,
            Err(_) => {
                waits();
                gate.lock().await
            }
        };
        let (adapter, device) = self.find_device(device_key).await?;
        let paired = bluez_result(device.is_paired().await, "read outgoing OBEX paired state")?;
        let blocked = bluez_result(
            device.is_blocked().await,
            "read outgoing OBEX blocked state",
        )?;
        validate_obex_send_state(paired, blocked)?;
        Ok(ObexTarget {
            source: adapter
                .address()
                .await
                .backend_context("read OBEX source address")?
                .to_string(),
            destination: device.address().to_string(),
        })
    }

    async fn obex_remote(&self, source: &str, destination: &str) -> Result<ObexRemote> {
        tracing::debug!("validating incoming OBEX remote");
        let source = parse_obex_address(source, "adapter")?;
        let destination = parse_obex_address(destination, "device")?;
        let adapter = find_adapter_address(self, source).await?;
        validated_obex_remote(&self.identities, &adapter, destination).await
    }

    async fn device_operation(
        &self,
        device_key: &str,
        operation: &DeviceOperation,
        progress: OperationProgress,
    ) -> Result<After> {
        tracing::info!(%device_key, operation = ?operation.kind(), "Bluetooth device operation started");
        let gate = crate::task::device_gate(device_key);
        let _exclusive = gate.lock().await;
        self.pairings.settled(device_key).await;
        if matches!(operation, DeviceOperation::Remove)
            && gone::is_left_over(self, device_key).await?
        {
            // BlueZ does not have it any more. What the daemon has of it goes in the same way.
            self.keyring.forget(device_key).await?;
            return Ok(after(self.nothing_is_left_of(device_key).await));
        }
        let (adapter, device) = self.find_device(device_key).await?;
        let _told_as_removed = matches!(operation, DeviceOperation::Remove)
            .then(|| self.goings.is_removed_here(device_key));
        let policy = self.management.device_policy(device_key);
        // Sony noise control is a separate vendor channel, not a Fast Pair control.
        if !(matches!(operation, DeviceOperation::SetNoiseControl(_))
            && self.sony_noise_control(device.address()).await)
        {
            validate_fast_pair_control_policy(operation, &policy)?;
        }
        let plan = operations::Plan::new(operation, &policy);
        let asked = matches!(
            operation,
            DeviceOperation::Disconnect | DeviceOperation::Remove
        )
        .then(|| self.management.expect_disconnected(device_key));
        let done = operations::DeviceEffects {
            backend: self,
            key: device_key,
            adapter: &adapter,
            device: &device,
            policy: &policy,
            progress: &progress,
        }
        .execute(plan)
        .await;
        let done = match asked {
            Some(asked) => asked.answered(done),
            None => done,
        };
        if let Err(error) = done {
            self.remember_what_is_true().await;
            return Err(error);
        }
        if matches!(operation, DeviceOperation::ProvisionFastPair { .. })
            && !policy.fast_pair_controls_enabled
        {
            self.management.update_device_policy(
                device_key,
                &DevicePolicyChange {
                    fast_pair_controls_enabled: Some(Some(true)),
                    ..DevicePolicyChange::default()
                },
            )?;
            let _ = self.changes.send(());
        }
        if matches!(operation, DeviceOperation::Remove) {
            return Ok(after(self.nothing_is_left_of(device_key).await));
        }
        Ok(after(self.remembered_snapshot().await))
    }
}

fn hardware_switch() -> anyhow::Error {
    say(
        Trouble::HardwareSwitch,
        "a switch on the machine holds Bluetooth off",
    )
}

/// For the journal. A name that somebody has given does not belong there.
const fn setting_name(operation: &AdapterOperation) -> &'static str {
    match operation {
        AdapterOperation::SetAlias(_) => "the alias",
        AdapterOperation::SetDiscoverable(_) => "discoverable",
        AdapterOperation::SetPairable(_) => "pairable",
        AdapterOperation::SetDiscoverableTimeout(_) => "the discoverable timeout",
        AdapterOperation::SetPairableTimeout(_) => "the pairable timeout",
    }
}

fn validate_fast_pair_control_policy(
    operation: &DeviceOperation,
    policy: &DevicePolicy,
) -> Result<()> {
    if !policy.fast_pair_controls_enabled
        && matches!(
            operation,
            DeviceOperation::SetMultipoint(_) | DeviceOperation::SetNoiseControl(_)
        )
    {
        return Err(say(
            Trouble::ControlsOff,
            "the controls of Fast Pair are switched off for this device",
        ));
    }
    Ok(())
}

async fn find_adapter_address(
    backend: &BluezBackend,
    address: bluer::Address,
) -> Result<BluezAdapter> {
    for adapter in backend.adapters().await? {
        if adapter
            .address()
            .await
            .backend_context("read adapter address")?
            == address
        {
            return Ok(adapter);
        }
    }
    Err(say(
        Trouble::NotThere,
        "incoming OBEX adapter is unavailable",
    ))
}

fn validate_obex_send_state(paired: bool, blocked: bool) -> Result<()> {
    if !paired {
        return Err(say(Trouble::NotPaired, "files go to paired devices only"));
    }
    if blocked {
        return Err(say(Trouble::Blocked, "files do not go to blocked devices"));
    }
    Ok(())
}

fn parse_obex_address(value: &str, role: &str) -> Result<bluer::Address> {
    value.parse().map_err(|error| {
        say(
            Trouble::NotTaken,
            format!("parse incoming OBEX {role} address: {error}"),
        )
    })
}

async fn validated_obex_remote(
    identities: &DeviceIdentityRegistry,
    adapter: &BluezAdapter,
    address: bluer::Address,
) -> Result<ObexRemote> {
    let device = adapter
        .device(address)
        .backend_context("open incoming OBEX device")?;
    let paired = bluez_result(device.is_paired().await, "read device paired state")?;
    let blocked = bluez_result(device.is_blocked().await, "read device blocked state")?;
    if !paired || blocked {
        let (why, message) = if blocked {
            (
                Trouble::Blocked,
                "incoming transfers are disabled for blocked Bluetooth devices",
            )
        } else {
            (
                Trouble::NotPaired,
                "incoming transfers require a paired Bluetooth device",
            )
        };
        return Err(say(why, message));
    }
    Ok(ObexRemote {
        device_key: identities.device_key(adapter.name(), device.address()),
        name: bluez_result(device.alias().await, "read device alias")?,
    })
}

async fn set_adapters_power(adapters: Vec<BluezAdapter>, powered: bool) -> Result<()> {
    let operation = if powered {
        "enable adapter power"
    } else {
        "disable adapter power"
    };
    for adapter in adapters {
        adapter
            .set_powered(powered)
            .await
            .backend_context(operation)?;
    }
    Ok(())
}

async fn start_global_discovery(backend: &BluezBackend) -> Result<()> {
    let mut started = Vec::new();
    let result = discover_powered_adapters(backend, &mut started).await;
    if result.is_err() {
        rollback_discovery(backend, &started).await;
    }
    result
}

async fn discover_powered_adapters(
    backend: &BluezBackend,
    started: &mut Vec<String>,
) -> Result<()> {
    let mut eligible = false;
    for adapter in backend.adapters().await? {
        if bluez_result(adapter.is_powered().await, "read adapter power")? {
            eligible = true;
            let name = adapter.name().to_string();
            if backend.start_discovery(adapter).await? {
                started.push(name);
            }
        }
    }
    if !eligible {
        return Err(say(
            Trouble::PoweredOff,
            "a search needs an adapter that is on",
        ));
    }
    Ok(())
}

async fn rollback_discovery(backend: &BluezBackend, adapter_names: &[String]) {
    for name in adapter_names {
        backend.stop_discovery(Some(name)).await;
    }
}

async fn set_adapter_scanning(
    backend: &BluezBackend,
    adapter: BluezAdapter,
    enabled: bool,
) -> Result<()> {
    if enabled {
        if !bluez_result(adapter.is_powered().await, "read adapter power")? {
            return Err(say(
                Trouble::PoweredOff,
                "a search needs an adapter that is on",
            ));
        }
        backend.start_discovery(adapter).await?;
    } else {
        backend.stop_discovery(Some(adapter.name())).await;
    }
    Ok(())
}

async fn adapter_key(adapter: &BluezAdapter) -> Result<String> {
    let address = adapter
        .address()
        .await
        .backend_context("read adapter identity")?;
    Ok(opaque_key("adapter", &address.to_string()))
}

pub(crate) fn opaque_key(kind: &str, identity: &str) -> String {
    let digest = Sha256::digest(identity.as_bytes());
    format!("{kind}-{}", hex::encode(&digest[..12]))
}

trait BluezResultExt<T> {
    fn backend_context(self, operation: &str) -> Result<T>;
}

impl<T> BluezResultExt<T> for bluer::Result<T> {
    fn backend_context(self, operation: &str) -> Result<T> {
        bluez_result(self, operation)
    }
}

/// The word for an error that comes from the bus and not from BlueZ. An error that says neither
/// that BlueZ is not there nor what else is wrong has none.
pub(crate) fn of_the_bus(name: &str) -> Option<Trouble> {
    let name = name.strip_prefix("org.freedesktop.DBus.Error.")?;
    match name {
        "ServiceUnknown" | "NameHasNoOwner" | "NoReply" | "Disconnected" => {
            Some(Trouble::BluezAway)
        }
        "Timeout" | "TimedOut" => Some(Trouble::Late),
        "LimitsExceeded" => Some(Trouble::Busy),
        name if name.starts_with("Spawn.") => Some(Trouble::BluezAway),
        _ => None,
    }
}

fn bluez_result<T>(result: bluer::Result<T>, operation: &str) -> Result<T> {
    result.map_err(|error| {
        let why = match error.kind {
            bluer::ErrorKind::AuthenticationCanceled
            | bluer::ErrorKind::AuthenticationFailed
            | bluer::ErrorKind::AuthenticationRejected
            | bluer::ErrorKind::NotAuthorized
            | bluer::ErrorKind::NotPermitted => Some(Trouble::Rejected),
            bluer::ErrorKind::AuthenticationTimeout => Some(Trouble::Late),
            bluer::ErrorKind::DoesNotExist | bluer::ErrorKind::NotFound => Some(Trouble::NotThere),
            bluer::ErrorKind::NotAvailable | bluer::ErrorKind::NotReady => Some(Trouble::BluezAway),
            bluer::ErrorKind::Internal(bluer::InternalErrorKind::DBusConnectionLost) => {
                Some(Trouble::BluezAway)
            }
            bluer::ErrorKind::Internal(bluer::InternalErrorKind::DBus(ref name)) => {
                of_the_bus(name)
            }
            bluer::ErrorKind::InvalidArguments
            | bluer::ErrorKind::InvalidLength
            | bluer::ErrorKind::InvalidOffset
            | bluer::ErrorKind::InvalidAddress(_)
            | bluer::ErrorKind::InvalidName(_) => Some(Trouble::NotTaken),
            _ => None,
        };
        tracing::warn!(%operation, ?why, %error, "BlueZ operation failed");
        let sentence = format!("{operation}: {error}");
        match why {
            Some(why) => say(why, sentence),
            None => anyhow::anyhow!(sentence),
        }
    })
}

#[cfg(test)]
mod tests;
