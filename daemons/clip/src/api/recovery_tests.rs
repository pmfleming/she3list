use super::*;
use crate::{
    backend::{BackendMutation, ClipboardBackend},
    fake::{DetailsGate, FakeBackend, text_entry, until_inactive},
    history::HistoryBackend,
};

#[tokio::test]
async fn quiet_terminal_loss_recovers_by_owned_read_without_restarting_work() {
    let backend = Arc::new(HistoryBackend::default());
    let api = ApiService::new(backend.clone());
    let (finish, finished) = tokio::sync::oneshot::channel();
    let operation = backend.test_operation(finished).unwrap();
    api.settle(operation.clone(), "a");
    let id = operation.id.as_str();
    let first = api.operation_status(id, "a").unwrap();
    assert_eq!(first.status, OperationStatus::Started);
    let not_known = Err(Refused::Said(NoOperation::NotKnown));
    assert_eq!(api.operation_status(id, "b"), not_known);
    finish.send(true).unwrap();
    until_inactive(backend.as_ref(), id).await;
    // No event observer was running: the retained native result is authoritative.
    let terminal = api.operation_status(id, "a").unwrap();
    assert_eq!(terminal.status, OperationStatus::Completed);
    assert!(terminal.revision > first.revision);
    assert_eq!(api.operation_status(id, "a"), Ok(terminal));
    assert!(backend.active_operations().unwrap().is_empty());
    let mut book = api.book();
    book.records.get_mut(id).unwrap().updated = Instant::now() - operations::RETENTION;
    drop(book);
    assert_eq!(api.operation_status(id, "a"), not_known);
    let none = api.operation_status("", "a");
    assert!(matches!(none, Err(Refused::Invalid { .. })), "{none:?}");
}

#[tokio::test]
async fn history_reads_are_token_sealed_and_share_invalidation_watermarks() {
    let gate = DetailsGate::new(1);
    let mut backend = FakeBackend::with_entries(vec![text_entry("one")]);
    backend.hooks.query_gate = Some(gate.clone());
    let backend = Arc::new(backend);
    let api = Arc::new(ApiService::new(backend.clone()));
    let query = {
        let api = api.clone();
        async move || api.history_query(QueryParams::default(), "a").await
    };
    let old = query().await.unwrap();
    gate.entered.notified().await;
    assert_eq!(old.seal, api.observe_history().await.unwrap().seal);
    let queried = tokio::spawn(async move { query().await });
    gate.entered.notified().await;
    let removed = backend.mutate("one", Some(1), BackendMutation::Remove);
    removed.await.unwrap();
    gate.release.add_permits(1);
    // One storage round trip yields one consistent snapshot: the gated query
    // reports the post-mutation catalog instead of failing as stale.
    let queried = queried.await.unwrap().unwrap();
    assert_eq!(queried.revision, 0);
    let current = api.observe_history().await.unwrap();
    assert_eq!(queried.seal, current.seal);
    assert_eq!(current.revision, 0); // content tokens are not counters
    assert_eq!(current.seal.epoch, old.seal.epoch);
    assert!(current.seal.revision > old.seal.revision);
    assert_eq!(api.history_revision().await, Ok(current));
}
/// Recording as the settings see it, on a real store.
struct Switch(
    std::sync::atomic::AtomicBool,
    crate::history_store::HistoryStore,
);
#[async_trait::async_trait]
impl crate::capture::CaptureControl for Switch {
    async fn set_paused(&self, paused: bool, _: u64) -> Result<(), String> {
        let apply = || {
            let mut policy = self.1.policy()?;
            policy.admission = !paused;
            self.1.apply_policy(policy)
        };
        apply().map_err(|error| error.to_string())?;
        self.0.store(paused, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    async fn is_paused(&self) -> Result<bool, String> {
        Ok(self.0.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// Whatever becomes of a wipe, the person still wants what is copied after it.
#[tokio::test(flavor = "multi_thread")]
async fn recording_goes_on_after_a_wipe_that_leaves_something_or_does_not_happen() {
    for (case, stands_in_the_way) in [
        ("whole", None),
        // A file where a folder should be, and a folder where the new history should be.
        ("left", Some("cache")),
        ("refused", Some("store/history.db-wiped/made-up")),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let folder = |name: &str| Some(directory.path().join(name));
        let backend = Arc::new(
            HistoryBackend::open(&crate::Config {
                runtime_dir: folder("run"),
                history: folder("store/history.db"),
                cache_dir: folder("cache"),
                generated_images: folder("images"),
                ..crate::Config::default()
            })
            .unwrap(),
        );
        let store = backend.store().unwrap();
        std::fs::create_dir_all(directory.path().join("state")).unwrap();
        let api = ApiService::with_settings(
            backend.clone(),
            crate::settings::SettingsManager::with_store(
                folder("state/recording"),
                Arc::new(Switch(true.into(), store.clone())),
                store.clone(),
            ),
        );
        api.initialize().await;
        let resume = PauseParams {
            paused: false,
            private_mode: false,
        };
        assert!(!api.set_paused(resume).await.unwrap().paused);
        store.insert("text/plain", b"made-up").unwrap();
        if let Some(name) = stands_in_the_way {
            let place = directory.path().join(name);
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            std::fs::write(place, b"made-up").unwrap();
        }
        let prepared = api.wipe_prepare("a").await;
        let commit = WipeParams {
            challenge_id: prepared.id,
            response: clip_api::WIPE.into(),
        };
        let answer = api.wipe_commit(commit, "a").await;
        let warned = answer.map(|it| it.warning.is_some());
        let expected = match case {
            "refused" => None,
            _ => Some(case == "left"),
        };
        assert_eq!(
            warned.as_ref().ok(),
            expected.as_ref(),
            "{case}: {warned:?}"
        );

        let capture = api.get_settings().await.unwrap().capture;
        assert!(capture.verified, "{case}: {capture:?}");
        assert_eq!(capture.paused, Some(false), "{case}: {capture:?}");
        store
            .insert("text/plain", b"copied after the wipe")
            .unwrap();
        let page = api.history_query(QueryParams::default(), "a").await;
        let total = if case == "refused" { 2 } else { 1 };
        assert_eq!(page.unwrap().total, total, "{case}");
        backend.shutdown().await.unwrap();
    }
}
