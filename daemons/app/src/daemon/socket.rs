//! In-process ingress through the same admitted service methods as D-Bus.
use super::AppDaemon;
use anyhow::{Context, Result};
use app_api::{OBJECT_PATH, SOCKET};
use shelllist_daemon_tokio::{
    JsonlListener, JsonlSocketConfig, SocketSession, TextJsonlService, TextService,
};
use std::{path::PathBuf, sync::Arc};
use zbus::object_server::InterfaceRef;

/// Parameters reach `call_owned` as the client's text and its reply text is
/// written as is: the socket adds no JSON round trip of its own.
struct Service(InterfaceRef<AppDaemon>);
impl Service {
    /// The interface must already be exported; it is resolved once, not per call.
    async fn new(connection: &zbus::Connection) -> Result<TextService<Self>> {
        let interface = connection
            .object_server()
            .interface::<_, AppDaemon>(OBJECT_PATH)
            .await?;
        Ok(TextService(Self(interface)))
    }
}
impl TextJsonlService for Service {
    async fn call(
        &self,
        session: &SocketSession,
        method: &str,
        params_json: &str,
    ) -> Result<String> {
        let daemon = self.0.get().await;
        Ok(daemon
            .call_owned(method, params_json, Some(session.owner().into()))
            .await)
    }
    async fn subscribe(&self, session: &SocketSession, streams: Vec<String>) -> Result<String> {
        let daemon = self.0.get().await;
        let lifetime = session.clone();
        Ok(daemon
            .subscribe_owned(
                streams,
                Some(session.owner().into()),
                session.clone().into(),
                async move { lifetime.closed().await },
            )
            .await)
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> Result<String> {
        let daemon = self.0.get().await;
        Ok(daemon.cancel_owned(id, Some(session.owner())).await)
    }
    async fn disconnected(&self, session: &SocketSession) {
        let daemon = self.0.get().await;
        daemon
            .applications
            .cancel_owner_operations(session.owner())
            .await;
    }
}
#[cfg(test)]
#[path = "socket/qualification.rs"]
mod qualification;

pub(super) async fn listen(
    connection: zbus::Connection,
    runtime_dir: Option<PathBuf>,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the app socket")?;
    JsonlListener::bind(&runtime_dir, SOCKET)
        .await?
        .serve(
            Arc::new(Service::new(&connection).await?),
            crate::client::AppCorrelation,
            JsonlSocketConfig::default(),
            stop,
        )
        .await
}
