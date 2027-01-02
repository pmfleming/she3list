use super::*;
use crate::daemon::tests::{stubborn_backend, test_backend};

fn coordinator(complete: bool) -> Arc<OperationCoordinator> {
    let backend = test_backend(complete, false, Default::default());
    OperationCoordinator::new(backend, Default::default())
}

fn start(c: &Arc<OperationCoordinator>, key: &str, owner: &str) -> Answer<Operation, NotBegun> {
    let params = DeviceOperationParams {
        key: key.into(),
        operation: DeviceOperation::CONNECT,
    };
    c.start(params, owner, owner)
}

fn stage(c: &Arc<OperationCoordinator>, id: &str, owner: &str) -> Answer<Stage, NoRequest> {
    c.follow(id, owner).map(|steps| steps.borrow().stage)
}

const BUSY: Refused<NotBegun> = Refused::Said(NotBegun::DeviceBusy);

async fn soon<T>(work: impl Future<Output = T>) -> T {
    let work = tokio::time::timeout(Duration::from_secs(1), work);
    work.await.expect("too late")
}

/// What it is when it gets there. Steps before may be missed.
async fn until(steps: &mut watch::Receiver<Operation>, stage: Stage) -> Operation {
    let fits = steps.wait_for(|operation| operation.stage == stage);
    soon(fits).await.unwrap().clone()
}

/// Each step is one more, also when nobody reads them in time; the last one stays, and only
/// its owner hears of any.
#[tokio::test]
async fn an_operation_is_its_owners_from_its_begin_to_after_its_end() {
    let c = coordinator(false);
    let queued = start(&c, "device", "owner").unwrap();
    assert_eq!((queued.revision, queued.stage), (1, Stage::Queued));
    let id = &*queued.request_id;
    let mut steps = c.follow(id, "owner").unwrap();
    assert_eq!(*steps.borrow(), queued, "the stream begins with the answer");
    let running = until(&mut steps, Stage::Connecting).await;
    assert_eq!(running.revision, 3);
    assert_eq!(c.of("owner").active, std::slice::from_ref(&running));
    assert_eq!(running.snapshot, None);

    assert_eq!(stage(&c, id, "foreign"), Err(NOT_KNOWN));
    assert_eq!(c.of("foreign"), Operations::default());
    assert_eq!(c.cancel(id, "foreign").await, Err(NOT_KNOWN));
    assert_eq!(*steps.borrow(), running);

    let terminal = c.cancel(id, "owner").await.unwrap();
    assert_eq!((terminal.revision, terminal.stage), (4, Stage::Cancelled));
    assert_eq!(until(&mut steps, Stage::Cancelled).await, terminal);
    assert!(steps.changed().await.is_err(), "it goes on after its end");
    let later = c.follow(id, "owner").unwrap();
    assert_eq!(*later.borrow(), terminal);
    let Operations { active, recent } = c.of("owner");
    assert_eq!((active, recent), (vec![], vec![terminal]));
    assert_eq!(c.cancel(id, "owner").await, Err(NOT_KNOWN));
    assert_eq!(stage(&c, id, "foreign"), Err(NOT_KNOWN));
    assert_eq!(stage(&c, "missing", "owner"), Err(NOT_KNOWN));
    // A read begins nothing.
    assert_eq!(c.counts(), (0, 1));
}

/// A step that was still on its way when the operation was cancelled is not told any more,
/// neither before its end nor after it.
#[tokio::test]
async fn progress_after_a_cancellation_is_not_told() {
    let c = coordinator(false);
    let id = start(&c, "device", "owner").unwrap().request_id;
    let mut steps = c.follow(&id, "owner").unwrap();
    until(&mut steps, Stage::Connecting).await;
    let progress = c.progress(&id);
    progress(Stage::ResolvingServices);
    assert_eq!(steps.borrow_and_update().revision, 4);
    {
        let cancellation = std::pin::pin!(c.cancel(&id, "owner"));
        assert!(futures::poll!(cancellation).is_pending());
    }
    progress(Stage::Trusting);
    assert!(!steps.has_changed().unwrap());
    let end = until(&mut steps, Stage::Cancelled).await;
    assert_eq!(end.revision, 5);
    progress(Stage::Trusting);
    let later = c.follow(&id, "owner").unwrap();
    assert_eq!(*later.borrow(), end);
}

#[tokio::test]
async fn abandoned_cancel_waiter_retains_admission_until_the_worker_and_terminal_are_reconciled() {
    let c = coordinator(false);
    let id = start(&c, "device", "owner").unwrap().request_id;
    {
        let cancellation = std::pin::pin!(c.cancel(&id, "owner"));
        assert!(futures::poll!(cancellation).is_pending());
        // Drop the caller at the first suspension after cancellation was accepted.
    }
    let mut steps = c.follow(&id, "owner").unwrap();
    assert!(!steps.borrow().stage.is_over());
    assert_eq!(start(&c, "device", "peer"), Err(BUSY));
    until(&mut steps, Stage::Cancelled).await;
    assert!(start(&c, "device", "peer").is_ok());
    c.cancel_owner("peer").await;
}

/// Nobody watches, and an operation ends while it is asked about: it is always one of the two,
/// under way or over.
#[tokio::test]
async fn quiet_terminal_loss_and_completion_status_race_never_report_a_missing_active_id() {
    let c = coordinator(true);
    let mut ids = std::collections::HashSet::new();
    for _ in 0..20 {
        // Completion releases the device.
        let id = start(&c, "device", "owner").unwrap().request_id;
        assert!(ids.insert(id.clone()));
        soon(async {
            while !stage(&c, &id, "owner").unwrap().is_over() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        let end = c.follow(&id, "owner").unwrap().borrow().clone();
        assert_eq!((end.revision, end.stage), (4, Stage::Completed));
        assert!(end.snapshot.is_some());
    }
}

#[tokio::test]
async fn terminals_are_bounded_expire_and_do_not_release_other_active_work() {
    let c = coordinator(false);
    // Zero retention for a deterministic expiry witness (RecentResults uses Instant,
    // not Tokio's paused clock). Production policy is asserted independently below.
    c.state().recent = RecentResults::new(1, Some(Duration::ZERO));
    let a = start(&c, "a", "owner").unwrap().request_id;
    let b = start(&c, "b", "peer").unwrap().request_id;
    c.cancel_owner("owner").await;
    assert_eq!(stage(&c, &a, "owner"), Err(NOT_KNOWN));
    assert!(stage(&c, &b, "peer").is_ok());
    assert_eq!(c.of("peer").active.len(), 1);
    c.state().recent = RecentResults::new(1, Some(TERMINAL_RETENTION));
    c.cancel(&b, "peer").await.unwrap();
    let d = start(&c, "d", "owner").unwrap().request_id;
    c.cancel(&d, "owner").await.unwrap();
    assert_eq!(stage(&c, &b, "peer"), Err(NOT_KNOWN));
    assert_eq!(stage(&c, &d, "owner"), Ok(Stage::Cancelled));
    assert_eq!(MAX_ENDED_OPERATIONS, 64);
    assert_eq!(TERMINAL_RETENTION, Duration::from_secs(300));
}

/// The list says what became of each. What the devices are then is with the operation itself.
#[tokio::test]
async fn a_list_of_operations_has_no_state_of_the_devices() {
    let c = coordinator(true);
    for _ in 0..3 {
        let id = start(&c, "device", "owner").unwrap().request_id;
        let mut steps = c.follow(&id, "owner").unwrap();
        assert!(until(&mut steps, Stage::Completed).await.snapshot.is_some());
    }
    let recent = c.of("owner").recent;
    assert_eq!(recent.len(), 3);
    assert!(recent.iter().all(|it| it.snapshot.is_none()));
}

/// It holds its thread and cannot be stopped. Whoever cancels it is not kept waiting, and is
/// not told that it has stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_does_not_stop_keeps_nobody_waiting() {
    let backend = stubborn_backend(Duration::from_secs(2));
    let mut c = OperationCoordinator::new(backend, Default::default());
    Arc::get_mut(&mut c).unwrap().worker_limit = Duration::from_millis(50);
    let id = start(&c, "device", "owner").unwrap().request_id;
    let mut steps = c.follow(&id, "owner").unwrap();
    until(&mut steps, Stage::Connecting).await;
    let ended = soon(async { tokio::join!(c.cancel(&id, "owner"), c.cancel(&id, "owner")) });
    let (first, second) = ended.await;
    let first = first.unwrap();
    assert_eq!(first.stage, Stage::Failed(Fault::Said(Trouble::Late)));
    assert_eq!(second, Ok(first));
}

/// One caller cannot take all the room there is.
#[tokio::test]
async fn a_caller_has_so_many_operations_at_once() {
    let c = coordinator(false);
    for number in 0..LIMITS.per_owner {
        start(&c, &format!("device-{number}"), "owner").unwrap();
    }
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(start(&c, "one-more", "owner"), Err(busy));
    assert!(start(&c, "one-more", "peer").is_ok());
    assert_eq!(c.counts(), (LIMITS.per_owner + 1, 0));
    c.cancel_owner("owner").await;
    assert!(start(&c, "device-0", "owner").is_ok());
    c.shutdown().await;
}

/// The caller of a cancellation has gone, and the operation has not ended yet.
#[tokio::test]
async fn a_shutdown_waits_for_the_operations_that_are_being_cancelled() {
    let c = coordinator(false);
    let id = start(&c, "device", "owner").unwrap().request_id;
    {
        let cancellation = std::pin::pin!(c.cancel(&id, "owner"));
        assert!(futures::poll!(cancellation).is_pending());
    }
    c.shutdown().await;
    let metrics = tokio::runtime::Handle::current().metrics();
    assert_eq!(metrics.num_alive_tasks(), 0);
}

/// The next step of it would be a word to BlueZ.
#[tokio::test]
async fn an_operation_ends_as_soon_as_the_daemon_begins_to_stop() {
    let c = coordinator(false);
    start(&c, "device", "owner").unwrap();
    c.stopping.begin();
    let ended = || {
        let state = c.state();
        let (_, task) = state.active.iter().next().unwrap();
        task.value.worker.as_ref().unwrap().is_finished()
    };
    soon(async {
        while !ended() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
