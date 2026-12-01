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

#[test]
fn service_starts_during_external_work_and_defers_checkpoint_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy::default(),
    };
    let lock = state::lock(&config).unwrap();
    let checkpoint = state::directory(&config).join("running.json");
    state::save(
        &checkpoint,
        &Run {
            removed: 7,
            ..Default::default()
        },
    )
    .unwrap();
    let service = Service::new(config.clone()).unwrap();
    assert!(checkpoint.exists());
    let busy = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(busy["busy"], "external inventory or cleanup");
    assert!(service.dispatch("storage.scan", json!({})).is_err());
    let config_path = home.join("config.json");
    state::save(&config_path, &config).unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
        .arg("inventory")
        .env("STORAGE_DAEMON_CONFIG", config_path)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "Scheduled inventory should yield to existing work"
    );
    drop(lock);
    let idle = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(idle["busy"], "");
    assert_eq!(idle["history"][0]["removed"], 7);
    assert_eq!(idle["history"][0]["cancelled"], true);
    assert!(!checkpoint.exists());
}

#[test]
fn state_previews_what_shutdown_would_select_beyond_the_manual_plan() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy {
            shutdown_enabled: true,
            ..Default::default()
        },
    };
    // In use when measured: kept by the manual plan, retried at shutdown.
    let snapshot = Snapshot {
        revision: "measured".into(),
        scanned_at: 123,
        complete: true,
        candidates: vec![Candidate {
            path: home.join("Projects/p/target/debug"),
            project: home.join("Projects/p"),
            kind: "cargo".into(),
            bytes: 4096,
            newest: 1,
            fingerprint: 0,
            eligible: false,
            protected: false,
            activity_blocked: true,
            reason: "Active build or unavailable Cargo lock".into(),
        }],
        ..Default::default()
    };
    state::save(&state::directory(&config).join("snapshot.json"), &snapshot).unwrap();
    let service = Service::new(config.clone()).unwrap();
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(state["snapshot"]["candidates"][0]["eligible"], false);
    assert_eq!(state["shutdown_preview"]["bytes"], 4096);
    assert_eq!(state["shutdown_preview"]["candidates"], 1);
    let mut policy = config.policy.clone();
    policy.shutdown_enabled = false;
    service
        .dispatch("storage.setPolicy", serde_json::to_value(&policy).unwrap())
        .unwrap();
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert!(state["shutdown_preview"].is_null());
}

#[test]
fn shutdown_cleanup_starts_off_and_the_panel_write_path_enables_it() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy::default(),
    };
    let service = Service::new(config.clone()).unwrap();
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(state["policy"]["shutdown_enabled"], false);
    // The panel sends the policy it was given with one field changed.
    let mut policy = state["policy"].clone();
    policy["shutdown_enabled"] = json!(true);
    service.dispatch("storage.setPolicy", policy).unwrap();
    assert!(state::policy(&config).unwrap().shutdown_enabled);
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(state["policy"]["shutdown_enabled"], true);
}
