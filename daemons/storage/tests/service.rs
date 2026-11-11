use serde_json::json;
use storage_daemon::{model::*, service::Service, state};

#[test]
fn policy_changes_keep_measurements_and_invalidate_only_the_manual_revision() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy::default(),
    };
    let original = Snapshot {
        revision: "previous".into(),
        scanned_at: 123,
        complete: true,
        ..Default::default()
    };
    let path = state::directory(&config).join("snapshot.json");
    state::save(&path, &original).unwrap();
    let service = Service::new(config.clone()).unwrap();
    service
        .dispatch(
            "storage.setPolicy",
            serde_json::to_value(&config.policy).unwrap(),
        )
        .unwrap();
    assert_eq!(
        state::load::<Snapshot>(&path).unwrap().unwrap().revision,
        "previous"
    );
    let mut policy = config.policy.clone();
    policy.shutdown_enabled = false;
    service
        .dispatch("storage.setPolicy", serde_json::to_value(&policy).unwrap())
        .unwrap();
    policy.shutdown_enabled = true;
    service
        .dispatch("storage.setPolicy", serde_json::to_value(&policy).unwrap())
        .unwrap();
    let saved = state::load::<Snapshot>(&path).unwrap().unwrap();
    assert_eq!(saved.scanned_at, 123);
    assert_ne!(saved.revision, "previous");
    assert!(state::policy(&config).unwrap().shutdown_enabled);
    assert!(
        service
            .dispatch("storage.clean", json!({"revision":"previous"}))
            .is_err()
    );
}
