use super::{ApplicationService, Arc, Duration, History, Ordering, now_milliseconds, time};
use crate::{
    model::ResourceUsage,
    persistence::testing::{Fixture, LONG},
};
use tokio::sync::oneshot;

#[tokio::test]
async fn shutdown_drains_sampling_and_serializes_final_save_after_older_writers()
-> anyhow::Result<()> {
    let fixture = Fixture::new().await;
    let service = ApplicationService::build_with(Arc::clone(&fixture.storage));
    let t = now_milliseconds() / 15_000 * 15_000 - 60_000;
    service
        .history
        .lock()
        .await
        .record("app", t, 1.0, &ResourceUsage::default())
        .await?;
    let mut old_writer = Arc::clone(&service.history).lock_owned().await;
    let (sample_done, release_sample) = oneshot::channel();
    let sampler_service = Arc::clone(&service);
    let sampler = tokio::spawn(async move {
        let _ = release_sample.await;
        sampler_service
            .history
            .lock()
            .await
            .record("app", t + 15_000, 1.0, &ResourceUsage::default())
            .await
            .unwrap();
    });
    service.background_tasks.lock().unwrap().push(sampler);
    let stopping = Arc::clone(&service);
    let shutdown = tokio::spawn(async move {
        stopping.shutdown().await;
    });
    time::timeout(LONG, async {
        while !service.stopping.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert!(!shutdown.is_finished());
    sample_done.send(()).unwrap();
    // An older write finishes while shutdown is waiting for serialization.
    old_writer.flush(false).await?;
    drop(old_writer);
    time::timeout(LONG, shutdown).await??;
    // The database is closed, so another process can have it at once.
    let fixture = Fixture::again(fixture.directory).await;
    let mut loaded = History::new(Arc::clone(&fixture.storage));
    let page = loaded.query_window("app", None, None, None, 10).await?;
    assert_eq!(page.points.len(), 2);
    assert!(service.request_permit().await.is_err());
    assert!(
        service
            .execute_owned(super::tests::close_missing(None), None)
            .await
            .is_err()
    );
    service.shutdown().await; // idempotent
    let api = crate::api::ApiService::new(service);
    assert_eq!(
        api.dispatch_owned("applications.query", serde_json::json!({}), None)
            .await["error"]["code"],
        "daemon-unavailable"
    );
    Ok(())
}

/// A caller of the socket goes away in the middle of the write that its question needed.
#[tokio::test]
async fn cancelled_history_caller_loses_nothing() -> anyhow::Result<()> {
    let fixture = Fixture::new().await;
    let service = ApplicationService::build_with(Arc::clone(&fixture.storage));
    let t = now_milliseconds() / 15_000 * 15_000 - 120_000;
    service
        .history
        .lock()
        .await
        .record("app", t + 1000, 1.0, &ResourceUsage::default())
        .await?;
    for polls in 0..20 {
        let mut asked = std::pin::pin!(
            service.resource_history(serde_json::from_str(r#"{"target_id":"app"}"#)?)
        );
        for _ in 0..polls {
            if futures::poll!(asked.as_mut()).is_ready() {
                break;
            }
            tokio::task::yield_now().await;
        }
    }
    time::timeout(Duration::from_secs(60), service.save_history()).await?;
    let mut history = service.history.lock().await;
    let page = history.query_window("app", None, None, None, 10).await?;
    assert_eq!(page.points.len(), 1);
    assert_eq!(page.points[0].resources.sample_count, 1);
    Ok(())
}

#[tokio::test]
async fn shutdown_rejects_prepared_actions_waiting_for_admission() {
    use futures::{pin_mut, poll};
    let service = ApplicationService::build();
    let request = service.request_permit().await.unwrap();
    let mut events = service.subscribe_operations();
    let registry = service.operations.lock().await;
    let execute = service.execute_owned(super::tests::close_missing(None), None);
    let shutdown = service.shutdown();
    pin_mut!(execute, shutdown);
    assert!(poll!(&mut execute).is_pending());
    assert!(poll!(&mut shutdown).is_pending());
    assert!(service.stopping.load(Ordering::Acquire));
    drop(registry);
    assert!(
        execute
            .await
            .unwrap_err()
            .to_string()
            .contains("shutting down")
    );
    assert!(
        poll!(&mut shutdown).is_pending(),
        "an admitted request still owns its permit"
    );
    drop(request);
    shutdown.await;
    assert!(service.operations.lock().await.cancel_all().is_empty());
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}
