use super::*;

/// Learns of an adapter while it is being ended.
struct Late(Arc<DeviceIdentityRegistry>);

impl Drop for Late {
    fn drop(&mut self) {
        self.0.register_adapter("hci7", "02:00:00:00:00:A7");
    }
}

/// Stops a backend that learns something new at that moment.
async fn stopped(config: &Config, before: impl FnOnce()) -> Result<()> {
    let backend = RecoveringBackend::load(config).unwrap();
    let pairing = PairingBroker::new(backend.identity_registry());
    let (began, has_begun) = tokio::sync::oneshot::channel();
    let late = Late(backend.identity_registry());
    backend.recovery.spawn("late", async move {
        let _late = late;
        let _ = began.send(());
        std::future::pending::<()>().await;
    });
    has_begun.await.unwrap();
    before();
    let stopped = backend.shutdown(&pairing).await;
    // What the writer would still do when it is dropped does not count.
    std::mem::forget(backend);
    stopped
}

#[tokio::test]
async fn what_is_learned_at_the_stop_is_saved_or_the_stop_says_why_not() {
    let root = tempfile::tempdir().unwrap();
    let config = Config {
        state_dir: Some(root.path().into()),
        ..Default::default()
    };
    stopped(&config, || {}).await.unwrap();
    let file = root.path().join("device-identities.json");
    let saved = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(saved.contains("02:00:00:00:00:A7"), "{saved:?}");

    let in_the_way = || {
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
    };
    std::fs::write(&file, saved.replace(":A7", ":A8")).unwrap();
    let error = format!("{:#}", stopped(&config, in_the_way).await.unwrap_err());
    assert!(error.contains("identity registry"), "{error}");
}
