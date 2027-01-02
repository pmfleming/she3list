use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use crate::sync_dbus::{Connection, connection::Builder};
use anyhow::{Context, Result};
use nm_api::events::{PromptRetired, SecretEvent, SecretPrompt, SecretPromptFlags};
use nm_api::params::SecretProvideParams;
use nm_api::refusals::NotDelivered;
use nm_api::replies::{
    PersistenceStatus, SecretAnswer, SecretCapabilities, SecretProvided, SecretStorage,
};
use shelllist_daemon_core::socket::Secret;
use shelllist_daemon_tokio::frames::say;
use zbus::message::Header;

#[cfg(test)]
mod activation_tests;
mod lifecycle;
mod persistence;
#[cfg(test)]
mod regressions;
mod session;
mod storage;
mod watchers;
pub(crate) use lifecycle::watch_network_manager;
pub(crate) use watchers::watch;
use zbus::OwnedObjectPath;

use crate::daemon_runtime::DaemonRuntime;
use crate::generated::SECRET_TIMEOUT;
use crate::network_credentials::{
    self as credential_schema, SecretValue, accepts_plugin_secret_names,
    default_secret_key_for_setting, secret_keys_for,
};
use crate::nm::{ConnectionSettings, NM_DEST};
#[cfg(test)]
use crate::variant::value_string_map;

// AgentManager.Register accepts an identifier, not an object path. NM always
// calls agents at this standardized path, even when registration succeeded.
pub(crate) const SECRET_AGENT_OBJECT_PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";

const AGENT_MANAGER_PATH: &str = "/org/freedesktop/NetworkManager/AgentManager";
const AGENT_MANAGER_IFACE: &str = "org.freedesktop.NetworkManager.AgentManager";
const SECRET_AGENT_ID: &str = "nm-daemon";

// NM_SECRET_AGENT_GET_SECRETS_FLAG_*
const ALLOW_INTERACTION: u32 = 0x1;
const REQUEST_NEW: u32 = 0x2;

/// The one that keeps durable credentials.
const STORAGE_PROVIDER: &str = "networkmanager";

static REGISTERED: AtomicBool = AtomicBool::new(false);
static PENDING: OnceLock<Mutex<PendingRegistry>> = OnceLock::new();

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop")]
enum SecretAgentError {
    #[zbus(name = "NetworkManager.SecretAgent.UserCanceled")]
    UserCanceled(String),
    #[zbus(name = "NetworkManager.SecretAgent.NoSecrets")]
    NoSecrets(String),
    #[zbus(name = "DBus.Error.AccessDenied")]
    AccessDenied(String),
    #[zbus(name = "DBus.Error.Failed")]
    Failed(String),
}

type SecretResult<T> = Result<T, SecretAgentError>;

impl From<zbus::fdo::Error> for SecretAgentError {
    fn from(error: zbus::fdo::Error) -> Self {
        match error {
            zbus::fdo::Error::AccessDenied(message) => Self::AccessDenied(message),
            error => Self::Failed(error.to_string()),
        }
    }
}

/// Without a daemon, before it has one and after it, each call is an error.
#[derive(Default)]
pub(crate) struct SecretAgentInterface {
    runtime: Mutex<Weak<DaemonRuntime>>,
}

impl SecretAgentInterface {
    fn runtime(&self) -> Option<Arc<DaemonRuntime>> {
        crate::error::recover_lock(&self.runtime, "SecretAgent").upgrade()
    }

    async fn authorize(&self, header: &Header<'_>) -> zbus::fdo::Result<String> {
        let runtime = self
            .runtime()
            .ok_or_else(|| zbus::fdo::Error::Failed("SecretAgent stopped".into()))?;
        let conn = runtime.network_manager_connection();
        let owner = zbus::fdo::DBusProxy::new(conn.inner())
            .await?
            .get_name_owner(NM_DEST.try_into().expect("constant bus name"))
            .await?;
        if header.sender().map(|sender| sender.as_str()) != Some(owner.as_str())
            || !with_pending_registry(|registry| registry.is_current_owner(Some(owner.as_str())))
        {
            return Err(zbus::fdo::Error::AccessDenied(
                "SecretAgent caller is not the current NetworkManager owner".into(),
            ));
        }
        Ok(owner.to_string())
    }
}

/// Puts the agent on a connection of the daemon that is still to be made. NetworkManager may
/// call it in the moment in which it is registered. On a connection that stands already, the
/// first call can be lost, and NetworkManager then waits for two minutes.
pub(crate) fn with_agent(system: Builder<'_>) -> Builder<'_> {
    system.serve_at(SECRET_AGENT_OBJECT_PATH, SecretAgentInterface::default())
}

/// The agent on the connection of this daemon works for it from now on.
pub(crate) async fn export(runtime: &Arc<DaemonRuntime>) -> Result<()> {
    let system = runtime.network_manager_connection();
    let agent = system
        .inner()
        .object_server()
        .interface::<_, SecretAgentInterface>(SECRET_AGENT_OBJECT_PATH)
        .await
        .context("find the SecretAgent of nm-daemon on its connection")?;
    let agent = agent.get().await;
    *crate::error::recover_lock(&agent.runtime, "SecretAgent") = Arc::downgrade(runtime);
    Ok(())
}

/// Ends all that the owner of NetworkManager's name had, for another one. The secrets go first,
/// and [`hand_over`] brings no more of them for the old one.
fn retire_requests(owner: Option<String>) -> Vec<PendingEntry> {
    with_pending_registry(|registry| {
        session::clear(None);
        REGISTERED.store(false, Ordering::Release);
        registry.nm_owner = owner;
        for (_, cancelled) in registry.inflight.drain() {
            cancelled.store(true, Ordering::Release);
        }
        registry.requests.drain().map(|(_, entry)| entry).collect()
    })
}

fn change_network_manager_owner(runtime: &Arc<DaemonRuntime>, owner: Option<String>) {
    let cancelled = retire_requests(owner.clone());
    runtime.network_manager_owner_changed(owner.as_deref());
    cancelled.into_iter().for_each(PendingEntry::withdraw);
}

fn ensure_request_owner(request: &PendingSecretRequest) -> SecretResult<()> {
    if request.cancelled.load(Ordering::Acquire) {
        return Err(SecretAgentError::UserCanceled(
            "NetworkManager cancelled the secret request".into(),
        ));
    }
    ensure_secret_owner(request.nm_owner.as_deref()).map_err(Into::into)
}

fn ensure_secret_owner(owner: Option<&str>) -> zbus::fdo::Result<()> {
    with_pending_registry(|registry| registry.ensure_owner(owner))
}

/// Keeps secrets of NetworkManager for its next question. In one go with the look at the owner.
fn hand_over(owner: &str, path: &str, connection: &ConnectionSettings) -> zbus::fdo::Result<()> {
    with_pending_registry(|registry| {
        registry.ensure_owner(Some(owner))?;
        session::stage(owner, path, connection);
        Ok(())
    })
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl SecretAgentInterface {
    async fn get_secrets(
        &self,
        connection: ConnectionSettings,
        connection_path: OwnedObjectPath,
        setting_name: &str,
        hints: Vec<String>,
        flags: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<zbus::object_server::ResponseDispatchNotifier<ConnectionSettings>, SecretAgentError>
    {
        let mut request = PendingSecretRequest::new(connection_path, setting_name, hints, flags);
        let owner = self.authorize(&header).await?;
        request.nm_connection = self
            .runtime()
            .map(|runtime| runtime.network_manager_connection());
        request.prepare(&connection, owner)?;
        let request = Arc::new(request);
        let _credential_guard = request
            .activation
            .as_ref()
            .map(|scope| scope.track_credentials());
        // Register before scheduling work, not only when a prompt is needed.
        let inflight = InflightRegistration::new(&request)?;
        let asked = Arc::clone(&request);
        let answered = secret_worker(move || {
            let _inflight = inflight;
            let mut save = None;
            let connection = resolve_secret_request(
                &request,
                connection,
                apply_stored_secret,
                |request, connection| wait_for_secret_response(request, connection, &mut save),
            )?;
            Ok::<_, SecretAgentError>((connection, save))
        })
        .await;
        // However it ended without an answer for NetworkManager, nobody is left with a prompt.
        let (connection, save) = answered
            .and_then(|answered| ensure_delivery_live(&asked).map(|()| answered))
            .inspect_err(|_| asked.close())?;
        Ok(persistence::after_reply(connection, asked, save))
    }

    async fn cancel_get_secrets(
        &self,
        connection_path: OwnedObjectPath,
        setting_name: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.authorize(&header).await?;
        session::clear(Some(connection_path.as_str()));
        persistence::invalidate(connection_path.as_str());
        tracing::info!(%connection_path, setting_name, "NetworkManager cancelled SecretAgent request");
        let key = PendingSecretRequest::key_for(connection_path.as_str(), setting_name);
        if let Some(entry) = cancel_pending_by_key(&key) {
            entry.withdraw();
        }
        Ok(())
    }

    async fn save_secrets(
        &self,
        connection: ConnectionSettings,
        connection_path: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<zbus::object_server::ResponseDispatchNotifier<()>> {
        let owner = self.authorize(&header).await?;
        // This is a bounded live-request handoff, never a durable copy.
        hand_over(&owner, connection_path.as_str(), &connection)?;
        // NM can invoke this even for system-owned credentials. It must retain
        // those itself; this agent never acknowledges a durable agent save.
        // Rejecting every callback also covers opaque/unknown secret values
        // that the text-only transient handoff cannot represent.
        Err(zbus::fdo::Error::NotSupported(
            "Durable SecretAgent storage is unavailable; NetworkManager owns storage. Explicitly migrate agent-owned profiles.".into(),
        ))
    }

    async fn delete_secrets(
        &self,
        _connection: ConnectionSettings,
        connection_path: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let owner = self.authorize(&header).await?;
        session::clear(Some(connection_path.as_str()));
        persistence::invalidate(connection_path.as_str());
        ensure_secret_owner(Some(&owner))?;
        let cancelled =
            with_pending_registry(|registry| registry.cancel_connection(connection_path.as_str()));
        cancelled.into_iter().for_each(PendingEntry::withdraw);
        // NM owns deletion. Never recurse into NM or wait on a confirmation
        // that may itself be waiting for this callback. An empty NM commit
        // cannot restore an old response; cancellation/version fences retire it.
        // Legacy keyring items are untouched.
        Ok(())
    }
}

async fn secret_worker<T: Send + 'static, E: From<zbus::fdo::Error> + Send + 'static>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| zbus::fdo::Error::Failed("SecretAgent worker stopped".into()))?
}

fn resolve_secret_request(
    request: &Arc<PendingSecretRequest>,
    mut connection: ConnectionSettings,
    stored: impl FnOnce(&PendingSecretRequest, &mut ConnectionSettings) -> zbus::fdo::Result<bool>,
    interact: impl FnOnce(
        &Arc<PendingSecretRequest>,
        ConnectionSettings,
    ) -> SecretResult<ConnectionSettings>,
) -> SecretResult<ConnectionSettings> {
    ensure_delivery_live(request)?;
    // A fresh request must not reuse a password NetworkManager already rejected.
    if request.flags & REQUEST_NEW != 0 {
        session::clear(Some(&request.connection_path));
    }
    let complete = request.flags & REQUEST_NEW == 0 && stored(request, &mut connection)?;
    ensure_delivery_live(request)?;
    if complete {
        return Ok(connection);
    }
    // Fail before registering a pending request or emitting a frontend event.
    if request.flags & ALLOW_INTERACTION == 0 {
        return Err(SecretAgentError::NoSecrets(
            "no usable stored secret and interaction is prohibited".to_string(),
        ));
    }
    interact(request, connection)
}

fn apply_stored_secret(
    request: &PendingSecretRequest,
    connection: &mut ConnectionSettings,
) -> zbus::fdo::Result<bool> {
    let supplied = session::take(request, connection);
    apply_stored_values(request, connection, supplied)
}

fn apply_stored_values(
    request: &PendingSecretRequest,
    connection: &mut ConnectionSettings,
    stored: Vec<SecretValue>,
) -> zbus::fdo::Result<bool> {
    for secret in stored {
        // A partial native handoff may contain a freshly supplied password;
        // filling other keys from storage must never replace it with an old one.
        if !secret_value_present(request, connection, &secret.key) {
            apply_password(
                connection,
                &request.setting_name,
                &secret.key,
                secret.password.reveal_secret(),
            )?;
        }
    }
    Ok(request_values_complete(request, connection))
}

fn request_values_complete(
    request: &PendingSecretRequest,
    connection: &ConnectionSettings,
) -> bool {
    lacking_keys(request, connection).is_empty()
}

/// What was asked for and is not there yet.
fn lacking_keys(request: &PendingSecretRequest, connection: &ConnectionSettings) -> Vec<String> {
    let keys = request.secret_keys.iter();
    keys.filter(|key| !secret_value_present(request, connection, key))
        .cloned()
        .collect()
}

fn secret_value_present(
    request: &PendingSecretRequest,
    connection: &ConnectionSettings,
    key: &str,
) -> bool {
    credential_schema::text(connection, &request.setting_name, key)
        .is_some_and(|value| !value.is_empty())
}

fn wait_for_secret_response(
    request: &Arc<PendingSecretRequest>,
    mut connection: ConnectionSettings,
    save: &mut Option<persistence::Save>,
) -> SecretResult<ConnectionSettings> {
    let owners = with_pending_registry(|registry| registry.watchers.clone());
    ensure_delivery_live(request)?;
    if let Some(activation) = &request.activation {
        activation.note_frontend_availability(!owners.is_empty());
    }
    if owners.is_empty() {
        return Err(SecretAgentError::NoSecrets(
            "no frontend is subscribed to secret requests".into(),
        ));
    }
    let lacking = lacking_keys(request, &connection);
    let registration = publish_prompt(request, owners, lacking)?;
    let response = receive_live_response(&registration, request)?;
    if response.cancelled {
        request.close();
        request.stop(crate::activation::CredentialStop::Cancelled);
    }
    *save = apply_secret_response(&mut connection, request, response)?;
    Ok(connection)
}

/// Register the prompt for `owners` and announce it. A lost delivery owner
/// outranks either step's own failure.
fn publish_prompt(
    request: &Arc<PendingSecretRequest>,
    owners: Vec<String>,
    lacking: Vec<String>,
) -> SecretResult<PendingRegistration> {
    let registration = unless_delivery_lost(request, register_pending(request, owners, lacking))?;
    // Publication and NM cancellation share the registry lock: a cancelled lookup
    // cannot publish a prompt, nor can "requested" be queued after "cancelled".
    let published = with_pending_registry(|registry| {
        if !registry.requests.contains_key(&request.id) || !request.live() {
            return Err(SecretAgentError::UserCanceled(
                "secret request cancelled before prompting".into(),
            ));
        }
        request.open.store(true, Ordering::Release);
        emit_secret_event(SecretEvent::Requested(prompt_of(request)));
        Ok(())
    });
    unless_delivery_lost(request, published)?;
    Ok(registration)
}

fn unless_delivery_lost<T>(
    request: &PendingSecretRequest,
    result: SecretResult<T>,
) -> SecretResult<T> {
    result.or_else(|error| {
        ensure_delivery_live(request)?;
        Err(error)
    })
}

fn ensure_delivery_live(request: &PendingSecretRequest) -> SecretResult<()> {
    ensure_request_owner(request)?;
    if Instant::now() >= request.deadline {
        request.stop(crate::activation::CredentialStop::Expired);
        return Err(SecretAgentError::NoSecrets(
            "Credential entry deadline expired".into(),
        ));
    }
    if request
        .activation
        .as_ref()
        .is_some_and(|activation| !activation.live())
    {
        return Err(SecretAgentError::UserCanceled(
            "The owning activation ended".into(),
        ));
    }
    Ok(())
}

fn receive_live_response(
    registration: &PendingRegistration,
    request: &PendingSecretRequest,
) -> SecretResult<SecretResponse> {
    loop {
        ensure_delivery_live(request)?;
        let remaining = request.deadline.saturating_duration_since(Instant::now());
        match registration
            .receiver
            .recv_timeout(remaining.min(Duration::from_millis(100)))
        {
            Ok(response) => {
                ensure_delivery_live(request)?;
                return Ok(response);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                ensure_delivery_live(request)?;
                return Err(SecretAgentError::UserCanceled(
                    "Credential request retired".into(),
                ));
            }
        }
    }
}

pub(crate) fn capabilities() -> SecretCapabilities {
    capabilities_when(REGISTERED.load(Ordering::Relaxed))
}

pub(crate) fn capabilities_when(registered: bool) -> SecretCapabilities {
    SecretCapabilities {
        registered,
        agent_path: SECRET_AGENT_OBJECT_PATH.into(),
        storage: SecretStorage {
            provider: STORAGE_PROVIDER.into(),
            persistence_supported: true,
            default_save: true,
        },
    }
}

pub(crate) fn provide(owner: &str, params: SecretProvideParams) -> Result<SecretProvided> {
    let rejection = with_pending_registry(|registry| {
        let entry = registry.requests.get(&params.request_id)?;
        let asked = entry.owners.contains(owner) && entry.request.live();
        entry.rejection(&params).filter(|_| asked && !params.cancel)
    });
    if let Some(reason) = rejection {
        let words = match reason {
            NotDelivered::SaveRequired | NotDelivered::MigrationRequired => {
                "this retention choice cannot be honored by the current profile"
            }
            NotDelivered::Incomplete => "not every secret that was asked for is in the answer",
        };
        return Err(say(reason, words));
    }
    let (cancel, save) = (params.cancel, params.save);
    let accepted = remove_pending_for_owner(&params.request_id, owner).is_some_and(|sender| {
        let response = SecretResponse {
            password: params.password,
            values: params.values,
            save,
            cancelled: cancel,
        };
        sender.send(response).is_ok()
    });
    let (status, persistence_status) = match (accepted, cancel, save) {
        (true, true, _) => (SecretAnswer::Cancelled, PersistenceStatus::NotRequested),
        (true, false, true) => (SecretAnswer::Accepted, PersistenceStatus::Pending),
        (true, false, false) => (SecretAnswer::Accepted, PersistenceStatus::NotRequested),
        (false, _, _) => (SecretAnswer::Unavailable, PersistenceStatus::NotStarted),
    };
    Ok(SecretProvided {
        status,
        request_id: params.request_id,
        accepted,
        save_requested: save && !cancel,
        persistence_status,
    })
}

fn register_pending(
    request: &Arc<PendingSecretRequest>,
    owners: Vec<String>,
    lacking: Vec<String>,
) -> SecretResult<PendingRegistration> {
    let (tx, rx) = mpsc::channel();
    let displaced = with_pending_registry(|registry| {
        if !registry.is_current_owner(request.nm_owner.as_deref()) {
            return Err(SecretAgentError::Failed(
                "NetworkManager changed before secret registration".into(),
            ));
        }
        if request.cancelled.load(Ordering::Acquire) {
            return Err(SecretAgentError::UserCanceled(
                "secret request cancelled during lookup".into(),
            ));
        }
        if !request.live() {
            return Err(SecretAgentError::NoSecrets(
                "Credential request no longer belongs to a live activation".into(),
            ));
        }
        Ok(registry.insert(PendingEntry {
            request: Arc::clone(request),
            owners: owners.into_iter().collect(),
            lacking,
            sender: tx,
        }))
    })?;
    if let Some(displaced) = displaced {
        let request_id = &displaced.request.id;
        tracing::warn!(%request_id, key = %request.key, "replaced duplicate pending SecretAgent request");
        displaced.withdraw();
    }
    Ok(PendingRegistration {
        request_id: request.id.clone(),
        receiver: rx,
    })
}

fn remove_pending_for_owner(request_id: &str, owner: &str) -> Option<Sender<SecretResponse>> {
    with_pending_registry(|registry| registry.remove_for_owner(request_id, owner))
}

fn cancel_pending_by_key(key: &str) -> Option<PendingEntry> {
    with_pending_registry(|registry| registry.cancel_by_key(key))
}

/// Kept alive through lookup, frontend response, and completion. A late guard
/// must not remove a replacement request for the same connection/setting.
struct InflightRegistration {
    key: String,
    cancelled: Arc<AtomicBool>,
}

impl InflightRegistration {
    fn new(request: &PendingSecretRequest) -> SecretResult<Self> {
        with_pending_registry(|registry| {
            if !registry.is_current_owner(request.nm_owner.as_deref()) {
                return Err(SecretAgentError::Failed(
                    "NetworkManager changed before lookup".into(),
                ));
            }
            if let Some(before) = registry.cancel_by_key(&request.key) {
                before.withdraw();
            }
            registry
                .inflight
                .insert(request.key.clone(), Arc::clone(&request.cancelled));
            Ok(Self {
                key: request.key.clone(),
                cancelled: Arc::clone(&request.cancelled),
            })
        })
    }
}

impl Drop for InflightRegistration {
    fn drop(&mut self) {
        with_pending_registry(|registry| {
            if registry
                .inflight
                .get(&self.key)
                .is_some_and(|flag| Arc::ptr_eq(flag, &self.cancelled))
            {
                registry.inflight.remove(&self.key);
            }
        });
    }
}

fn pending() -> &'static Mutex<PendingRegistry> {
    PENDING.get_or_init(|| Mutex::new(PendingRegistry::default()))
}

fn with_pending_registry<T>(action: impl FnOnce(&mut PendingRegistry) -> T) -> T {
    let mut registry = match pending().lock() {
        Ok(registry) => registry,
        Err(poisoned) => {
            tracing::error!("recovering poisoned SecretAgent pending-request registry");
            poisoned.into_inner()
        }
    };
    action(&mut registry)
}

fn prompt_of(request: &PendingSecretRequest) -> SecretPrompt {
    let timeout = request.deadline.saturating_duration_since(Instant::now());
    SecretPrompt {
        request_id: request.id.clone(),
        connection_path: request.connection_path.clone(),
        setting_name: request.setting_name.clone(),
        hints: request.hints.clone(),
        secret_keys: request.secret_keys.clone(),
        primary_secret_key: Some(request.primary_secret_key().into()),
        flags: request.flags,
        flag_details: secret_flag_details(request.flags),
        plugin_defined_secret_names: accepts_plugin_secret_names(&request.setting_name),
        save_supported: request.save_supported,
        save_required: !request.policy.persistent.is_empty(),
        storage_provider: STORAGE_PROVIDER.into(),
        migration_required: request.policy.migration_required,
        timeout_ms: crate::deadline::duration_ms(timeout),
    }
}

/// NM_SECRET_AGENT_GET_SECRETS_FLAG_* decoded for the frontend, so a form can
/// tell a routine re-prompt from a user-requested one and honour a temporary
/// secret that must not be offered for saving.
fn secret_flag_details(flags: u32) -> SecretPromptFlags {
    SecretPromptFlags {
        allow_interaction: flags & ALLOW_INTERACTION != 0,
        request_new: flags & REQUEST_NEW != 0,
        user_requested: flags & 0x4 != 0,
        wps_pbc: flags & 0x8 != 0,
        only_system: flags & 0x80000000_u32 != 0,
        no_errors: flags & 0x40000000_u32 != 0,
    }
}

fn emit_secret_persistence(
    request_id: &str,
    connection_path: &str,
    outcome: SecretPersistenceOutcome,
) {
    let stored = match outcome {
        SecretPersistenceOutcome::Stored => true,
        SecretPersistenceOutcome::Failed(error) => {
            tracing::warn!(request_id, connection_path, %error, "NetworkManager did not keep a secret");
            false
        }
    };
    emit_secret_event(SecretEvent::Persistence {
        request_id: request_id.into(),
        stored,
        connection_path: connection_path.into(),
        storage_provider: STORAGE_PROVIDER.into(),
    });
}

fn emit_secret_event(event: SecretEvent) {
    watchers::tell(event);
}

fn apply_secret_response(
    connection: &mut ConnectionSettings,
    request: &Arc<PendingSecretRequest>,
    response: SecretResponse,
) -> SecretResult<Option<persistence::Save>> {
    reject_cancelled_response(response.cancelled)?;
    if let Some(reason) = request.policy.rejection(response.save) {
        return Err(SecretAgentError::NoSecrets(format!("{reason:?}")));
    }
    let mut values = response_values(request, response.password, response.values);
    values.retain(|key, value| {
        request.secret_keys.contains(key) && !value.reveal_secret().is_empty()
    });
    if values.is_empty() {
        return Err(SecretAgentError::NoSecrets(
            "secret request contained no requested values".to_string(),
        ));
    }
    apply_response_values(connection, request, &values)?;
    if !request_values_complete(request, connection) {
        return Err(SecretAgentError::NoSecrets(
            "not all requested secrets were supplied".into(),
        ));
    }
    if !response.save {
        return Ok(None);
    }
    Ok(Some(storage::prepare(request, connection, values)))
}

fn reject_cancelled_response(cancelled: bool) -> SecretResult<()> {
    if cancelled {
        return Err(SecretAgentError::UserCanceled(
            "secret request cancelled by frontend".to_string(),
        ));
    }
    Ok(())
}

fn response_values(
    request: &PendingSecretRequest,
    password: Option<Secret<String>>,
    mut values: SecretValues,
) -> SecretValues {
    if let Some(password) = password.filter(|password| !password.reveal_secret().is_empty()) {
        values
            .entry(request.primary_secret_key().to_string())
            .or_insert(password);
    }
    values
}

fn apply_response_values(
    connection: &mut ConnectionSettings,
    request: &PendingSecretRequest,
    values: &SecretValues,
) -> zbus::fdo::Result<()> {
    values.iter().try_for_each(|(key, value)| {
        apply_password(
            connection,
            &request.setting_name,
            key,
            value.reveal_secret(),
        )
    })
}

fn apply_password(
    connection: &mut ConnectionSettings,
    setting_name: &str,
    key: &str,
    password: &str,
) -> zbus::fdo::Result<()> {
    credential_schema::set_text(connection, setting_name, key, password).map_err(|_| {
        zbus::fdo::Error::NotSupported("Unsupported secret field or peer identity".into())
    })
}

fn connection_secret_values(
    connection: &ConnectionSettings,
) -> Vec<credential_schema::NamedSecret> {
    credential_schema::values(connection)
        .unwrap_or_default()
        .into_iter()
        .filter(|(section, key, _)| {
            credential_schema::flags(connection, section, key)
                .is_ok_and(|flags| flags & credential_schema::NOT_SAVED == 0)
        })
        .collect()
}

struct PendingSecretRequest {
    deadline: Instant,
    activation: Option<Arc<crate::activation::State>>,
    save_supported: bool,
    policy: storage::Policy,
    nm_connection: Option<Connection>,
    cancelled: Arc<AtomicBool>,
    /// Everyone who was asked shows a prompt for it.
    open: AtomicBool,
    nm_owner: Option<String>,
    id: String,
    key: String,
    connection_path: String,
    setting_name: String,
    hints: Vec<String>,
    secret_keys: Vec<String>,
    flags: u32,
}

impl PendingSecretRequest {
    fn new(
        connection_path: OwnedObjectPath,
        setting_name: &str,
        hints: Vec<String>,
        flags: u32,
    ) -> Self {
        let connection_path = connection_path.to_string();
        let secret_keys = secret_keys_for(setting_name, &hints);
        Self {
            deadline: Instant::now() + SECRET_TIMEOUT,
            activation: None,
            save_supported: true,
            policy: storage::Policy::default(),
            nm_connection: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            open: AtomicBool::new(false),
            nm_owner: None,
            id: crate::daemon_runtime::next_request_id("secret"),
            key: Self::key_for(&connection_path, setting_name),
            connection_path,
            setting_name: setting_name.to_string(),
            hints,
            secret_keys,
            flags,
        }
    }

    /// Bind policy and activation only after the caller has been authorized.
    fn prepare(&mut self, settings: &ConnectionSettings, owner: String) -> SecretResult<()> {
        if let Some(key) =
            credential_schema::wireless_secret_key(settings, &self.setting_name, &self.hints)
        {
            self.secret_keys = vec![key];
        }
        self.policy =
            storage::Policy::from_request(settings, &self.setting_name, &self.secret_keys)
                .map_err(|_| {
                    SecretAgentError::NoSecrets(
                        "Unsupported or ambiguous credential retention policy".into(),
                    )
                })?;
        self.save_supported = !self.policy.persistent.is_empty() && !self.policy.migration_required;
        persistence::invalidate(&self.connection_path);
        self.activation = crate::activation::find(&owner, settings, &self.connection_path);
        self.nm_owner = Some(owner);
        if let Some(activation) = &self.activation {
            self.deadline = self.deadline.min(activation.credential_deadline());
        }
        Ok(())
    }

    fn live(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && Instant::now() < self.deadline
            && self
                .activation
                .as_ref()
                .is_none_or(|activation| activation.live())
    }

    /// Tells everyone who was asked that there is nothing to answer any more. Each prompt is
    /// closed once, whatever ends after it.
    fn close(&self) {
        if self.open.swap(false, Ordering::AcqRel) {
            emit_secret_event(SecretEvent::Cancelled {
                request_id: self.id.clone(),
                reason: self.retired(),
            });
        }
    }

    /// Why nobody needs the answer, when it was neither withdrawn nor refused.
    fn retired(&self) -> Option<PromptRetired> {
        if self.cancelled.load(Ordering::Acquire) {
            None
        } else if Instant::now() >= self.deadline {
            Some(PromptRetired::Expired)
        } else if self.activation.as_ref().is_some_and(|it| !it.live()) {
            Some(PromptRetired::ActivationFinished)
        } else {
            None
        }
    }

    fn stop(&self, reason: crate::activation::CredentialStop) {
        if let Some(activation) = &self.activation {
            activation.stop(reason);
        }
    }

    fn key_for(connection_path: &str, setting_name: &str) -> String {
        format!("{connection_path}\n{setting_name}")
    }

    fn primary_secret_key(&self) -> &str {
        self.secret_keys
            .first()
            .map(String::as_str)
            .unwrap_or_else(|| default_secret_key_for_setting(&self.setting_name))
    }
}

/// The values by the names that NetworkManager has for them.
type SecretValues = BTreeMap<String, Secret<String>>;

struct SecretResponse {
    password: Option<Secret<String>>,
    values: SecretValues,
    save: bool,
    cancelled: bool,
}

impl SecretResponse {
    fn cancelled() -> Self {
        Self {
            password: None,
            values: SecretValues::new(),
            save: false,
            cancelled: true,
        }
    }
}

enum SecretPersistenceOutcome {
    Stored,
    Failed(String),
}

struct PendingEntry {
    request: Arc<PendingSecretRequest>,
    owners: HashSet<String>,
    /// Without these there is no answer for NetworkManager.
    lacking: Vec<String>,
    sender: Sender<SecretResponse>,
}

impl PendingEntry {
    /// Nobody is to answer it any more. Who waits for the answer knows at once.
    fn withdraw(self) {
        let _ = self.sender.send(SecretResponse::cancelled());
        self.request.close();
    }

    /// Why this answer is not handed on, as far as that can be said before it is.
    fn rejection(&self, answer: &SecretProvideParams) -> Option<NotDelivered> {
        let is_there = |value: &Secret<String>| !value.reveal_secret().is_empty();
        let password = answer.password.as_ref().filter(|it| is_there(it));
        let offers = |key: &String| {
            answer.values.get(key).is_some_and(is_there)
                || password.is_some() && key == self.request.primary_secret_key()
        };
        let is_whole =
            self.request.secret_keys.iter().any(offers) && self.lacking.iter().all(offers);
        let rejected = self.request.policy.rejection(answer.save);
        rejected.or_else(|| (!is_whole).then_some(NotDelivered::Incomplete))
    }
}

#[derive(Default)]
struct PendingRegistry {
    inflight: HashMap<String, Arc<AtomicBool>>,
    nm_owner: Option<String>,
    requests: HashMap<String, PendingEntry>,
    /// Who watches `wifi.secret`, once for each watch.
    watchers: Vec<String>,
}

impl PendingRegistry {
    fn is_current_owner(&self, owner: Option<&str>) -> bool {
        self.nm_owner.as_deref() == owner
    }

    fn ensure_owner(&self, owner: Option<&str>) -> zbus::fdo::Result<()> {
        if self.is_current_owner(owner) {
            return Ok(());
        }
        Err(zbus::fdo::Error::Failed(
            "NetworkManager changed during the secret request".into(),
        ))
    }

    /// Gives the one that had its place.
    fn insert(&mut self, entry: PendingEntry) -> Option<PendingEntry> {
        let displaced = self.remove_by_key(&entry.request.key);
        let request_id = entry.request.id.clone();
        if let Some(replaced) = self.requests.insert(request_id.clone(), entry) {
            tracing::warn!(%request_id, "replaced colliding SecretAgent request id");
            replaced.withdraw();
        }
        displaced
    }

    fn remove_for_owner(
        &mut self,
        request_id: &str,
        owner: &str,
    ) -> Option<Sender<SecretResponse>> {
        let authorized = self
            .requests
            .get(request_id)
            .is_some_and(|entry| entry.owners.contains(owner));
        if !authorized {
            return None;
        }
        let entry = self.requests.remove(request_id)?;
        entry.request.live().then_some(entry.sender)
    }

    fn cancel_by_key(&mut self, key: &str) -> Option<PendingEntry> {
        if let Some(cancelled) = self.inflight.get(key) {
            cancelled.store(true, Ordering::Release);
        }
        self.remove_by_key(key)
    }

    fn cancel_connection(&mut self, path: &str) -> Vec<PendingEntry> {
        for (key, cancelled) in &self.inflight {
            if key
                .split_once('\n')
                .is_some_and(|(connection, _)| connection == path)
            {
                cancelled.store(true, Ordering::Release);
            }
        }
        let keys = self
            .requests
            .values()
            .filter(|entry| entry.request.connection_path == path)
            .map(|entry| entry.request.key.clone())
            .collect::<Vec<_>>();
        keys.into_iter()
            .filter_map(|key| self.cancel_by_key(&key))
            .collect()
    }

    fn remove_by_key(&mut self, key: &str) -> Option<PendingEntry> {
        let request_id = self
            .requests
            .iter()
            .find_map(|(id, entry)| (entry.request.key == key).then(|| id.clone()))?;
        self.requests.remove(&request_id)
    }
}

struct PendingRegistration {
    request_id: String,
    receiver: Receiver<SecretResponse>,
}

impl Drop for PendingRegistration {
    fn drop(&mut self) {
        with_pending_registry(|registry| registry.requests.remove(&self.request_id));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use super::{
        PendingSecretRequest, Secret, SecretResponse, SecretValue, apply_secret_response,
        register_pending, storage,
    };
    use crate::nm::ConnectionSettings;
    #[test]
    fn nm_cancellation_during_lookup_prevents_prompt_and_stored_reply() {
        use zbus::DBusError;
        for complete in [false, true] {
            let mut request = pending_request("early-cancel", "early-cancel-key");
            request.flags = super::ALLOW_INTERACTION;
            let key = request.key.clone();
            let guard = super::InflightRegistration::new(&request).unwrap();
            let (entered, started) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let _guard = guard;
                super::resolve_secret_request(
                    &Arc::new(request),
                    ConnectionSettings::new(),
                    |_, _| {
                        entered.send(()).unwrap();
                        wait.recv_timeout(Duration::from_secs(2)).unwrap();
                        Ok(complete)
                    },
                    |_, _| panic!("cancelled lookup published a frontend prompt"),
                )
            });
            started.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(
                super::cancel_pending_by_key(&key).is_none(),
                "no frontend prompt exists yet"
            );
            release.send(()).unwrap();
            let error = worker.join().unwrap().unwrap_err();
            assert_eq!(
                error.name().as_str(),
                "org.freedesktop.NetworkManager.SecretAgent.UserCanceled"
            );
            super::with_pending_registry(|registry| {
                assert!(!registry.inflight.contains_key(&key));
                assert!(!registry.requests.contains_key("early-cancel"));
            });
        }
    }

    #[test]
    fn cancelled_lookup_cannot_register_and_old_guard_cannot_remove_replacement() {
        let old = Arc::new(pending_request("old-lookup", "replaced-lookup-key"));
        let current = Arc::new(pending_request("new-lookup", "replaced-lookup-key"));

        let old_guard = super::InflightRegistration::new(&old).unwrap();
        let current_guard = super::InflightRegistration::new(&current).unwrap();
        assert!(matches!(
            register_pending(&old, vec![":1.1".into()], Vec::new()),
            Err(super::SecretAgentError::UserCanceled(_))
        ));
        drop(old_guard);
        super::cancel_pending_by_key(&current.key);
        assert!(current.cancelled.load(std::sync::atomic::Ordering::Acquire));
        assert!(matches!(
            register_pending(&current, vec![":1.1".into()], Vec::new()),
            Err(super::SecretAgentError::UserCanceled(_))
        ));
        drop(current_guard);
    }

    #[test]
    fn stored_secrets_must_cover_all_hints_before_suppressing_prompt() {
        for (setting, complete, password) in [
            ("802-1x", false, "fresh-password"),
            ("802-1x", true, "stored-password"),
            ("vpn", false, "fresh-password"),
            ("vpn", true, "stored-password"),
        ] {
            let mut request = pending_request("multi-key", "multi-key-key");
            request.setting_name = setting.into();
            request.secret_keys = vec!["password".into(), "pin".into()];
            request.flags = super::ALLOW_INTERACTION;
            request.save_supported = false;
            let mut prompted = false;
            let connection = super::resolve_secret_request(
                &Arc::new(request),
                ConnectionSettings::new(),
                |request, connection| {
                    if !complete {
                        super::apply_password(connection, setting, "password", "fresh-password")?;
                    }
                    let mut stored = vec![SecretValue {
                        key: "password".into(),
                        password: Secret::new("stored-password".into()),
                    }];
                    if complete {
                        stored.push(SecretValue {
                            key: "pin".into(),
                            password: Secret::new("1234".into()),
                        });
                    }
                    super::apply_stored_values(request, connection, stored)
                },
                |request, mut connection| {
                    prompted = true;
                    // Supplying only the missing key preserves the stored password.
                    let deferred = apply_secret_response(
                        &mut connection,
                        request,
                        SecretResponse {
                            password: None,
                            values: BTreeMap::from([
                                ("pin".into(), Secret::new("1234".into())),
                                ("not-requested".into(), Secret::new("ignored".into())),
                            ]),
                            save: true,
                            cancelled: false,
                        },
                    )?;
                    assert!(matches!(
                        deferred.unwrap()(&std::sync::atomic::AtomicBool::new(false)),
                        super::SecretPersistenceOutcome::Failed(_)
                    ));
                    Ok(connection)
                },
            )
            .unwrap();
            assert_eq!(prompted, !complete);
            let values = if setting == "vpn" {
                super::value_string_map(&connection[setting]["secrets"]).unwrap()
            } else {
                connection[setting]
                    .iter()
                    .map(|(key, value)| (key.as_str(), <&str>::try_from(value).unwrap()))
                    .collect()
            };
            assert_eq!(
                values,
                HashMap::from([("password", password), ("pin", "1234")])
            );
        }
    }

    fn pending_request(id: &str, key: &str) -> PendingSecretRequest {
        PendingSecretRequest {
            deadline: Instant::now() + super::SECRET_TIMEOUT,
            activation: None,
            save_supported: true,
            policy: storage::Policy::default(),
            nm_connection: None,
            cancelled: Default::default(),
            open: Default::default(),
            nm_owner: None,
            id: id.to_string(),
            key: key.to_string(),
            connection_path: "/test/connection".to_string(),
            setting_name: "802-11-wireless-security".to_string(),
            hints: Vec::new(),
            secret_keys: vec!["psk".to_string()],
            flags: 0,
        }
    }
}

/// One of each that a daemon can leave behind in its process.
#[cfg(test)]
pub(crate) mod leftovers {
    use super::{
        Arc, AtomicBool, Ordering, OwnedObjectPath, PendingEntry, PendingRegistration,
        PendingSecretRequest, persistence, session, with_pending_registry,
    };
    use crate::nm::ConnectionSettings;
    use crate::variant::value_map;

    const PROFILE: &str = "/org/freedesktop/NetworkManager/Settings/1";

    pub(crate) struct Left {
        owner: String,
        settings: ConnectionSettings,
        request: PendingRegistration,
        lookup: Arc<AtomicBool>,
        save: Arc<AtomicBool>,
    }

    /// True once the daemon knows its NetworkManager, which ends what was before.
    pub(crate) fn is_settled() -> bool {
        with_pending_registry(|registry| registry.nm_owner.is_some())
    }

    pub(crate) fn leave() -> anyhow::Result<Left> {
        let path = OwnedObjectPath::try_from(PROFILE)?;
        let wifi = "802-11-wireless-security";
        let request = Arc::new(PendingSecretRequest::new(path, wifi, Vec::new(), 0));
        let (id, lookup) = (request.id.clone(), Arc::clone(&request.cancelled));
        let (sender, receiver) = std::sync::mpsc::channel();
        with_pending_registry(|registry| {
            registry
                .inflight
                .insert(request.key.clone(), lookup.clone());
            registry.insert(PendingEntry {
                request,
                owners: Default::default(),
                lacking: Vec::new(),
                sender,
            });
        });
        let settings = ConnectionSettings::from([
            ("connection".into(), value_map([("uuid", "a-uuid".into())])?),
            (
                wifi.into(),
                value_map([
                    ("key-mgmt", "wpa-psk".into()),
                    ("psk", "invented passphrase".into()),
                ])?,
            ),
        ]);
        let owner = with_pending_registry(|registry| registry.nm_owner.clone()).unwrap();
        super::hand_over(&owner, PROFILE, &settings)?;
        Ok(Left {
            owner,
            settings,
            request: PendingRegistration {
                request_id: id,
                receiver,
            },
            lookup,
            save: persistence::ticket(PROFILE),
        })
    }

    /// Lookups, requests, handed over secrets and queued saves.
    pub(crate) fn count() -> [usize; 4] {
        let [lookups, requests] =
            with_pending_registry(|it| [it.inflight.len(), it.requests.len()]);
        [lookups, requests, session::count(), persistence::count()]
    }

    impl Left {
        /// The same NetworkManager, with a secret that comes too late.
        pub(crate) fn is_refused(&self) -> bool {
            super::hand_over(&self.owner, PROFILE, &self.settings).is_err()
        }

        /// Who waited for them knows that they are over.
        pub(crate) fn is_retired(&self) -> bool {
            self.request.receiver.recv().is_ok_and(|it| it.cancelled)
                && self.lookup.load(Ordering::Acquire)
                && self.save.load(Ordering::Acquire)
        }
    }
}
