use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bt_api::{
    params::{ObexAnswer, ObexSend},
    replies::{ErrorCode, ObexAnswered, ObexCapabilities, Refusal, RequestKind},
    requests::ObexEvent,
};
use tokio::sync::{Mutex, broadcast, oneshot};

use crate::{
    Config,
    api::{self, Answer},
    backend::BluetoothBackend,
    obex,
    task::{Finishing, Stopping},
};

/// How long the start of the daemon waits for obexd to answer.
const START_LIMIT: Duration = Duration::from_secs(5);
/// How long the end of the daemon waits for obexd to end the transfers that still run.
const STOP_LIMIT: Duration = Duration::from_secs(1);

pub(super) const AGENT_PATH: &str = obex::AGENT_PATH;
pub(super) struct ObexCoordinator {
    pub(super) outgoing: OutgoingTransfers,
    pub(super) incoming: Arc<obex::IncomingBroker>,
    receives_files: bool,
}

impl ObexCoordinator {
    pub(super) fn new(
        backend: Arc<dyn BluetoothBackend>,
        config: &Config,
        stopping: Stopping,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(32);
        Arc::new(Self {
            outgoing: OutgoingTransfers::new(Arc::clone(&backend), events.clone()),
            incoming: obex::IncomingBroker::new(
                backend,
                events,
                config.download_dir.clone(),
                stopping,
            ),
            receives_files: config.receives_files,
        })
    }

    pub(super) async fn shutdown(&self) {
        self.outgoing.shutdown().await;
        self.incoming.shutdown().await;
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<ObexEvent> {
        self.outgoing.events.subscribe()
    }

    pub(super) fn agent(&self) -> obex::ObexAgent {
        obex::ObexAgent::new(Arc::clone(&self.incoming))
    }

    pub(super) async fn activate(&self, connection: zbus::Connection) {
        // OBEX file transfer is implemented by bt-daemon, but Shelllist does NOT
        // implement a transfer UI (in particular, incoming approval/progress).
        // Do not take ownership from Blueman or leave invisible prompts waiting
        // for 60 seconds. Only an explicitly configured, OBEX-capable API client
        // should enable our incoming agent. Outgoing API transfers remain usable.
        if !self.receives_files {
            tracing::info!(
                "incoming OBEX agent disabled: Shelllist does not support file transfers"
            );
            return;
        }
        self.incoming.set_connection(connection.clone());
        let answered = obex::monitor_agent_owner(connection, Arc::clone(&self.incoming));
        if tokio::time::timeout(START_LIMIT, answered).await.is_err() {
            tracing::warn!("obexd is slow to take the incoming OBEX agent; starting without it");
        }
    }

    pub(super) async fn snapshot(&self) -> ObexCapabilities {
        let capabilities = obex::probe(self.incoming.is_available()).await;
        capabilities.unwrap_or_else(|error| ObexCapabilities {
            available: false,
            outgoing_object_push: false,
            incoming_authorization: false,
            transfer_progress: false,
            cancellation: false,
            reason: Some(format!("{error:#}")),
        })
    }

    pub(super) async fn cancel(&self, request_id: &str) -> Option<RequestKind> {
        (self.outgoing.cancel(request_id).await || self.incoming.cancel_transfer(request_id).await)
            .then_some(RequestKind::ObexTransfer)
    }
}

pub(super) async fn respond(
    incoming: &obex::IncomingBroker,
    ObexAnswer { request_id, accept }: ObexAnswer,
) -> Answer<ObexAnswered> {
    tracing::info!(%request_id, accept, "incoming OBEX authorization response received");
    match incoming.respond(&request_id, accept).await {
        Ok(()) => Ok(ObexAnswered {
            request_id,
            accepted: accept,
        }),
        Err(error) => {
            tracing::warn!(%request_id, accept, error = %error, error_chain = %format!("{error:#}"), "incoming OBEX authorization response failed");
            Err(Refusal::new(
                ErrorCode::ObexResponseRejected,
                format!("{error:#}"),
            ))
        }
    }
}

struct OutgoingCancellation {
    owner: Option<String>,
    sender: oneshot::Sender<()>,
}

pub(super) struct OutgoingTransfers {
    backend: Arc<dyn BluetoothBackend>,
    sequence: AtomicU64,
    pub(super) events: broadcast::Sender<ObexEvent>,
    cancellations: Arc<Mutex<HashMap<String, OutgoingCancellation>>>,
    tasks: Finishing,
}

impl OutgoingTransfers {
    pub(super) fn new(
        backend: Arc<dyn BluetoothBackend>,
        events: broadcast::Sender<ObexEvent>,
    ) -> Self {
        Self {
            backend,
            sequence: AtomicU64::new(1),
            events,
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            tasks: Finishing::default(),
        }
    }

    /// Cancels the transfers that still run, and lets them remove their sessions.
    async fn shutdown(&self) {
        for (_, cancellation) in self.cancellations.lock().await.drain() {
            let _ = cancellation.sender.send(());
        }
        self.tasks.finish(STOP_LIMIT).await;
    }

    pub(super) async fn start_owned(
        &self,
        ObexSend { device_key, path }: ObexSend,
        owner: Option<String>,
    ) -> Answer<ObexEvent> {
        tracing::info!(%device_key, "outgoing OBEX transfer requested");
        let target = match self.backend.obex_target(&device_key).await {
            Ok(target) => target,
            Err(error) => {
                tracing::warn!(%device_key, error = %error, error_chain = %format!("{error:#}"), "could not resolve outgoing OBEX target");
                return Err(api::failure(&error).into());
            }
        };
        let transfer = match obex::start_file(&target.source, &target.destination, &path).await {
            Ok(transfer) => transfer,
            Err(error) => {
                tracing::warn!(%device_key, error = %error, error_chain = %format!("{error:#}"), "could not start outgoing OBEX transfer");
                return Err(Refusal::new(
                    ErrorCode::ObexStartFailed,
                    format!("{error:#}"),
                ));
            }
        };
        let request_id = format!(
            "obex-transfer-{}",
            self.sequence.fetch_add(1, Ordering::Relaxed)
        );
        let file_name = &transfer.file_name;
        let size = transfer.size;
        let queued = obex::outgoing(&request_id, &device_key, file_name, size);
        tracing::info!(%request_id, %device_key, %file_name, size, "outgoing OBEX transfer queued");
        let (cancel_sender, cancel_receiver) = oneshot::channel();
        self.cancellations.lock().await.insert(
            request_id.clone(),
            OutgoingCancellation {
                owner,
                sender: cancel_sender,
            },
        );
        let events = self.events.clone();
        let cancellations = Arc::clone(&self.cancellations);
        let task_id = request_id;
        let receipt = queued.clone();
        self.tasks.spawn(async move {
            let result = crate::task::catch(
                "outgoing OBEX transfer",
                transfer.run(cancel_receiver, |update| {
                    obex::publish(&queued, update, &events);
                }),
            )
            .await;
            cancellations.lock().await.remove(&task_id);
            if let Err(error) = result {
                tracing::warn!(request_id = %task_id, error = %error, error_chain = %format!("{error:#}"), "outgoing OBEX transfer failed");
                let _ = events.send(obex::failed(queued, api::failure(&error)));
            } else {
                tracing::info!(request_id = %task_id, "outgoing OBEX transfer completed");
            }
        });
        Ok(receipt)
    }

    pub(super) async fn cancel(&self, request_id: &str) -> bool {
        self.cancel_owned(request_id, None).await
    }

    pub(super) async fn cancel_owner(&self, owner: &str) {
        let mut cancellations = self.cancellations.lock().await;
        for (_, cancellation) in cancellations.extract_if(|_, c| c.owner.as_deref() == Some(owner))
        {
            let _ = cancellation.sender.send(());
        }
    }

    pub(super) async fn cancel_owned(&self, request_id: &str, owner: Option<&str>) -> bool {
        let mut cancellations = self.cancellations.lock().await;
        if cancellations
            .get(request_id)
            .is_none_or(|cancellation| cancellation.owner.as_deref() != owner)
        {
            return false;
        }
        let Some(cancel) = cancellations.remove(request_id) else {
            return false;
        };
        drop(cancellations);
        let _ = cancel.sender.send(());
        tracing::info!(%request_id, "outgoing OBEX transfer cancellation sent");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, OutgoingCancellation, OutgoingTransfers, broadcast, oneshot};

    #[tokio::test]
    async fn owner_cleanup_releases_all_and_only_its_transfers() {
        let transfers = OutgoingTransfers::new(
            crate::daemon::tests::test_backend(false, false, Arc::default()),
            broadcast::channel(1).0,
        );
        let mut receivers = Vec::new();
        for (id, owner) in [
            ("a", Some("owner")),
            ("b", Some("owner")),
            ("c", Some("peer")),
            ("d", None),
        ] {
            let (sender, receiver) = oneshot::channel();
            transfers.cancellations.lock().await.insert(
                id.into(),
                OutgoingCancellation {
                    owner: owner.map(str::to_owned),
                    sender,
                },
            );
            receivers.push((id, owner, receiver));
        }
        transfers.cancel_owner("missing").await;
        assert!(!transfers.cancel_owned("c", Some("owner")).await);
        transfers.cancel_owner("owner").await;
        transfers.cancel_owner("owner").await; // Idempotent after removal.
        for (id, owner, mut receiver) in receivers {
            let removed = owner == Some("owner");
            assert_eq!(receiver.try_recv().is_ok(), removed);
            assert_eq!(transfers.cancel_owned(id, owner).await, !removed);
            assert!(removed || receiver.try_recv().is_ok());
        }
    }
}
