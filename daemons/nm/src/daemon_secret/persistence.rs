//! Dispatch the D-Bus response before starting bounded, serialized durable writes.
use super::{PendingSecretRequest, SECRET_TIMEOUT, SecretPersistenceOutcome};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use zbus::object_server::ResponseDispatchNotifier;

pub(super) type Save = Box<dyn FnOnce(&AtomicBool) -> SecretPersistenceOutcome + Send>;
static CAPACITY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
static WRITER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
type Tickets = HashMap<String, Vec<Weak<AtomicBool>>>;
static TICKETS: OnceLock<Mutex<Tickets>> = OnceLock::new();

pub(super) fn ticket(path: &str) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut tickets = TICKETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    tickets.retain(|_, flags| {
        flags.retain(|flag| flag.strong_count() > 0);
        !flags.is_empty()
    });
    tickets
        .entry(path.into())
        .or_default()
        .push(Arc::downgrade(&cancelled));
    cancelled
}

pub(super) fn invalidate(path: &str) {
    let mut tickets = TICKETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    cancel(tickets.remove(path).into_iter().flatten());
}

pub(super) fn invalidate_all() {
    let mut tickets = TICKETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    cancel(tickets.drain().flat_map(|(_, flags)| flags));
}

fn cancel(flags: impl Iterator<Item = Weak<AtomicBool>>) {
    for flag in flags.filter_map(|flag| flag.upgrade()) {
        flag.store(true, Ordering::Release);
    }
}

#[cfg(test)]
pub(super) fn count() -> usize {
    let tickets = TICKETS.get_or_init(Default::default).lock().unwrap();
    tickets.values().map(Vec::len).sum()
}

#[cfg(test)]
pub(super) async fn writer_guard_for_test() -> tokio::sync::MutexGuard<'static, ()> {
    WRITER.lock().await
}

pub(super) fn after_reply<T>(
    response: T,
    request: Arc<PendingSecretRequest>,
    save: Option<Save>,
) -> ResponseDispatchNotifier<T> {
    // Register before reply dispatch so deletion can invalidate even a save
    // whose response has not been sent yet. A save always carries its ticket.
    let save = save.map(|save| (ticket(&request.connection_path), save));
    let (response, dispatched) = ResponseDispatchNotifier::new(response);
    tokio::spawn(async move {
        dispatched.await;
        let owner = request.nm_owner.clone();
        if super::ensure_secret_owner(owner.as_deref()).is_err() {
            request.close();
            return;
        }
        request.open.store(false, Ordering::Release);
        super::emit_secret_event(nm_api::events::SecretEvent::Delivered {
            request_id: request.id.clone(),
        });
        let Some((cancelled, save)) = save else {
            return;
        };
        let outcome = persist(owner, cancelled, save).await;
        super::emit_secret_persistence(&request.id, &request.connection_path, outcome);
    });
    response
}

#[cfg(test)]
#[test]
fn queued_saves_cannot_resurrect_deleted_secrets_and_capacity_is_bounded() -> anyhow::Result<()> {
    crate::test_support::workflows::isolated(
        concat!(
            module_path!(),
            "::queued_saves_cannot_resurrect_deleted_secrets_and_capacity_is_bounded"
        ),
        || {
            tokio::runtime::Handle::current().block_on(async {
                let (ran, finished) = tokio::sync::oneshot::channel();
                let path = "/undispatched".try_into().unwrap();
                let response = after_reply(
                    (),
                    Arc::new(PendingSecretRequest::new(path, "vpn", Vec::new(), 0)),
                    Some(Box::new(move |_| {
                        let _ = ran.send(());
                        SecretPersistenceOutcome::Stored
                    })),
                );
                invalidate("/undispatched");
                drop(response); // Release the dispatch notification only after invalidation.
                assert!(
                    tokio::time::timeout(std::time::Duration::from_secs(1), finished)
                        .await
                        .unwrap()
                        .is_err(),
                    "invalidated save must be dropped without running"
                );

                let writer = WRITER.lock().await;
                let flag = ticket("/forgotten");
                let pending = tokio::spawn(persist(
                    None,
                    flag,
                    Box::new(|_| panic!("forgotten secret was persisted")),
                ));
                tokio::task::yield_now().await;
                invalidate("/forgotten");
                drop(writer);
                assert!(matches!(
                    pending.await.unwrap(),
                    SecretPersistenceOutcome::Failed(_)
                ));
                let _full = CAPACITY.acquire_many(8).await.unwrap();
                let result = persist(
                    None,
                    ticket("/full"),
                    Box::new(|_| panic!("full queue accepted a save")),
                )
                .await;
                assert!(matches!(result, SecretPersistenceOutcome::Failed(_)));
            });
            Ok(())
        },
    )
}

async fn persist(
    owner: Option<String>,
    cancelled: Arc<AtomicBool>,
    save: Save,
) -> SecretPersistenceOutcome {
    let Ok(_capacity) = CAPACITY.try_acquire() else {
        return SecretPersistenceOutcome::Failed(
            "Credential confirmation queue is full; retry saving".into(),
        );
    };
    let Ok(_writer) = tokio::time::timeout(SECRET_TIMEOUT, WRITER.lock()).await else {
        return SecretPersistenceOutcome::Failed(
            "Credential confirmation expired in queue; retry saving".into(),
        );
    };
    if cancelled.load(Ordering::Acquire) {
        return SecretPersistenceOutcome::Failed(
            "Credential saving cancelled before storage".into(),
        );
    }
    if super::ensure_secret_owner(owner.as_deref()).is_err() {
        return SecretPersistenceOutcome::Failed("NetworkManager changed before saving".into());
    }
    tokio::task::spawn_blocking(move || save(&cancelled))
        .await
        .unwrap_or_else(|_| {
            SecretPersistenceOutcome::Failed(
                "Credential confirmation worker stopped; retry saving".into(),
            )
        })
}
