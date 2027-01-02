use std::{
    sync::{
        Arc, RwLock, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use async_trait::async_trait;
use bluer::agent::AgentHandle;
use bt_api::{
    bluetooth::After,
    model::Snapshot,
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange},
    refusals::Trouble,
    requests::PromptEnd,
};
use futures::StreamExt;
use shelllist_daemon_tokio::frames::say;
use tokio::sync::{Mutex, broadcast};

use crate::{
    Config,
    backend::{BluetoothBackend, ObexRemote, ObexTarget, OperationProgress},
    identity::DeviceIdentityRegistry,
    keyring::Keyring,
    management::ManagementStore,
    pairing::PairingBroker,
    task::{Stopping, within},
};

use super::BluezBackend;

mod owner;
#[cfg(test)]
mod tests;

// A candidate owns workers before publication. Cancellation while registering
// its agent or restoring startup policy must not leave Arc-owned workers alive.
struct Candidate {
    backend: Arc<BluezBackend>,
    installed: bool,
}

impl Drop for Candidate {
    fn drop(&mut self) {
        if !self.installed {
            self.backend.abort();
        }
    }
}

/// How long the end of the daemon waits for BlueZ.
const STOP_LIMIT: Duration = Duration::from_secs(3);
/// The same for its own tasks, which take no time to end, and for the disk.
const QUICK: Duration = Duration::from_secs(1);
const SAVE_LIMIT: Duration = Duration::from_secs(5);

/// Rebuilds the BlueZ backend and pairing agent when the BlueZ bus owner changes.
/// Callers receive typed unavailability errors while recovery is in progress.
pub struct RecoveringBackend {
    config: Config,
    current: RwLock<Option<Arc<BluezBackend>>>,
    identities: Arc<DeviceIdentityRegistry>,
    management: Arc<ManagementStore>,
    /// Of the session, and so not of a generation.
    keyring: Arc<Keyring>,
    changes: broadcast::Sender<()>,
    agent: Mutex<Option<AgentHandle>>,
    available: AtomicBool,
    recovery: crate::task::TaskGroup,
    /// Those that were begun, and those that were there.
    begun: AtomicUsize,
    opened: AtomicUsize,
    generations: std::sync::Mutex<Vec<Weak<BluezBackend>>>,
}

impl RecoveringBackend {
    /// Load durable state without contacting BlueZ. Recovery initializes the first generation.
    pub fn load(config: &Config) -> Result<Arc<Self>> {
        let (changes, _) = broadcast::channel(64);
        let identities = DeviceIdentityRegistry::configured(config)?;
        Ok(Arc::new(Self {
            current: RwLock::new(None),
            keyring: Arc::new(Keyring::new(Arc::clone(&identities), changes.clone())),
            identities,
            management: Arc::new(ManagementStore::configured(config)?),
            config: config.clone(),
            changes,
            agent: Mutex::new(None),
            available: AtomicBool::new(false),
            recovery: crate::task::TaskGroup::default(),
            begun: AtomicUsize::new(0),
            opened: AtomicUsize::new(0),
            generations: Default::default(),
        }))
    }

    /// How many sessions with BlueZ were there so far, and how many were given up before.
    pub(crate) fn sessions(&self) -> (usize, usize) {
        let opened = self.opened.load(Ordering::Relaxed);
        (opened, self.begun.load(Ordering::Relaxed) - opened)
    }

    fn known_generations(&self) -> std::sync::MutexGuard<'_, Vec<Weak<BluezBackend>>> {
        self.generations.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What was made of these sessions, and may still be there.
    pub(crate) fn generations(&self) -> Vec<Weak<BluezBackend>> {
        std::mem::take(&mut *self.known_generations())
    }

    pub fn identity_registry(&self) -> Arc<DeviceIdentityRegistry> {
        Arc::clone(&self.identities)
    }

    pub(crate) fn keyring(&self) -> Arc<Keyring> {
        Arc::clone(&self.keyring)
    }

    fn current(&self) -> Result<Arc<BluezBackend>> {
        let current = self
            .current
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        if self.available.load(Ordering::Acquire)
            && let Some(backend) = current.as_ref()
        {
            return Ok(Arc::clone(backend));
        }
        Err(say(Trouble::BluezAway, "BlueZ is recovering"))
    }

    fn forward_changes(&self, backend: Arc<BluezBackend>) {
        let receiver = backend.subscribe_changes();
        let changes = self.changes.clone();
        backend.tasks.spawn(
            "recovering-bluez-change-forwarder",
            shelllist_daemon_tokio::forward_broadcast(receiver, move |_| {
                // Both a change and a gap require a fresh snapshot.
                let _ = changes.send(());
                std::future::ready(())
            }),
        );
    }

    /// Until the daemon stops. From then on nothing is written to BlueZ or to a device that
    /// only the daemon wants.
    pub(crate) fn start_recovery(
        self: &Arc<Self>,
        pairing: Arc<PairingBroker>,
        stopping: Stopping,
    ) {
        let backend = Arc::clone(self);
        self.recovery.spawn("bluez-session-recovery", async move {
            let recovering = backend.recover_until_dropped(&pairing);
            stopping.unless(recovering).await;
            pairing.close();
            // Also one that is being replaced.
            let current = backend.current.read().unwrap_or_else(|p| p.into_inner());
            if let Some(current) = current.as_ref() {
                current.close();
            }
        });
    }

    async fn recover_until_dropped(&self, pairing: &Arc<PairingBroker>) {
        loop {
            if let Err(error) = self.monitor_owner(Arc::clone(pairing)).await {
                // Setup/stream failure is not proof that the last backend is live.
                self.invalidate(pairing);
                self.stop_generation().await;
                tracing::warn!(%error, "BlueZ recovery monitor is retrying");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Ends the watch over BlueZ and everything that runs for it.
    pub(crate) async fn shutdown(&self, pairing: &PairingBroker) -> Result<()> {
        // First: BlueZ still hears that nobody will confirm.
        within(QUICK, "the prompts", pairing.shutdown()).await;
        within(QUICK, "the watch over BlueZ", self.recovery.shutdown()).await;
        self.available.store(false, Ordering::Release);
        let stopped = tokio::time::timeout(STOP_LIMIT, self.stop_generation()).await;
        if stopped.is_err() {
            tracing::warn!("BlueZ did not answer while bt-daemon stops; leaving it");
            let previous = self
                .current
                .write()
                .unwrap_or_else(|poison| poison.into_inner())
                .take();
            if let Some(previous) = previous {
                previous.abort();
            }
            if let Ok(mut agent) = self.agent.try_lock() {
                agent.take();
            }
        }
        // Last: until here something may have been learned. The disk may be busy.
        within(SAVE_LIMIT, "the known devices", self.identities.flush())
            .await
            .context("the known devices were not saved in time")?
    }

    fn invalidate(&self, pairing: &PairingBroker) {
        self.available.store(false, Ordering::Release);
        pairing.cancel_all(PromptEnd::BluezAway);
        let _ = self.changes.send(());
    }

    async fn stop_generation(&self) {
        // Keep the retiring generation reachable until shutdown completes. An
        // owner change can cancel this future; the next pass must finish cleanup.
        let previous = self
            .current
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(previous) = previous {
            previous.shutdown().await;
        }
        self.current
            .write()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        self.agent.lock().await.take();
    }

    async fn monitor_owner(&self, pairing: Arc<PairingBroker>) -> Result<()> {
        let connection = zbus::Connection::system()
            .await
            .context("connect BlueZ recovery monitor to system D-Bus")?;
        let proxy = zbus::Proxy::new(
            &connection,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .await
        .context("create BlueZ recovery owner proxy")?;
        let changes = proxy
            .receive_signal("NameOwnerChanged")
            .await
            .context("subscribe to BlueZ owner changes")?;
        // Subscribe before checking current ownership so startup does not depend on
        // a future NameOwnerChanged signal, and owner transitions cannot be missed.
        let present: bool = proxy
            .call("NameHasOwner", &("org.bluez",))
            .await
            .context("query initial BlueZ owner")?;
        let initial_owner = if present { "initial" } else { "" }.to_string();
        let events = changes.map(|message| {
            message
                .body()
                .deserialize()
                .context("decode BlueZ owner change")
        });
        owner::drive(events, Some(initial_owner), |new_owner| {
            self.invalidate(&pairing);
            let pairing = &pairing;
            async move {
                self.stop_generation().await;
                if new_owner.is_empty() {
                    tracing::warn!(
                        "BlueZ disappeared; retaining daemon API while waiting for recovery"
                    );
                } else {
                    self.recover(pairing).await;
                }
            }
        })
        .await
    }

    async fn recover(&self, pairing: &Arc<PairingBroker>) {
        tracing::info!("BlueZ appeared; rebuilding Bluetooth backend");
        loop {
            match self.replacement(pairing).await {
                Ok((mut replacement, agent)) => {
                    *self.agent.lock().await = Some(agent);
                    *self
                        .current
                        .write()
                        .unwrap_or_else(|poison| poison.into_inner()) =
                        Some(Arc::clone(&replacement.backend));
                    self.forward_changes(Arc::clone(&replacement.backend));
                    replacement.installed = true;
                    self.available.store(true, Ordering::Release);
                    let _ = self.changes.send(());
                    tracing::info!("Bluetooth backend recovered without restarting bt-daemon");
                    return;
                }
                Err(error) => {
                    tracing::warn!(%error, "Bluetooth backend recovery is retrying");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn replacement(&self, pairing: &Arc<PairingBroker>) -> Result<(Candidate, AgentHandle)> {
        // Before it is there: one that is given up halfway counts too.
        self.begun.fetch_add(1, Ordering::Relaxed);
        let session = super::open_session().await?;
        self.opened.fetch_add(1, Ordering::Relaxed);
        let replacement = Candidate {
            backend: Arc::new(
                BluezBackend::with_state(
                    session,
                    Arc::clone(&self.identities),
                    Arc::clone(&self.management),
                    Arc::clone(&self.keyring),
                    &self.config,
                )
                .await?,
            ),
            installed: false,
        };
        {
            let mut generations = self.known_generations();
            generations.retain(|it| it.strong_count() > 0);
            generations.push(Arc::downgrade(&replacement.backend));
        }
        let agent = replacement
            .backend
            .register_agent(pairing.agent())
            .await
            .context("restore the Bluetooth pairing agent")?;
        replacement.backend.apply_startup_policy().await;
        // Before anybody is told that BlueZ is there.
        let monitoring = replacement.backend.start_monitoring().await;
        monitoring.context("listen to BlueZ")?;
        replacement.backend.start_lifecycle_monitoring();
        Ok((replacement, agent))
    }
}

macro_rules! impl_recovering_backend {
    ($(fn $name:ident($($argument:ident: $type:ty),*) -> $output:ty;)+) => {
        #[async_trait]
        impl BluetoothBackend for RecoveringBackend {
            fn subscribe_changes(&self) -> broadcast::Receiver<()> {
                self.changes.subscribe()
            }

            fn remember_audio_profile(&self, device_key: &str, profile_key: &str) -> Result<()> {
                self.current()?.remember_audio_profile(device_key, profile_key)
            }

            async fn settled(&self, device_key: &str) {
                if let Ok(current) = self.current() {
                    current.settled(device_key).await;
                }
            }

            $(async fn $name(&self, $($argument: $type),*) -> Result<$output> {
                self.current()?.$name($($argument),*).await
            })+
        }
    };
}

impl_recovering_backend! {
    fn snapshot() -> Snapshot;
    fn set_powered(adapter_key: Option<&str>, powered: bool) -> After;
    fn set_scanning(adapter_key: Option<&str>, enabled: bool) -> Snapshot;
    fn adapter_operation(adapter_key: &str, operation: &AdapterOperation) -> ();
    fn update_management(change: &ManagementChange) -> After;
    fn update_device_policy(device_key: &str, change: &DevicePolicyChange) -> After;
    fn obex_target(device_key: &str, waits: &(dyn Fn() + Send + Sync)) -> ObexTarget;
    fn obex_remote(source: &str, destination: &str) -> ObexRemote;
    fn device_operation(device_key: &str, operation: &DeviceOperation, progress: OperationProgress) -> After;
}
