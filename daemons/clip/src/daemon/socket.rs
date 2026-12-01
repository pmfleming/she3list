//! Direct in-process ingress through the same admitted service as D-Bus.
use super::{Caller, ClipDaemon, OBJECT_PATH};
use anyhow::Result;
use serde_json::{Value, value::RawValue};
use shelllist_daemon_tokio::{
    JsonPayload, JsonlListener, JsonlSocketConfig, LocalJsonlService, SocketSession,
};
use std::sync::Arc;
use zbus::object_server::InterfaceRef;

#[cfg(test)]
mod tests;

struct Service(InterfaceRef<ClipDaemon>);
impl Service {
    /// The interface must already be exported; it is resolved once, not per call.
    async fn new(connection: &zbus::Connection) -> Result<Self> {
        Ok(Self(
            connection
                .object_server()
                .interface::<_, ClipDaemon>(OBJECT_PATH)
                .await?,
        ))
    }
}
impl LocalJsonlService for Service {
    /// The clipboard service works on values: the parameter text is parsed
    /// once, and the reply value is encoded once, by the socket writer.
    async fn call(
        &self,
        session: &SocketSession,
        method: &str,
        params: &RawValue,
    ) -> Result<JsonPayload> {
        // Valid JSON by construction; only an out-of-range number can fail.
        let Ok(params) = serde_json::from_str::<Value>(params.get()) else {
            return Ok(super::api::error("validation-error", "Invalid params JSON".into()).into());
        };
        let daemon = self.0.get().await;
        Ok(daemon
            .call_value(method, params, Caller::Socket(session.clone()))
            .await
            .into())
    }
    async fn subscribe(&self, session: &SocketSession, streams: Vec<String>) -> Result<Value> {
        let daemon = self.0.get().await;
        let lifetime = session.clone();
        Ok(serde_json::from_str(
            &daemon
                .subscribe_owned(
                    streams,
                    session.owner().into(),
                    session.clone().into(),
                    async move { lifetime.closed().await },
                )
                .await,
        )?)
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> Result<Value> {
        let daemon = self.0.get().await;
        Ok(serde_json::from_str(
            &daemon.cancel_owned(id, Some(session.owner())).await,
        )?)
    }
    async fn disconnected(&self, session: &SocketSession) {
        self.0.get().await.api.release_owner(session.owner()).await;
    }
}
fn config() -> JsonlSocketConfig {
    JsonlSocketConfig {
        // Match the retained clipboard client's escaped-text framing allowance.
        maximum_request_bytes: shelllist_daemon_core::MAX_JSONL_REQUEST_BYTES,
        max_connections: 4,
        max_in_flight_requests: 4,
        ..Default::default()
    }
}
pub(super) async fn listen(
    connection: zbus::Connection,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| anyhow::anyhow!("XDG_RUNTIME_DIR is required for the clipboard socket"))?;
    JsonlListener::bind(std::path::Path::new(&runtime), "clip-daemon")
        .await?
        .serve(
            Arc::new(Service::new(&connection).await?),
            crate::client::ClipCorrelation,
            config(),
            stop,
        )
        .await
}
