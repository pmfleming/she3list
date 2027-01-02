//! What belongs to the connection that began it.
use std::{sync::Arc, time::Duration};

use clip_api::{
    WIPE,
    model::OperationStatus,
    params::WipeParams,
    refusals::{NoOperation, NotCancelled, NotWiped},
};
use shelllist_daemon_core::socket::Refused;
use tokio::sync::oneshot;

use super::ApiService;
use crate::{
    backend::ClipboardBackend,
    fake::{FakeBackend, until_inactive},
    history::HistoryBackend,
    settings::SettingsManager,
};

const MINE: &str = ":1.1";
const THEIRS: &str = ":1.2";

#[tokio::test]
async fn wipe_challenges_are_owner_scoped_single_use_and_released() {
    let settings = SettingsManager::isolated();
    // Explicit unsatisfied active intent, without reading or writing host
    // preferences. Fresh startup now correctly defaults to paused.
    assert!(settings.set_paused(false, false).await.is_err());
    let api = ApiService::with_settings(Arc::new(FakeBackend::default()), settings);
    let prepared = api.wipe_prepare(MINE).await;
    assert_eq!(prepared.confirmation, WIPE);
    let params = || WipeParams {
        challenge_id: prepared.id.clone(),
        response: WIPE.into(),
    };
    let over = Refused::Said(NotWiped::ChallengeOver);
    let foreign = api.wipe_commit(params(), THEIRS).await;
    assert_eq!(foreign, Err(over.clone()));
    assert!(api.wipe_challenges.lock().await.contains_key(&prepared.id));
    let wiped = api.wipe_commit(params(), MINE).await.unwrap();
    // Unavailable capture can acknowledge pause, but cannot resume. Only
    // the empty fake history is wiped; no host capture or storage is used.
    assert!(wiped.warning.is_some());
    assert!(!api.wipe_challenges.lock().await.contains_key(&prepared.id));
    assert_eq!(api.wipe_commit(params(), MINE).await, Err(over.clone()));

    // One that is too old is over too.
    let old = api.wipe_prepare(MINE).await.id;
    let mut challenges = api.wipe_challenges.lock().await;
    challenges.get_mut(&old).unwrap().expires = std::time::Instant::now();
    drop(challenges);
    let response = WIPE.into();
    let challenge_id = old;
    let params = WipeParams {
        challenge_id,
        response,
    };
    assert_eq!(api.wipe_commit(params, MINE).await, Err(over));

    api.wipe_prepare(MINE).await;
    let theirs = api.wipe_prepare(THEIRS).await.id;
    api.release_owner(MINE).await;
    let left = api.wipe_challenges.lock().await;
    assert_eq!(left.keys().collect::<Vec<_>>(), [&theirs]);
}

#[tokio::test]
async fn operations_are_owned_and_released_even_after_early_completion() {
    let backend = Arc::new(HistoryBackend::default());
    let api = Arc::new(ApiService::new(backend.clone()));
    let mut steps = api.operation_steps();
    let (raw, watched) = (api.operation_events(), api.clone());
    let observer = tokio::spawn(async move { watched.observe_operations(raw).await });
    let (finish_a, wait_a) = oneshot::channel();
    let (_finish_b, wait_b) = oneshot::channel();
    let a = backend.test_operation(wait_a).unwrap();
    let b = backend.test_operation(wait_b).unwrap();
    finish_a.send(true).unwrap();
    // Force terminal-before-registration, without relying on broadcast delivery.
    until_inactive(backend.as_ref(), &a.id).await;
    let settled = api.settle(a.clone(), MINE);
    assert_eq!(settled.status, OperationStatus::Completed);
    assert_eq!(api.operation(&a.id, MINE), Ok(settled));
    let settled = api.settle(b.clone(), THEIRS);
    assert_eq!(settled.status, OperationStatus::Started);
    assert_eq!(api.operation(&b.id, MINE), Err(NoOperation::NotKnown));

    api.release_owner(MINE).await;
    assert!(backend.active_operations().unwrap().contains(&b.id));
    api.release_owner(THEIRS).await;
    assert!(!backend.active_operations().unwrap().contains(&b.id));
    // The only step there was: everything else was in an answer.
    let cancelled = steps.recv().await.unwrap();
    assert_eq!(cancelled.id, b.id);
    assert_eq!(cancelled.status, OperationStatus::Cancelled);
    assert!(cancelled.revision > settled.revision);
    // Loss can precede registration. The transport says again that the caller is gone,
    // which must also cancel that newly accepted work, without a permanent tombstone.
    let (_finish, waiting) = oneshot::channel();
    let late = backend.test_operation(waiting).unwrap();
    api.settle(late.clone(), MINE);
    api.release_owner(MINE).await;
    assert!(!backend.active_operations().unwrap().contains(&late.id));
    observer.abort();
}

#[tokio::test]
async fn ownership_tracks_live_jobs_without_relying_on_event_delivery() {
    let backend = Arc::new(HistoryBackend::default());
    let api = ApiService::new(backend.clone());
    for early in [false, true] {
        for success in [false, true] {
            let mut events = backend.operation_events();
            let (finish, finished) = oneshot::channel();
            let operation = backend.test_operation(finished).unwrap();
            let started = events.recv().await.unwrap();
            assert_eq!(started.status, OperationStatus::Started);
            if !early {
                api.settle(operation.clone(), MINE);
                assert!(api.book().records[&operation.id].active());
            }
            finish.send(success).unwrap();
            let terminal = tokio::time::timeout(Duration::from_secs(20), events.recv());
            let terminal = terminal.await.unwrap().unwrap();
            let expected = if success {
                OperationStatus::Completed
            } else {
                OperationStatus::Failed
            };
            assert_eq!(terminal.status, expected);
            // No API event observer: the snapshot also covers lost/lagged events.
            if early {
                api.settle(operation.clone(), MINE);
            }
            api.refresh_operations();
            let book = api.book();
            let record = &book.records[&operation.id];
            assert_eq!(record.operation.status, terminal.status);
            assert_eq!(record.operation.message, terminal.message);
            assert!(!record.active());
        }
    }
    let (_finish, finished) = oneshot::channel();
    let operation = backend.test_operation(finished).unwrap();
    let not_known = Err(Refused::Said(NotCancelled::NotKnown));
    // What nobody has registered is nobody's.
    let refused = api.cancel_operation(&operation.id, MINE).await;
    assert_eq!(refused, not_known);
    api.settle(operation.clone(), MINE);
    let refused = api.cancel_operation(&operation.id, THEIRS).await;
    assert_eq!(refused, not_known);
    assert!(backend.active_operations().unwrap().contains(&operation.id));
    let cancelled = api.cancel_operation(&operation.id, MINE).await.unwrap();
    assert_eq!(cancelled.status, OperationStatus::Cancelled);
    let again = api.cancel_operation(&operation.id, MINE).await;
    assert_eq!(again, Err(Refused::Said(NotCancelled::TooLate)));
}
