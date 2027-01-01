use super::*;
use std::sync::Mutex as StdMutex;

fn coordinator(complete: bool) -> Arc<OperationCoordinator> {
    let backend =
        crate::daemon::tests::test_backend(complete, false, Arc::new(StdMutex::new(Vec::new())));
    OperationCoordinator::new(backend, Default::default())
}

async fn start(
    c: &Arc<OperationCoordinator>,
    key: &str,
    owner: &str,
) -> Result<OperationEvent, Option<ErrorCode>> {
    let params = json!({"key": key, "operation": "connect"});
    let params = serde_json::from_value(params).unwrap();
    let receipt = c.start_owned(params, Some(owner.into())).await;
    receipt.map_err(|refusal| ErrorCode::parse(&refusal.error.code))
}

async fn status(
    c: &Arc<OperationCoordinator>,
    id: &str,
    owner: Option<&str>,
) -> Result<OperationEvent, Option<ErrorCode>> {
    let status = c.status(id, owner).await;
    status.map_err(|refusal| ErrorCode::parse(&refusal.error.code))
}

const UNKNOWN: Result<OperationEvent, Option<ErrorCode>> = Err(Some(ErrorCode::RequestNotFound));
const BUSY: Result<OperationEvent, Option<ErrorCode>> = Err(Some(ErrorCode::DeviceBusy));

/// Polls an operation the owner can always read until it reaches `state`.
async fn await_state(
    c: &Arc<OperationCoordinator>,
    id: &str,
    state: &str,
    why: &str,
) -> OperationEvent {
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let status = status(c, id, Some("owner")).await.expect(why);
            if status.state == state {
                return status;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn status_is_atomic_owned_and_identical_to_each_published_revision() {
    let c = coordinator(false);
    let mut events = c.subscribe();
    let queued = start(&c, "device", "owner").await.unwrap();
    assert_eq!(queued.revision, 1);
    let id = queued.request_id.as_str();
    let mut previous = 1;
    for _ in 0..2 {
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(event.event.revision > previous);
        previous = event.event.revision;
        assert!(event.visible_to(Some("owner")));
        assert!(!event.visible_to(Some("foreign")));
    }
    let running = status(&c, id, Some("owner")).await.unwrap();
    assert_eq!(running.revision, previous);
    assert_eq!(running.stage, "connecting");
    for owner in [None, Some("foreign")] {
        assert_eq!(status(&c, id, owner).await, UNKNOWN);
        assert_eq!(c.snapshot(owner).await, Operations::default());
        assert!(!c.cancel_owned(id, owner).await);
    }
    assert!(c.cancel_owned(id, Some("owner")).await);
    let terminal = events.recv().await.unwrap().event;
    assert_eq!(terminal.revision, previous + 1);
    assert_eq!(terminal.state, "cancelled");
    assert_eq!(status(&c, id, Some("owner")).await.as_ref(), Ok(&terminal));
    assert_eq!(c.snapshot(Some("owner")).await.recent, [terminal]);
    assert!(!c.cancel_owned(id, Some("owner")).await);
    assert_eq!(status(&c, id, Some("foreign")).await, UNKNOWN);
    assert_eq!(status(&c, "missing", Some("owner")).await, UNKNOWN);
}

#[tokio::test]
async fn abandoned_cancel_waiter_retains_admission_until_the_worker_and_terminal_are_reconciled() {
    let c = coordinator(false);
    let receipt = start(&c, "device", "owner").await.unwrap();
    let id = receipt.request_id.as_str();
    {
        let cancellation = c.cancel_owned(id, Some("owner"));
        tokio::pin!(cancellation);
        assert!(futures::poll!(&mut cancellation).is_pending());
        // Drop the caller at the first suspension after cancellation was accepted.
    }
    assert!(status(&c, id, Some("owner")).await.is_ok());
    assert_eq!(start(&c, "device", "peer").await, BUSY);
    let why = "losing the Cancel waiter cannot lose the accepted operation";
    await_state(&c, id, "cancelled", why).await;
    assert!(start(&c, "device", "peer").await.is_ok());
    c.cancel_owner("peer").await;
}

#[tokio::test]
async fn quiet_terminal_loss_and_completion_status_race_never_report_a_missing_active_id() {
    let c = coordinator(true);
    let mut ids = std::collections::HashSet::new();
    for _ in 0..20 {
        let receipt = start(&c, "device", "owner").await.unwrap();
        let id = receipt.request_id.as_str();
        assert!(ids.insert(id.to_owned()));
        // Intentionally no subscription: completion must be recoverable in silence.
        let why = "active -> terminal has no missing-result window";
        let status = await_state(&c, id, "completed", why).await;
        assert!(status.revision >= 3);
    }
}

#[tokio::test]
async fn terminals_are_bounded_expire_and_do_not_release_other_active_work() {
    let c = coordinator(false);
    // Zero retention for a deterministic expiry witness (RecentResults uses Instant,
    // not Tokio's paused clock). Production policy is asserted independently below.
    c.state.lock().await.recent = RecentResults::new(1, Some(Duration::ZERO));
    let a = start(&c, "a", "owner").await.unwrap();
    let b = start(&c, "b", "peer").await.unwrap();
    let (a_id, b_id) = (a.request_id.as_str(), b.request_id.as_str());
    c.cancel_owner("owner").await;
    assert_eq!(status(&c, a_id, Some("owner")).await, UNKNOWN);
    assert!(status(&c, b_id, Some("peer")).await.is_ok());
    assert_eq!(c.snapshot(Some("peer")).await.active.len(), 1);
    c.state.lock().await.recent = RecentResults::new(1, Some(TERMINAL_RETENTION));
    assert!(c.cancel_owned(b_id, Some("peer")).await);
    let d = start(&c, "d", "owner").await.unwrap();
    let d_id = d.request_id.as_str();
    assert!(c.cancel_owned(d_id, Some("owner")).await);
    assert_eq!(status(&c, b_id, Some("peer")).await, UNKNOWN);
    assert!(status(&c, d_id, Some("owner")).await.is_ok());
    assert_eq!(MAX_ENDED_OPERATIONS, 64);
    assert_eq!(TERMINAL_RETENTION, Duration::from_secs(300));
}

#[tokio::test]
async fn last_exact_progress_revision_reserves_a_terminal_and_stale_callbacks_cannot_publish() {
    let c = coordinator(false);
    let mut events = c.subscribe();
    let receipt = start(&c, "device", "owner").await.unwrap();
    let id = receipt.request_id.as_str();
    // Wait until backend reached its pending effect, retaining admission.
    for _ in 0..2 {
        events.recv().await.unwrap();
    }
    let event = {
        let mut state = c.state.lock().await;
        let task = state.active.get_mut(id).unwrap();
        task.update.event.revision = MAX_REVISION - 2;
        task.update.event.clone()
    };
    let progress = c.progress_reporter(&event);
    progress("waiting");
    assert_eq!(
        events.recv().await.unwrap().event.revision,
        MAX_REVISION - 1
    );
    progress("ignored");
    assert!(events.try_recv().is_err());
    assert!(c.cancel_owned(id, Some("owner")).await);
    assert_eq!(events.recv().await.unwrap().event.revision, MAX_REVISION);
    progress("late");
    assert!(events.try_recv().is_err());
    assert!(start(&c, "device", "peer").await.is_ok());
    c.cancel_owner("peer").await;
}

/// The caller of a cancellation has gone, and the operation has not ended yet.
#[tokio::test]
async fn a_shutdown_waits_for_the_operations_that_are_being_cancelled() {
    let c = coordinator(false);
    let receipt = start(&c, "device", "owner").await.unwrap();
    {
        let cancellation = c.cancel_owned(&receipt.request_id, Some("owner"));
        tokio::pin!(cancellation);
        assert!(futures::poll!(&mut cancellation).is_pending());
    }
    c.shutdown().await;
    let metrics = tokio::runtime::Handle::current().metrics();
    assert_eq!(metrics.num_alive_tasks(), 0);
}

/// The next step of it would be a word to BlueZ.
#[tokio::test]
async fn an_operation_ends_as_soon_as_the_daemon_begins_to_stop() {
    let c = coordinator(false);
    start(&c, "device", "owner").await.unwrap();
    c.stopping.begin();
    let ended = async || {
        let state = c.state.lock().await;
        let (_, task) = state.active.iter().next().unwrap();
        task.value.handle.as_ref().unwrap().is_finished()
    };
    tokio::time::timeout(Duration::from_secs(1), async {
        while !ended().await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("it goes on");
}
