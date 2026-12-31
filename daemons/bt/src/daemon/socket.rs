//! In-process adapter to the exact object exported on D-Bus. No proxy/bus call.
use super::{BluetoothDaemon, OBJECT_PATH, subscription};
use anyhow::Result;
use shelllist_daemon_tokio::{
    JsonlListener, JsonlSocketConfig, SocketSession, TextJsonlService, TextService,
};
use std::sync::Arc;
use zbus::object_server::InterfaceRef;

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
        let params = match serde_json::from_str(params_json) {
            Ok(params) => params,
            Err(error) => {
                let response =
                    crate::api::error("validation-error", format!("invalid params JSON: {error}"));
                crate::api::log_response(method, &response);
                return Ok(response.to_string());
            }
        };
        let response = daemon
            .dispatch_call(method, params, Some(session.owner()), None)
            .await;
        crate::api::log_response(method, &response);
        Ok(admitted.encode(&response))
    }
    async fn subscribe(&self, session: &SocketSession, streams: Vec<String>) -> Result<String> {
        let daemon = self.daemon.get().await;
        let admitted = match daemon.boundary.subscribe(Some(session.owner()), &streams) {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        Ok(admitted.encoded(subscription::start_socket(&daemon, streams, session).await))
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> Result<String> {
        let daemon = self.daemon.get().await;
        let admitted = match daemon.boundary.cancel(Some(session.owner()), id) {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        Ok(admitted.encoded(daemon.cancel_owned(id, Some(session.owner())).await))
    }
    async fn disconnected(&self, session: &SocketSession) {
        let daemon = self.daemon.get().await;
        // Subscription tasks already observe session.closed(). No D-Bus
        // watcher and no global cancellation of somebody else's work.
        daemon.operations.cancel_owner(session.owner()).await;
        daemon.obex.outgoing.cancel_owner(session.owner()).await;
        daemon.scans.stop_owner(session.owner()).await;
    }
}

pub(super) async fn listen(
    connection: zbus::Connection,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| anyhow::anyhow!("XDG_RUNTIME_DIR is required for the Bluetooth socket"))?;
    let listener = JsonlListener::bind(std::path::Path::new(&runtime), "bt-daemon").await?;
    listener
        .serve(
            Arc::new(Service::new(&connection).await?),
            crate::client::BluetoothCorrelation,
            JsonlSocketConfig::default(),
            stop,
        )
        .await
}
