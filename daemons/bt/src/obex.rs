use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use bt_api::{
    refusals::{Fault, NoRequest, NotSent, Trouble},
    requests::{Direction, File, FileState, MOST_COMING, MOST_COMING_OF_ONE},
};
use futures::StreamExt;
use shelllist_daemon_core::socket::{Answer, Refused};
use shelllist_daemon_tokio::frames::say;
use tokio::sync::{Mutex, oneshot};
use zbus::{DBusError, ObjectPath, OwnedObjectPath, OwnedVariant, Variant, fdo::PropertiesProxy};

use crate::{
    backend::{BluetoothBackend, ObexRemote, ObexTarget, fault},
    board::Board,
    places::{Place, Places},
    task::{Stopping, TaskGroup},
};

mod authorization;
#[cfg(test)]
mod lifecycle_tests;

const BUS_NAME: &str = "org.bluez.obex";
const OBJECT_PATH: &str = "/org/bluez/obex";
const CLIENT_INTERFACE: &str = "org.bluez.obex.Client1";
const AGENT_MANAGER_INTERFACE: &str = "org.bluez.obex.AgentManager1";
const PUSH_INTERFACE: &str = "org.bluez.obex.ObjectPush1";
const TRANSFER_INTERFACE: &str = "org.bluez.obex.Transfer1";
const SESSION_INTERFACE: &str = "org.bluez.obex.Session1";
/// Session-bus object path for the optional incoming-transfer authorization agent.
pub const AGENT_PATH: &str = "/org/laufan/BluetoothDaemon/ObexAgent";
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(60);

/// A transfer as obexd has it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Queued,
    Active,
    Suspended,
    Complete,
    Cancelled,
    Failed,
}

impl Status {
    fn from_obexd(status: &str) -> Self {
        match status {
            "queued" => Self::Queued,
            "suspended" => Self::Suspended,
            "complete" => Self::Complete,
            "cancelled" => Self::Cancelled,
            "error" => Self::Failed,
            _ => Self::Active,
        }
    }
}

/// A file that is sent, as it begins.
pub(crate) fn outgoing(request_id: &str, device_key: &str, file_name: &str, size: u64) -> File {
    File {
        request_id: request_id.into(),
        direction: Direction::Outgoing,
        device_key: device_key.into(),
        device_name: None,
        file_name: file_name.into(),
        media_type: None,
        state: FileState::Waiting,
        transferred: 0,
        size,
    }
}

/// Says how far a file is, and how it ended: once, and a failure with its reason.
pub(crate) struct Progress<F> {
    file: File,
    tell: F,
}

impl<F: FnMut(&File)> Progress<F> {
    pub(crate) fn new(file: File, tell: F) -> Self {
        Self { file, tell }
    }

    pub(crate) fn update(&mut self, update: &TransferUpdate) {
        self.file.transferred = update.transferred;
        self.file.size = update.size;
        tracing::debug!(request_id = %self.file.request_id, status = ?update.status, transferred = update.transferred, size = update.size, "OBEX transfer changed");
        self.file.state = match update.status {
            Status::Queued => FileState::Queued,
            Status::Active => FileState::Active,
            Status::Suspended => FileState::Suspended,
            Status::Complete => FileState::Completed,
            Status::Cancelled => FileState::Cancelled,
            // The reason is told with it, by `finish`.
            Status::Failed => return,
        };
        (self.tell)(&self.file);
    }

    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    /// obexd has it, and says how long it is.
    pub(crate) fn begins(&mut self, size: u64) {
        self.file.size = size;
        self.becomes(FileState::Queued);
    }

    /// Says how it is now.
    pub(crate) fn becomes(&mut self, state: FileState) {
        self.file.state = state;
        (self.tell)(&self.file);
    }

    /// With what became of following it.
    pub(crate) fn finish(mut self, result: Result<()>) {
        let request_id = &self.file.request_id;
        match result {
            Ok(()) => tracing::info!(%request_id, state = ?self.file.state, "OBEX transfer ended"),
            // It was told how it ended, and what came after that changes nothing.
            Err(error) if self.file.state.is_over() => {
                tracing::warn!(%request_id, error = %format!("{error:#}"), "trouble after the end of an OBEX transfer");
            }
            Err(error) => {
                tracing::warn!(%request_id, error = %format!("{error:#}"), "OBEX transfer failed");
                self.becomes(FileState::Failed(fault(error)));
            }
        }
    }
}

/// Latest obexd transfer state; byte counts accumulate across property updates.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferUpdate {
    status: Status,
    pub transferred: u64,
    pub size: u64,
}

impl TransferUpdate {
    fn apply(&mut self, properties: &HashMap<String, OwnedVariant>) {
        self.apply_values(
            property::<&str>(properties, "Status"),
            property(properties, "Transferred"),
            property(properties, "Size"),
        );
    }

    fn apply_changed(&mut self, properties: &HashMap<&str, Variant<'_>>) {
        self.apply_values(
            properties.get("Status").and_then(borrowed_string),
            properties.get("Transferred").and_then(borrowed_u64),
            None,
        );
    }

    fn apply_values(&mut self, status: Option<&str>, transferred: Option<u64>, size: Option<u64>) {
        if let Some(status) = status {
            self.status = Status::from_obexd(status);
        }
        if let Some(transferred) = transferred {
            self.transferred = transferred;
        }
        if let Some(size) = size {
            self.size = size;
        }
    }

    fn terminal(&self) -> bool {
        matches!(
            self.status,
            Status::Complete | Status::Failed | Status::Cancelled
        )
    }
}

/// Owns the D-Bus session and transfer paths needed to monitor/cancel an outgoing push.
pub struct ActiveTransfer {
    connection: zbus::Connection,
    session_path: OwnedObjectPath,
    transfer_path: OwnedObjectPath,
    pub size: u64,
    initial_status: Status,
    initial_transferred: u64,
}

#[derive(Clone, Copy)]
enum AuthorizationDecision {
    Accept,
    Reject,
    Cancel,
}

struct IncomingAuthorization {
    connection: zbus::Connection,
    transfer_path: OwnedObjectPath,
    request_id: String,
    remote: ObexRemote,
    details: IncomingDetails,
    file_name: String,
    destination: authorization::Destination,
    place: Place,
}

impl IncomingAuthorization {
    fn file(&self, state: FileState) -> File {
        File {
            request_id: self.request_id.clone(),
            direction: Direction::Incoming,
            device_key: self.remote.device_key.clone(),
            device_name: Some(self.remote.name.clone()),
            file_name: self.file_name.clone(),
            media_type: self.details.media_type.clone(),
            state,
            transferred: 0,
            size: self.details.size,
        }
    }
}

/// Tracks incoming authorizations and transfers, with bounded approval deadlines.
pub struct IncomingBroker {
    backend: Arc<dyn BluetoothBackend>,
    files: Arc<Board<File>>,
    sequence: AtomicU64,
    /// Of each device.
    places: Places,
    available: AtomicBool,
    /// The connection holds this broker too, by the agent that is exported on it.
    connection: StdMutex<Option<zbus::Connection>>,
    pending: StdMutex<HashMap<String, oneshot::Sender<AuthorizationDecision>>>,
    cancellations: Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>,
    download_dir: Option<PathBuf>,
    /// The watch over obexd and the transfers that were accepted.
    tasks: TaskGroup,
    stopping: Stopping,
}

impl IncomingBroker {
    pub fn new(
        backend: Arc<dyn BluetoothBackend>,
        files: Arc<Board<File>>,
        download_dir: Option<PathBuf>,
        stopping: Stopping,
    ) -> Arc<Self> {
        Arc::new(Self {
            backend,
            files,
            download_dir,
            tasks: TaskGroup::default(),
            stopping,
            sequence: AtomicU64::new(1),
            places: Places::new(MOST_COMING, MOST_COMING_OF_ONE),
            available: AtomicBool::new(false),
            connection: StdMutex::default(),
            pending: StdMutex::new(HashMap::new()),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Option<zbus::Connection>> {
        self.connection.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn set_connection(&self, connection: zbus::Connection) {
        self.connection().get_or_insert(connection);
    }

    /// Ends the watch over obexd, and over the files that are coming in. These come in all
    /// the same: obexd was told where to put them.
    pub(crate) async fn shutdown(&self) {
        self.tasks.shutdown().await;
        let connection = self.connection().take();
        drop(connection);
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }

    pub fn respond(&self, request_id: &str, accept: bool) -> Answer<(), NoRequest> {
        tracing::info!(%request_id, accept, "answering incoming OBEX authorization");
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(request_id)
            .ok_or(Refused::Said(NoRequest::NotKnown))?;
        let decision = if accept {
            AuthorizationDecision::Accept
        } else {
            AuthorizationDecision::Reject
        };
        let _ = pending.send(decision);
        Ok(())
    }

    pub async fn cancel_transfer(&self, request_id: &str) -> bool {
        if let Some(pending) = self
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(request_id)
        {
            tracing::info!(%request_id, "cancelling pending incoming OBEX authorization");
            let _ = pending.send(AuthorizationDecision::Cancel);
            return true;
        }
        if let Some(cancel) = self.cancellations.lock().await.remove(request_id) {
            tracing::info!(%request_id, "cancelling active incoming OBEX transfer");
            let _ = cancel.send(());
            return true;
        }
        false
    }

    async fn cancel_authorizations(&self) {
        for (_, pending) in self
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
        {
            let _ = pending.send(AuthorizationDecision::Cancel);
        }
    }

    async fn authorize(&self, transfer_path: OwnedObjectPath) -> Result<String, ObexAgentError> {
        let authorization = self.prepare_authorization(transfer_path).await?;
        let decision = self.request_decision(&authorization).await?;
        match decision {
            AuthorizationDecision::Accept => Ok(self.start_incoming(authorization).await),
            AuthorizationDecision::Reject => Err(self.reject_authorization(
                authorization,
                ObexAgentError::Rejected("incoming transfer was rejected".into()),
            )),
            AuthorizationDecision::Cancel => Err(self.reject_authorization(
                authorization,
                ObexAgentError::Canceled("incoming transfer was cancelled".into()),
            )),
        }
    }

    async fn prepare_authorization(
        &self,
        transfer_path: OwnedObjectPath,
    ) -> Result<IncomingAuthorization, ObexAgentError> {
        let connection = self.connection().clone().ok_or_else(|| {
            ObexAgentError::Canceled("OBEX agent connection is unavailable".into())
        })?;
        let details = incoming_details(&connection, &transfer_path)
            .await
            .map_err(rejected)?;
        let remote = self
            .backend
            .obex_remote(&details.source, &details.destination)
            .await
            .map_err(rejected)?;
        let file_name = safe_file_name(&details.name);
        let Some(place) = self.places.take(&remote.device_key) else {
            self.files.put(turned_away(remote, details, file_name));
            let why = "too many files come in at once";
            return Err(ObexAgentError::Rejected(why.into()));
        };
        let destination = self
            .download_dir
            .as_deref()
            .context("no incoming Bluetooth download directory is configured")
            .and_then(|directory| reserve_incoming_destination(directory, &file_name))
            .map_err(rejected)?;
        let request_id = format!(
            "obex-incoming-{}",
            self.sequence.fetch_add(1, Ordering::Relaxed)
        );
        Ok(IncomingAuthorization {
            connection,
            transfer_path,
            request_id,
            remote,
            details,
            file_name,
            destination: authorization::Destination {
                path: destination,
                accepted: false,
            },
            place,
        })
    }

    async fn request_decision(
        &self,
        authorization: &IncomingAuthorization,
    ) -> Result<AuthorizationDecision, ObexAgentError> {
        let (sender, receiver) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(authorization.request_id.clone(), sender);
        tracing::info!(request_id = %authorization.request_id, device_key = %authorization.remote.device_key, size = authorization.details.size, "incoming OBEX authorization requested");
        let requested = authorization.file(FileState::Asked {
            timeout_ms: AUTHORIZATION_TIMEOUT.as_millis() as u64,
        });
        let _prompt = authorization::Prompt {
            broker: self,
            file: requested.clone(),
        };
        self.files.put(requested);
        match tokio::time::timeout(AUTHORIZATION_TIMEOUT, receiver).await {
            Ok(Ok(decision)) => {
                tracing::info!(request_id = %authorization.request_id, "incoming OBEX authorization answered");
                Ok(decision)
            }
            Ok(Err(_)) => {
                tracing::warn!(request_id = %authorization.request_id, "incoming OBEX authorization responder disappeared");
                Ok(AuthorizationDecision::Cancel)
            }
            Err(_) => {
                tracing::warn!(request_id = %authorization.request_id, "incoming OBEX authorization timed out");
                self.pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&authorization.request_id);
                self.files.put(authorization.file(FileState::Cancelled));
                Err(ObexAgentError::Canceled(
                    "incoming transfer authorization timed out".into(),
                ))
            }
        }
    }

    fn reject_authorization(
        &self,
        authorization: IncomingAuthorization,
        error: ObexAgentError,
    ) -> ObexAgentError {
        self.files.put(authorization.file(FileState::Cancelled));
        error
    }

    async fn start_incoming(&self, mut authorization: IncomingAuthorization) -> String {
        let (cancel_sender, cancel_receiver) = oneshot::channel();
        self.cancellations
            .lock()
            .await
            .insert(authorization.request_id.clone(), cancel_sender);
        let files = Arc::clone(&self.files);
        let cancellations = Arc::clone(&self.cancellations);
        let queued = authorization.file(FileState::Queued);
        self.files.put(queued.clone());
        let destination = authorization
            .destination
            .path
            .to_string_lossy()
            .into_owned();
        authorization.destination.accepted = true;
        let place = authorization.place;
        tracing::info!(request_id = %authorization.request_id, device_key = %authorization.remote.device_key, "incoming OBEX transfer queued");
        self.tasks.spawn("incoming-obex-transfer", async move {
            let (request_id, size) = (queued.request_id.clone(), queued.size);
            let mut progress = Progress::new(queued, move |file| files.put(file.clone()));
            let queued = TransferUpdate {
                status: Status::Queued,
                transferred: 0,
                size,
            };
            let result = crate::task::catch("incoming OBEX transfer", async {
                monitor_transfer(
                    &authorization.connection,
                    &authorization.transfer_path,
                    queued,
                    cancel_receiver,
                    |update| progress.update(update),
                )
                .await
                .context("monitor incoming OBEX transfer")
            })
            .await;
            cancellations.lock().await.remove(&request_id);
            progress.finish(result);
            drop(place);
        });
        destination
    }
}

/// One that nobody is asked about, because there are too many. Each device has one of these at
/// most: it says that there were more, and does not push away what ended before.
fn turned_away(remote: ObexRemote, details: IncomingDetails, file_name: String) -> File {
    File {
        request_id: format!("obex-turned-away-{}", remote.device_key),
        direction: Direction::Incoming,
        device_key: remote.device_key,
        device_name: Some(remote.name),
        file_name,
        media_type: details.media_type,
        state: FileState::Failed(Fault::Said(Trouble::Busy)),
        transferred: 0,
        size: details.size,
    }
}

fn rejected(error: anyhow::Error) -> ObexAgentError {
    ObexAgentError::Rejected(format!("{error:#}"))
}
#[derive(Clone)]
/// BlueZ OBEX Agent1 implementation delegating authorization to the incoming broker.
pub struct ObexAgent {
    broker: Arc<IncomingBroker>,
}

impl ObexAgent {
    pub fn new(broker: Arc<IncomingBroker>) -> Self {
        Self { broker }
    }
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.obex.Error")]
/// D-Bus errors distinguishing user rejection from cancelled authorization.
pub enum ObexAgentError {
    Rejected(String),
    Canceled(String),
}

#[zbus::interface(name = "org.bluez.obex.Agent1")]
impl ObexAgent {
    async fn release(&self) {
        // NameOwnerChanged is authoritative for registration state. During an
        // obexd replacement, the old owner can deliver Release after the new
        // owner has already accepted this same agent again.
        self.broker.cancel_authorizations().await;
    }

    async fn authorize_push(
        &self,
        transfer: OwnedObjectPath,
    ) -> std::result::Result<String, ObexAgentError> {
        let answer = self.broker.authorize(transfer);
        self.broker
            .stopping
            .unless(answer)
            .await
            .unwrap_or_else(|| Err(ObexAgentError::Canceled("bt-daemon has stopped".into())))
    }

    async fn cancel(&self) {
        self.broker.cancel_authorizations().await;
    }
}

/// Register the already-exported incoming agent with obexd.
/// Call only when incoming transfers have been explicitly enabled by the operator.
async fn register_agent(connection: &zbus::Connection, broker: &Arc<IncomingBroker>) -> Result<()> {
    let manager = zbus::Proxy::new(connection, BUS_NAME, OBJECT_PATH, AGENT_MANAGER_INTERFACE)
        .await
        .context("create OBEX agent-manager proxy")?;
    let path = OwnedObjectPath::try_from(AGENT_PATH).context("create OBEX agent path")?;
    manager
        .call::<_, _, ()>("RegisterAgent", &(path,))
        .await
        .context("register incoming OBEX authorization agent")?;
    broker.available.store(true, Ordering::Relaxed);
    tracing::info!(path = AGENT_PATH, "incoming OBEX agent registered");
    Ok(())
}

/// Register the agent with obexd, monitor who that is, and restore the agent after restarts.
/// The result ends when obexd has answered for the first time. Not waiting for it does not
/// end the call: obexd would have the agent, and refuse it from then on.
pub fn monitor_agent_owner(
    connection: zbus::Connection,
    broker: Arc<IncomingBroker>,
) -> impl Future<Output = ()> {
    let (answer, answered) = oneshot::channel::<()>();
    let watched = Arc::clone(&broker);
    watched.tasks.spawn("obex-agent-owner", async move {
        if let Err(error) = register_agent(&connection, &broker).await {
            tracing::warn!(error = %error, error_chain = %format!("{error:#}"), "incoming OBEX authorization is unavailable");
        }
        drop(answer);
        loop {
            let result = watch_agent_owner(&connection, &broker).await;
            broker.available.store(false, Ordering::Relaxed);
            if let Err(error) = result {
                tracing::warn!(%error, "OBEX agent owner monitor is retrying");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Err(error) = register_agent(&connection, &broker).await {
                tracing::warn!(%error, "could not restore incoming OBEX agent");
            }
        }
    });
    async {
        let _ = answered.await;
    }
}

async fn watch_agent_owner(
    connection: &zbus::Connection,
    broker: &Arc<IncomingBroker>,
) -> Result<()> {
    let proxy = zbus::Proxy::new(
        connection,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await?;
    let mut changes = proxy.receive_signal("NameOwnerChanged").await?;
    let mut retry = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            message = changes.next() => {
                let message = message.context("OBEX owner watch ended")?;
                let (name, old_owner, new_owner): (String, String, String) =
                    message.body().deserialize()?;
                if name == BUS_NAME && old_owner != new_owner {
                    broker.available.store(false, Ordering::Relaxed);
                    broker.cancel_authorizations().await;
                    if !new_owner.is_empty()
                        && let Err(error) = register_agent(connection, broker).await
                    {
                        tracing::debug!(%error, "incoming OBEX agent is waiting for ownership");
                    }
                }
            }
            _ = retry.tick(), if !broker.is_available() => {
                if let Err(error) = register_agent(connection, broker).await {
                    tracing::debug!(%error, "incoming OBEX agent is waiting for ownership");
                }
            }
        }
    }
}

/// Whether obexd answers. This may start it.
pub async fn probe() -> Result<()> {
    let connection = zbus::Connection::session()
        .await
        .context("connect to session D-Bus for OBEX")?;
    let peer = zbus::Proxy::new(
        &connection,
        BUS_NAME,
        OBJECT_PATH,
        "org.freedesktop.DBus.Peer",
    )
    .await
    .context("create obexd peer proxy")?;
    peer.call_method("Ping", &())
        .await
        .context("activate and ping obexd")?;
    Ok(())
}

/// A file that can be sent.
pub(crate) struct Chosen {
    path: String,
    pub name: String,
    pub size: u64,
}

/// What can be said of a file without its device.
///
/// # Errors
/// [`NotSent::NoFile`] and [`NotSent::NotAFile`].
pub(crate) fn choose(selected_path: &str) -> Result<Chosen> {
    let path = validate_outgoing_path(selected_path)?;
    let metadata = std::fs::metadata(&path).context("read outgoing file metadata")?;
    let name = path.file_name().and_then(|name| name.to_str());
    Ok(Chosen {
        name: name
            .context("outgoing filename is not valid UTF-8")?
            .to_owned(),
        size: metadata.len(),
        path: path
            .to_str()
            .context("outgoing path is not valid UTF-8")?
            .to_owned(),
    })
}

/// Start an OBEX push between transport addresses.
/// Returns ownership of the active transfer for progress monitoring and cancellation.
///
/// # Errors
/// A [`NotSent`], where there is a word for it.
pub(crate) async fn start_file(target: &ObexTarget, file: &Chosen) -> Result<ActiveTransfer> {
    tracing::debug!("creating outgoing OBEX session");
    let path = file.path.as_str();
    let connection = zbus::Connection::session()
        .await
        .context("connect to obexd")?;
    let client = zbus::Proxy::new(&connection, BUS_NAME, OBJECT_PATH, CLIENT_INTERFACE)
        .await
        .context("create obexd client proxy")?;
    let mut args = HashMap::<&str, Variant<'_>>::new();
    args.insert("Target", Variant::from("opp"));
    args.insert("Source", Variant::from(target.source.as_str()));
    let session_path: OwnedObjectPath = client
        .call("CreateSession", &(target.destination.as_str(), args))
        .await
        .map_err(|error| not_sent(error, "create OBEX object-push session"))?;
    let transfer_result = async {
        let push = zbus::Proxy::new(&connection, BUS_NAME, session_path.as_str(), PUSH_INTERFACE)
            .await
            .context("create OBEX object-push proxy")?;
        push.call::<_, _, (OwnedObjectPath, HashMap<String, OwnedVariant>)>("SendFile", &(path,))
            .await
            .map_err(|error| not_sent(error, "start OBEX file transfer"))
    }
    .await;
    let (transfer_path, properties) = match transfer_result {
        Ok(result) => result,
        Err(error) => {
            if let Err(cleanup_error) = client
                .call::<_, _, ()>("RemoveSession", &(&session_path,))
                .await
            {
                tracing::warn!(%cleanup_error, path = %session_path, "could not clean up failed OBEX session");
            }
            return Err(error);
        }
    };
    Ok(ActiveTransfer {
        connection,
        session_path,
        transfer_path,
        size: property(&properties, "Size").unwrap_or(file.size),
        initial_status: property::<&str>(&properties, "Status")
            .map_or(Status::Queued, Status::from_obexd),
        initial_transferred: property(&properties, "Transferred").unwrap_or(0),
    })
}

impl ActiveTransfer {
    pub async fn run(
        self,
        cancel: oneshot::Receiver<()>,
        mut update: impl FnMut(&TransferUpdate),
    ) -> Result<()> {
        let current = TransferUpdate {
            status: self.initial_status,
            transferred: self.initial_transferred,
            size: self.size,
        };
        update(&current);
        let result = monitor_transfer(
            &self.connection,
            &self.transfer_path,
            current,
            cancel,
            update,
        )
        .await;
        cleanup_session(&self.connection, self.session_path).await;
        result
    }
}

async fn cleanup_session(connection: &zbus::Connection, session_path: OwnedObjectPath) {
    match zbus::Proxy::new(connection, BUS_NAME, OBJECT_PATH, CLIENT_INTERFACE).await {
        Ok(client) => {
            if let Err(error) = client
                .call::<_, _, ()>("RemoveSession", &(session_path,))
                .await
            {
                tracing::warn!(%error, "could not remove completed OBEX session");
            }
        }
        Err(error) => tracing::warn!(%error, "could not create OBEX client for session cleanup"),
    }
}

struct IncomingDetails {
    source: String,
    destination: String,
    name: String,
    media_type: Option<String>,
    size: u64,
}

async fn read_properties(
    connection: &zbus::Connection,
    path: &ObjectPath<'_>,
    interface: &'static str,
    description: &'static str,
) -> Result<HashMap<String, OwnedVariant>> {
    PropertiesProxy::builder(connection)
        .destination(BUS_NAME)
        .path(path.as_str())
        .build()
        .await?
        .get_all(interface.try_into()?)
        .await
        .with_context(|| format!("read {description}"))
}

fn incoming_name(values: &HashMap<String, OwnedVariant>) -> String {
    property::<&str>(values, "Name")
        .or_else(|| {
            Path::new(property::<&str>(values, "Filename")?)
                .file_name()?
                .to_str()
        })
        .unwrap_or("bluetooth-transfer")
        .into()
}

async fn incoming_details(
    connection: &zbus::Connection,
    transfer_path: &OwnedObjectPath,
) -> Result<IncomingDetails> {
    let values = read_properties(
        connection,
        transfer_path,
        TRANSFER_INTERFACE,
        "incoming OBEX transfer",
    )
    .await?;
    let session_path = property::<&ObjectPath<'_>>(&values, "Session")
        .context("incoming OBEX transfer has no session")?;
    let session_values = read_properties(
        connection,
        session_path,
        SESSION_INTERFACE,
        "incoming OBEX session",
    )
    .await?;
    Ok(IncomingDetails {
        source: property::<&str>(&session_values, "Source")
            .context("incoming OBEX session has no source")?
            .into(),
        destination: property::<&str>(&session_values, "Destination")
            .context("incoming OBEX session has no destination")?
            .into(),
        name: incoming_name(&values),
        media_type: property::<&str>(&values, "Type").map(str::to_owned),
        size: property(&values, "Size").unwrap_or(0),
    })
}

// Both directions subscribe before refreshing: completion can occur between the
// initial request/authorization and the start of monitoring. Cancellation must
// be acknowledged by obexd before publishing a terminal event.
async fn monitor_transfer(
    connection: &zbus::Connection,
    path: &OwnedObjectPath,
    mut current: TransferUpdate,
    mut cancel: oneshot::Receiver<()>,
    mut update: impl FnMut(&TransferUpdate),
) -> Result<()> {
    if !current.terminal() {
        let transfer = zbus::Proxy::new(connection, BUS_NAME, path.as_str(), TRANSFER_INTERFACE)
            .await
            .context("create OBEX transfer proxy")?;
        let properties = PropertiesProxy::builder(connection)
            .destination(BUS_NAME)
            .path(path.as_str())
            .build()
            .await?;
        let mut changes = properties.receive_properties_changed().await?;
        current.apply(&properties.get_all(TRANSFER_INTERFACE.try_into()?).await?);
        update(&current);
        while !current.terminal() {
            tokio::select! {
                _ = &mut cancel => {
                    transfer.call::<_, _, ()>("Cancel", &()).await.context("cancel OBEX transfer")?;
                    current.status = Status::Cancelled;
                }
                signal = changes.next() => {
                    let signal = signal.context("OBEX property stream ended")?;
                    let args = signal.args()?;
                    if args.interface_name() != TRANSFER_INTERFACE { continue; }
                    current.apply_changed(args.changed_properties());
                }
            }
            update(&current);
        }
    }
    anyhow::ensure!(current.status != Status::Failed, "OBEX transfer failed");
    Ok(())
}

fn reserve_incoming_destination(directory: &Path, file_name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(directory).with_context(|| {
        format!(
            "create Bluetooth download directory {}",
            directory.display()
        )
    })?;
    let directory = directory
        .canonicalize()
        .context("resolve Bluetooth download directory")?;
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("bluetooth-transfer");
    let extension = path.extension().and_then(|value| value.to_str());
    for suffix in 0..10_000 {
        let name = match (suffix, extension) {
            (0, _) => file_name.to_string(),
            (_, Some(extension)) => format!("{stem} ({suffix}).{extension}"),
            (_, None) => format!("{stem} ({suffix})"),
        };
        let candidate = directory.join(name);
        // obexd opens the authorized destination with O_TRUNC. Creating it
        // exclusively here reserves the name across concurrent authorizations.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("reserve incoming Bluetooth file {}", candidate.display())
                });
            }
        }
    }
    bail!("could not reserve a unique incoming Bluetooth filename")
}

fn remove_reservation(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not remove incoming Bluetooth reservation");
    }
}

fn safe_file_name(value: &str) -> String {
    let basename = Path::new(value)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("bluetooth-transfer");
    let sanitized = basename
        .chars()
        .filter(|character| !character.is_control())
        .take(180)
        .collect::<String>();
    if sanitized.is_empty() || matches!(sanitized.as_str(), "." | "..") {
        "bluetooth-transfer".into()
    } else {
        sanitized
    }
}

/// # Errors
/// [`NotSent::NoFile`] and [`NotSent::NotAFile`].
fn validate_outgoing_path(value: &str) -> Result<PathBuf> {
    let missing = |_| say(NotSent::NoFile, "the file to send cannot be read");
    let path = Path::new(value).canonicalize().map_err(missing)?;
    let metadata = std::fs::metadata(&path).map_err(missing)?;
    if !metadata.is_file() {
        return Err(say(NotSent::NotAFile, "what is to be sent is no file"));
    }
    // obexd runs as the same user, and says less when it cannot.
    std::fs::File::open(&path).map_err(missing)?;
    Ok(path)
}

/// What obexd does not want to send, or that it is not there.
fn not_sent(error: zbus::Error, doing: &'static str) -> anyhow::Error {
    // The names that D-Bus itself has come as errors of their own.
    let name = match &error {
        zbus::Error::MethodError(name, ..) => name.to_string(),
        zbus::Error::FDO(error) => error.name().to_string(),
        _ => String::new(),
    };
    let why = match name.as_str() {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => Some(NotSent::ObexAway),
        name if name.starts_with("org.freedesktop.DBus.Error.Spawn.") => Some(NotSent::ObexAway),
        "org.freedesktop.DBus.Error.NoReply" | "org.freedesktop.DBus.Error.Timeout" => {
            Some(NotSent::Said(Trouble::Late))
        }
        name if name.starts_with("org.bluez.obex.Error.") => Some(NotSent::Said(Trouble::Rejected)),
        _ => None,
    };
    match why {
        Some(why) => say(why, format!("{doing}: {error}")),
        None => anyhow::Error::new(error).context(doing),
    }
}

fn property<'a, T: TryFrom<&'a OwnedVariant>>(
    values: &'a HashMap<String, OwnedVariant>,
    key: &str,
) -> Option<T> {
    values.get(key)?.try_into().ok()
}
fn borrowed_string<'a>(value: &'a Variant<'_>) -> Option<&'a str> {
    value.downcast_ref::<&str>().ok()
}
fn borrowed_u64(value: &Variant<'_>) -> Option<u64> {
    value.downcast_ref::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        Arc, File, FileState, HashMap, NotSent, OwnedVariant, Progress, Refused, Status, StdMutex,
        TransferUpdate, Trouble, Variant, incoming_name, outgoing, reserve_incoming_destination,
        safe_file_name, validate_outgoing_path,
    };
    use bt_api::refusals::Fault;
    use shelllist_daemon_tokio::frames::{refusal, say};

    /// Every state of a transfer that was told, in order.
    type Told = Arc<StdMutex<Vec<File>>>;

    /// What is told of a transfer, and the transfer.
    fn told() -> (Told, Progress<impl FnMut(&File)>) {
        let told = Told::default();
        let tell = Arc::clone(&told);
        let file = outgoing("request", "peer", "file", 1);
        let progress = Progress::new(file, move |file: &File| {
            tell.lock().unwrap().push(file.clone());
        });
        (told, progress)
    }

    #[test]
    fn refreshed_and_incremental_transfer_states_are_told_alike() {
        let mut current = TransferUpdate {
            status: Status::Queued,
            transferred: 0,
            size: 1,
        };
        current.apply(&HashMap::from([
            ("Status".into(), Variant::from("active").try_into().unwrap()),
            ("Size".into(), OwnedVariant::from(100_u64)),
        ]));
        for (status, expected) in [
            ("queued", FileState::Queued),
            ("active", FileState::Active),
            ("suspended", FileState::Suspended),
            // What BlueZ invents later goes on.
            ("new", FileState::Active),
            ("complete", FileState::Completed),
            ("cancelled", FileState::Cancelled),
        ] {
            current.apply_changed(&HashMap::from([
                ("Status", Variant::from(status)),
                ("Transferred", Variant::from(42_u64)),
            ]));
            assert_eq!(current.terminal(), expected.is_over());
            let (told, mut progress) = told();
            progress.update(&current);
            let expected = File {
                state: expected,
                transferred: 42,
                size: 100,
                ..outgoing("request", "peer", "file", 1)
            };
            assert_eq!(*told.lock().unwrap(), [expected]);
        }
        let before = current.clone();
        current.apply_changed(&HashMap::from([
            ("Status", Variant::from(false)),
            ("Transferred", Variant::from(-1_i64)),
            ("Size", Variant::from(999_u64)),
        ]));
        assert_eq!(current, before);
    }

    /// The reason comes with the end, and not after it: whoever watches hears no more then.
    #[test]
    fn a_transfer_has_one_end_and_a_failure_its_reason() {
        let update = |status| TransferUpdate {
            status,
            transferred: 7,
            size: 9,
        };
        let late = || Err(say(Trouble::Late, "obexd does not answer"));
        let why = Fault::Said(Trouble::Late);
        for (status, result, expected) in [
            (Status::Failed, late(), FileState::Failed(why)),
            // It broke off, and obexd had not said that it failed.
            (Status::Active, late(), FileState::Failed(why)),
            // Trouble after the end is not the end.
            (Status::Complete, late(), FileState::Completed),
            (Status::Cancelled, Ok(()), FileState::Cancelled),
        ] {
            let (told, mut progress) = told();
            progress.update(&update(status));
            progress.finish(result);
            let told = told.lock().unwrap();
            let ends: Vec<_> = told.iter().filter(|it| it.state.is_over()).collect();
            assert_eq!(ends.len(), 1, "{told:?}");
            assert_eq!(told.last().unwrap().state, expected);
            assert_eq!((ends[0].transferred, ends[0].size), (7, 9));
        }
    }

    #[test]

    fn transfer_paths_are_confined_non_overwriting_and_regular_files() {
        let mut names = HashMap::<String, OwnedVariant>::from([(
            "Filename".into(),
            Variant::from("/tmp/fallback.txt").try_into().unwrap(),
        )]);
        assert_eq!(incoming_name(&names), "fallback.txt");
        names.insert(
            "Name".into(),
            Variant::from("Selected.txt").try_into().unwrap(),
        );
        assert_eq!(incoming_name(&names), "Selected.txt");
        names.clear();
        assert_eq!(incoming_name(&names), "bluetooth-transfer");
        let directory = std::env::temp_dir().join(format!("bt-obex-in-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        for (path, why) in [
            (directory.clone(), NotSent::NotAFile),
            (directory.join("missing"), NotSent::NoFile),
        ] {
            let refused = validate_outgoing_path(path.to_str().unwrap()).unwrap_err();
            assert_eq!(refusal::<NotSent>(refused), Refused::Said(why));
        }
        fs::write(directory.join("example.txt"), b"existing").unwrap();
        assert_eq!(
            validate_outgoing_path(directory.join("example.txt").to_str().unwrap()).unwrap(),
            directory.join("example.txt")
        );
        for (name, safe) in [
            ("../../secret.txt", "secret.txt"),
            ("..", "bluetooth-transfer"),
            ("bad\nname.txt", "badname.txt"),
        ] {
            let reserved = reserve_incoming_destination(&directory, &safe_file_name(name)).unwrap();
            assert_eq!(reserved, directory.join(safe));
            assert!(reserved.is_file());
        }
        assert_eq!(
            reserve_incoming_destination(&directory, "example.txt").unwrap(),
            directory.join("example (1).txt")
        );
        assert_eq!(
            reserve_incoming_destination(&directory, "example.txt").unwrap(),
            directory.join("example (2).txt")
        );
        assert_eq!(
            fs::read(directory.join("example.txt")).unwrap(),
            b"existing"
        );
        for accepted in [false, true] {
            let path = reserve_incoming_destination(&directory, "reservation.txt").unwrap();
            drop(super::authorization::Destination {
                path: path.clone(),
                accepted,
            });
            assert_eq!(path.exists(), accepted);
        }
        fs::remove_dir_all(directory).unwrap();
    }
}
