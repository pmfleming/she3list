use super::*;
use crate::{
    backend::{BackendMutation, ClipboardBackend},
    fake::{DetailsGate, FakeBackend},
    history::HistoryBackend,
};
use clip_api::{
    methods::{GetSettings, HistoryQuery, SetPaused, WipeCommit, WipePrepare},
    params::{PauseParams, QueryParams, WipeParams},
};
use serde_json::json;

#[tokio::test]
async fn quiet_terminal_loss_recovers_by_owned_read_without_restarting_work() {
    let backend = Arc::new(HistoryBackend::default());
    let api = ApiService::new(backend.clone());
    let (finish, finished) = tokio::sync::oneshot::channel();
    let operation = backend.test_operation(finished).unwrap();
    api.track_operation(operation.clone(), Some("a".into()));
    let params = || json!({"operation_id":operation.id});
    let first = api
        .dispatch_owned("clipboard.operation.status", params(), Some("a".into()))
        .await;
    assert_eq!(first["data"]["operation"]["status"], "started");
    for owner in [None, Some("b".into())] {
        assert_eq!(
            api.dispatch_owned("clipboard.operation.status", params(), owner)
                .await["error"]["code"],
            "operation-unknown"
        );
    }
    finish.send(true).unwrap();
    crate::fake::until_inactive(backend.as_ref(), &operation.id).await;
    // No event observer was running: the retained native result is authoritative.
    let terminal = api
        .dispatch_owned("clipboard.operation.status", params(), Some("a".into()))
        .await;
    assert_eq!(terminal["data"]["operation"]["status"], "completed");
    assert!(
        terminal["data"]["operation"]["_publication"]["revision"]
            .as_u64()
            .unwrap()
            > first["data"]["operation"]["_publication"]["revision"]
                .as_u64()
                .unwrap()
    );
    assert_eq!(
        api.dispatch_owned("clipboard.operation.status", params(), Some("a".into()))
            .await,
        terminal
    );
    assert!(backend.active_operations().unwrap().is_empty());
    api.operations
        .lock()
        .unwrap()
        .records
        .get_mut(&operation.id)
        .unwrap()
        .updated = Instant::now() - operations::RETENTION;
    assert_eq!(
        api.dispatch_owned("clipboard.operation.status", params(), Some("a".into()))
            .await["error"]["code"],
        "operation-unknown"
    );
    assert_eq!(
        api.dispatch_owned(
            "clipboard.operation.status",
            json!({"operation_id":"", "retry":true}),
            Some("a".into())
        )
        .await["error"]["code"],
        "validation-error"
    );
}

#[tokio::test]
async fn history_reads_are_token_sealed_and_share_invalidation_watermarks() {
    let summary =
        clip_api::fixtures::contract_fixture().unwrap()["history_example"]["entries"][0].clone();
    let entry = serde_json::from_value(
        json!({"entry":summary,"text":"test","files":[],"image":null,"preview_truncated":false}),
    )
    .unwrap();
    let gate = DetailsGate::new(1);
    let mut backend = FakeBackend::with_entries(vec![entry]);
    backend.hooks.query_gate = Some(gate.clone());
    let backend = Arc::new(backend);
    let api = Arc::new(ApiService::new(backend.clone()));
    let old = api.dispatch("clipboard.history.query", json!({})).await;
    assert_eq!(old["ok"], true);
    gate.entered.notified().await;
    assert_eq!(
        old["data"]["_history"],
        json!(api.history_observation().await.unwrap().seal)
    );
    let queried = api.clone();
    let query =
        tokio::spawn(async move { queried.dispatch("clipboard.history.query", json!({})).await });
    tokio::time::timeout(Duration::from_secs(2), gate.entered.notified())
        .await
        .unwrap();
    backend
        .mutate("entry-example", Some(1), BackendMutation::Remove)
        .await
        .unwrap();
    gate.release.add_permits(1);
    // One storage round trip yields one consistent snapshot: the gated query
    // reports the post-mutation catalog instead of failing as stale.
    let queried = query.await.unwrap();
    assert_eq!(queried["ok"], true);
    assert_eq!(queried["data"]["history"]["snapshot_revision"], "0");
    let current = json!(api.history_observation().await.unwrap());
    assert_eq!(queried["data"]["_history"], current["_history"]);
    assert_eq!(current["history_revision"], "0"); // content tokens are not counters
    assert!(
        current["_history"]["revision"].as_u64().unwrap()
            > old["data"]["_history"]["revision"].as_u64().unwrap()
    );
    let revision = api.dispatch("clipboard.history.revision", json!({})).await;
    assert_eq!(revision["data"]["_history"], current["_history"]);
    assert_eq!(revision["data"]["snapshot_revision"], "0");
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
        let resumed = api.ask::<SetPaused>("a", &resume).await.unwrap();
        assert!(!resumed.capture.paused);
        store.insert("text/plain", b"made-up").unwrap();
        if let Some(name) = stands_in_the_way {
            let place = directory.path().join(name);
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            std::fs::write(place, b"made-up").unwrap();
        }
        let prepared = api.ask::<WipePrepare>("a", &json!({})).await.unwrap();
        let commit = WipeParams {
            challenge_id: prepared.id,
            response: clip_api::WIPE.into(),
        };
        let answer = api.ask::<WipeCommit>("a", &commit).await;
        let warned = answer.map(|it| it.result.warning.is_some());
        let expected = match case {
            "refused" => None,
            _ => Some(case == "left"),
        };
        assert_eq!(
            warned.as_ref().ok(),
            expected.as_ref(),
            "{case}: {warned:?}"
        );

        let settings = api.ask::<GetSettings>("a", &json!({})).await.unwrap();
        let capture = settings.capture;
        assert!(capture.verified, "{case}: {capture:?}");
        assert_eq!(capture.paused, Some(false), "{case}: {capture:?}");
        store
            .insert("text/plain", b"copied after the wipe")
            .unwrap();
        let page = api.ask::<HistoryQuery>("a", &QueryParams::default()).await;
        let total = if case == "refused" { 2 } else { 1 };
        assert_eq!(page.unwrap().history.total, total, "{case}");
        backend.shutdown().await.unwrap();
    }
}
