//! Socket ownership against the real admission/cancellation coordinator; fake
//! authorization work only. No battery helper, hardware or host D-Bus is used.
use super::*;
mod process;
use super::super::test_socket::{TestSocket, call};
use crate::api;
use serde_json::json;
use shelllist_daemon_tokio::{LocalJsonlService, SocketSession};
use tokio::{
    sync::{Notify, Semaphore},
    time::timeout,
};
#[derive(Clone)]
struct Probe {
    operations: Operations,
    started: Arc<Notify>,
    cancelled: Arc<Notify>,
    settled: Arc<Semaphore>,
}
impl Probe {
    async fn call_value(
        &self,
        session: &SocketSession,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        if method != "start" {
            return Ok(self.operations.lookup(method, params, session.owner()));
        }
        let started = self.started.clone();
        let cancelled = self.cancelled.clone();
        let settled = self.settled.clone();
        Ok(self
            .operations
            .start(Owner::Socket(session.clone()), async move {
                let mut cancellation = authorization::cancellation().unwrap();
                started.notify_one();
                authorization::cancelled(&mut cancellation).await;
                cancelled.notify_one();
                settled.acquire().await.unwrap().forget();
                api::error("outcome-unknown", "private fixture reconciled cancellation")
            }))
    }
}
impl LocalJsonlService for Probe {
    async fn call(
        &self,
        session: &SocketSession,
        method: &str,
        params: &serde_json::value::RawValue,
    ) -> anyhow::Result<shelllist_daemon_tokio::JsonPayload> {
        let params = serde_json::from_str(params.get())?;
        Ok(self.call_value(session, method, params).await?.into())
    }
    async fn subscribe(&self, _: &SocketSession, _: Vec<String>) -> anyhow::Result<Value> {
        anyhow::bail!("unused")
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> anyhow::Result<Value> {
        Ok(self.operations.lookup(
            "battery.operation.cancel",
            json!({"operation_id":id}),
            session.owner(),
        ))
    }
    async fn disconnected(&self, _: &SocketSession) {}
}
#[tokio::test]
async fn socket_loss_requests_cancellation_but_holds_admission_until_reconciliation() {
    timeout(Duration::from_secs(5), async {
        let probe = Arc::new(Probe {
            operations: Operations::default(),
            started: Arc::new(Notify::new()),
            cancelled: Arc::new(Notify::new()),
            settled: Arc::new(Semaphore::new(0)),
        });
        let socket = TestSocket::serve(probe.clone()).await;
        let mut a = socket.connect().await;
        let mut b = socket.connect().await;
        let accepted = call(&mut a, "start", json!({})).await;
        probe.started.notified().await;
        let id = accepted["data"]["operation"]["id"].as_str().unwrap();
        assert_eq!(
            call(
                &mut b,
                "battery.operation.status",
                json!({"operation_id":id})
            )
            .await["error"]["code"],
            "operation-not-found"
        );
        assert_eq!(
            call(
                &mut b,
                "battery.operation.cancel",
                json!({"operation_id":id})
            )
            .await["error"]["code"],
            "operation-not-found"
        );
        drop(a);
        probe.cancelled.notified().await;
        assert_eq!(
            call(&mut b, "start", json!({})).await["error"]["code"],
            "operation-active"
        );
        probe.settled.add_permits(1);
        while !probe.operations.0.lock().unwrap().entries.is_empty() {
            tokio::task::yield_now().await;
        }
        let next = call(&mut b, "start", json!({})).await;
        assert_eq!(next["ok"], true);
        assert_ne!(next["data"]["operation"]["id"], id);
        probe.started.notified().await;
        drop(b);
        probe.cancelled.notified().await;
        probe.settled.add_permits(1);
        while !probe.operations.0.lock().unwrap().entries.is_empty() {
            tokio::task::yield_now().await;
        }
        socket.shutdown().await;
    })
    .await
    .unwrap();
}
