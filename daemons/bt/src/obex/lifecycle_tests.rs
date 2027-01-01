use super::{AuthorizationDecision, IncomingBroker, authorization::Prompt};
use crate::{board::Board, daemon::tests::test_backend};
use bt_api::{
    refusals::NoRequest,
    requests::{Direction, File, FileState},
};
use shelllist_daemon_core::socket::Refused;
use std::sync::Arc;
use tokio::sync::oneshot;

fn broker() -> (Arc<IncomingBroker>, Arc<Board<File>>) {
    let files = Arc::new(Board::default());
    let backend = test_backend(true, false, Default::default());
    let broker = IncomingBroker::new(backend, Arc::clone(&files), None, Default::default());
    (broker, files)
}
fn pending(broker: &IncomingBroker, id: &str) -> oneshot::Receiver<AuthorizationDecision> {
    let (sender, receiver) = oneshot::channel();
    broker.pending.lock().unwrap().insert(id.into(), sender);
    receiver
}

#[tokio::test]
async fn cancellation_is_request_scoped_for_authorizations_and_active_transfers() {
    const NOT_KNOWN: Result<(), Refused<NoRequest>> = Err(Refused::Said(NoRequest::NotKnown));
    let (broker, files) = broker();
    let (cancel, transfer_cancelled) = oneshot::channel();
    let (other, mut other_receiver) = oneshot::channel();
    broker
        .cancellations
        .lock()
        .await
        .extend([("active".into(), cancel), ("other".into(), other)]);
    let cancelled = pending(&broker, "cancel");
    let accepted = pending(&broker, "accept");
    assert!(broker.cancel_transfer("cancel").await);
    assert!(matches!(
        cancelled.await.unwrap(),
        AuthorizationDecision::Cancel
    ));
    assert_eq!(broker.respond("cancel", true), NOT_KNOWN);
    assert!(!broker.cancel_transfer("cancel").await);
    assert!(broker.cancel_transfer("active").await);
    transfer_cancelled.await.unwrap();
    assert!(matches!(
        other_receiver.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert_eq!(broker.respond("accept", true), Ok(()));
    assert!(matches!(
        accepted.await.unwrap(),
        AuthorizationDecision::Accept
    ));
    let first = pending(&broker, "first");
    let second = pending(&broker, "second");
    broker.cancel_authorizations().await;
    for decision in [first, second] {
        assert!(matches!(
            decision.await.unwrap(),
            AuthorizationDecision::Cancel
        ));
    }
    assert_eq!(broker.respond("first", true), NOT_KNOWN);
    assert_eq!(broker.respond("second", true), NOT_KNOWN);
    assert!(!broker.cancel_transfer("missing").await);
    assert!(matches!(
        other_receiver.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    // Callback abandonment also retires its prompt, without disturbing transfers.
    let receiver = pending(&broker, "cancelled-callback");
    let file = File {
        direction: Direction::Incoming,
        state: FileState::Asked { timeout_ms: 60_000 },
        ..super::outgoing("cancelled-callback", "opaque-peer", "file.txt", 0)
    };
    files.put(file.clone());
    drop(Prompt {
        broker: &broker,
        file: file.clone(),
    });
    assert!(receiver.await.is_err());
    let cancelled = File {
        state: FileState::Cancelled,
        ..file
    };
    assert_eq!(files.list(), [cancelled]);
    assert_eq!(broker.respond("cancelled-callback", true), NOT_KNOWN);
}
