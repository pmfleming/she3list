//! Direct ingress through the exported in-process service, not a D-Bus proxy.
use super::{owner::Owner, subscriptions::BarDaemon};
use crate::api::OBJECT_PATH;
use anyhow::Result;
use shelllist_daemon_tokio::{
    BasicCorrelation, JsonlListener, JsonlSocketConfig, SocketSession, TextJsonlService,
    TextService,
};
use std::sync::Arc;
use zbus::object_server::InterfaceRef;
#[cfg(test)]
mod tests;

/// Parameters reach `call_owned` as the client's text, and the service's
/// reply text is written as is, without parsing it into a value tree and
/// encoding it again on the connection's output task.
struct Service(InterfaceRef<BarDaemon>);
impl Service {
    /// The interface must already be exported; it is resolved once, not per call.
    async fn new(connection: &zbus::Connection) -> Result<TextService<Self>> {
        Ok(TextService(Self(
            connection
                .object_server()
                .interface::<_, BarDaemon>(OBJECT_PATH)
                .await?,
        )))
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
            .call_owned(method, params_json, Some(Owner::Socket(session.clone())))
            .await)
    }
    async fn subscribe(&self, session: &SocketSession, streams: Vec<String>) -> Result<String> {
        let daemon = self.0.get().await;
        Ok(daemon
            .subscribe_owned(
                streams,
                Some(Owner::Socket(session.clone())),
                session.clone().into(),
            )
            .await)
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> Result<String> {
        let daemon = self.0.get().await;
        Ok(daemon.cancel_owned(id, Some(session.owner())).await)
    }
    async fn disconnected(&self, _: &SocketSession) {
        // Subscription and battery-operation lifetimes observe SocketSession::closed,
        // including tasks admitted after disconnection. Battery cancellation waits
        // for durable reconciliation; dropping its future would claim false rollback.
    }
}
pub(super) async fn listen(
    connection: zbus::Connection,
    component: crate::component::Component,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| anyhow::anyhow!("XDG_RUNTIME_DIR is required for the bar socket"))?;
    JsonlListener::bind(std::path::Path::new(&runtime), component.name())
        .await?
        .serve(
            Arc::new(Service::new(&connection).await?),
            BasicCorrelation,
            JsonlSocketConfig {
                maximum_request_bytes: component.request_bytes(),
                ..Default::default()
            },
            stop,
        )
        .await
}
