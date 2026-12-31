//! In-process adapter to the exact object exported on D-Bus. No proxy/bus call.
use super::{BluetoothDaemon, subscription};
use crate::task::Stopping;
use anyhow::{Context, Result};
use bt_api::{OBJECT_PATH, SOCKET};
use shelllist_daemon_tokio::{
    JsonlListener, JsonlSocketConfig, SocketSession, TextJsonlService, TextService,
};
use std::sync::Arc;
use zbus::object_server::InterfaceRef;

/// Said to nobody: the listener ends its connections before the calls.
const STOPPED: &str = "bt-daemon has stopped";

/// Admission sizes the client's parameter text as is; it is parsed once, for
/// dispatch, and the bounded reply text is written without decoding it.
pub(super) struct Service {
    daemon: InterfaceRef<BluetoothDaemon>,
}

impl Service {
    /// The interface must already be exported; it is resolved once, not per call.
    pub(super) async fn new(connection: &zbus::Connection) -> Result<TextService<Self>> {
        let daemon = connection.object_server().interface(OBJECT_PATH).await?;
        Ok(TextService(Self { daemon }))
    }
}

impl TextJsonlService for Service {
    async fn call(
        &self,
        session: &SocketSession,
        method: &str,
        params_json: &str,
    ) -> Result<String> {
        let daemon = self.daemon.get().await;
        let admitted = match daemon
            .boundary
            .call(Some(session.owner()), method, params_json)
        {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        let response = daemon.answer_text(method, params_json, Some(session.owner()), None);
        let response = daemon.stopping.unless(response).await;
        Ok(admitted.encode(&response.context(STOPPED)?))
    }
    async fn subscribe(&self, session: &SocketSession, streams: Vec<String>) -> Result<String> {
        let daemon = self.daemon.get().await;
        let admitted = match daemon.boundary.subscribe(Some(session.owner()), &streams) {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        let response = subscription::start_socket(&daemon, streams, session);
        let response = daemon.stopping.unless(response).await;
        Ok(admitted.encoded(response.context(STOPPED)?))
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> Result<String> {
        let daemon = self.daemon.get().await;
        let admitted = match daemon.boundary.cancel(Some(session.owner()), id) {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        let response = daemon.cancel_owned(id, Some(session.owner()));
        let response = daemon.stopping.unless(response).await;
        Ok(admitted.encoded(response.context(STOPPED)?))
    }
    async fn disconnected(&self, session: &SocketSession) {
        let daemon = self.daemon.get().await;
        // Subscription tasks already observe session.closed(). No D-Bus
        // watcher and no global cancellation of somebody else's work.
        let released = async {
            daemon.operations.cancel_owner(session.owner()).await;
            daemon.obex.outgoing.cancel_owner(session.owner()).await;
            daemon.scans.stop_owner(session.owner()).await;
        };
        daemon.stopping.unless(released).await;
    }
}

pub(super) async fn listen(
    connection: zbus::Connection,
    runtime_dir: Option<std::path::PathBuf>,
    stopping: Stopping,
) -> Result<()> {
    let runtime_dir =
        runtime_dir.context("XDG_RUNTIME_DIR is required for the Bluetooth socket")?;
    let listener = JsonlListener::bind(&runtime_dir, SOCKET).await?;
    listener
        .serve(
            Arc::new(Service::new(&connection).await?),
            crate::client::BluetoothCorrelation,
            JsonlSocketConfig::default(),
            async move { stopping.begun().await },
        )
        .await
}
