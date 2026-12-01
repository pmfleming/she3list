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
    assert!(state::policy(&config, state::Access::Locked).shutdown_enabled);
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
    assert!(state::policy(&config, state::Access::Locked).shutdown_enabled);
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(state["policy"]["shutdown_enabled"], true);
}

fn set_aside(directory: &std::path::Path, name: &str) -> Vec<String> {
    std::fs::read_dir(directory)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("{name}.unreadable-")))
        .collect()
}

#[test]
fn unreadable_state_is_set_aside_and_the_daemon_starts_with_shutdown_cleanup_off() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    // Even with an administrator opt-in, a corrupt saved choice means off.
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy {
            shutdown_enabled: true,
            ..Default::default()
        },
    };
    let directory = state::directory(&config);
    std::fs::create_dir_all(&directory).unwrap();
    for (name, contents) in [
        ("snapshot.json", "garbage"),
        ("policy.json", "{"),
        ("history.json", "[1,"),
        ("running.json", "nope"),
        ("resume.json", "{\"path\":"),
    ] {
        std::fs::write(directory.join(name), contents).unwrap();
    }
    let service = Service::new(config.clone()).unwrap();
    let state = service.dispatch("storage.getState", json!({})).unwrap();
    assert!(state["snapshot"].is_null());
    assert_eq!(state["policy"]["shutdown_enabled"], false);
    assert_eq!(state["history"], json!([]));
    assert_eq!(state["interrupted"], json!([]));
    assert!(state["shutdown_preview"].is_null());
    for name in [
        "snapshot.json",
        "policy.json",
        "history.json",
        "running.json",
        "resume.json",
    ] {
        assert_eq!(set_aside(&directory, name).len(), 1, "{name}");
    }
    // The off state replaced the unreadable policy; it does not fall back to
    // the configured opt-in on the next read.
    assert!(!state::policy(&config, state::Access::Locked).shutdown_enabled);
    let again = service.dispatch("storage.getState", json!({})).unwrap();
    assert_eq!(again["policy"]["shutdown_enabled"], false);
}

#[test]
fn saved_policy_tolerates_unknown_fields_but_not_bad_values_and_requests_stay_strict() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        policy: Policy::default(),
    };
    let directory = state::directory(&config);
    std::fs::create_dir_all(&directory).unwrap();
    // Written by a newer version before a rollback.
    let mut newer = serde_json::to_value(Policy {
        shutdown_enabled: true,
        warm_hours: 48,
        ..Default::default()
    })
    .unwrap();
    newer["future_option"] = json!("kept by the newer version");
    std::fs::write(directory.join("policy.json"), newer.to_string()).unwrap();
    let policy = state::policy(&config, state::Access::Locked);
    assert!(policy.shutdown_enabled);
    assert_eq!(policy.warm_hours, 48);
    assert!(set_aside(&directory, "policy.json").is_empty());
    // Values are still validated: an out-of-range policy is set aside, off.
    std::fs::write(
        directory.join("policy.json"),
        r#"{"shutdown_enabled":true,"project_budget_gib":0}"#,
    )
    .unwrap();
    assert!(!state::policy(&config, state::Access::Locked).shutdown_enabled);
    assert_eq!(set_aside(&directory, "policy.json").len(), 1);
    // Requests still reject fields the daemon does not know.
    let service = Service::new(config.clone()).unwrap();
    let mut request = serde_json::to_value(Policy::default()).unwrap();
    request["future_option"] = json!(1);
    assert!(service.dispatch("storage.setPolicy", request).is_err());
    let mut request = serde_json::to_value(Policy::default()).unwrap();
    request["shutdown_enabled"] = json!(true);
    service.dispatch("storage.setPolicy", request).unwrap();
    assert!(state::policy(&config, state::Access::Locked).shutdown_enabled);
}

#[test]
fn timer_and_shutdown_commands_survive_unreadable_state() {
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
    let profile = home.join("Projects/p/target/debug");
    std::fs::create_dir_all(profile.join("deps")).unwrap();
    std::fs::write(profile.join(".cargo-lock"), "").unwrap();
    std::fs::write(profile.join("deps/artifact"), "artifact").unwrap();
    let config_path = home.join("config.json");
    state::save(&config_path, &config).unwrap();
    let directory = state::directory(&config);
    std::fs::create_dir_all(&directory).unwrap();
    let command = |mode: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
            .arg(mode)
            .env("STORAGE_DAEMON_CONFIG", &config_path)
            .output()
            .unwrap()
    };
    // Shutdown with an unreadable policy: off, nothing deleted, no failure.
    std::fs::write(directory.join("policy.json"), "{").unwrap();
    let output = command("shutdown");
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(profile.join("deps/artifact").exists());
    // The timer inventory replaces an unreadable snapshot.
    std::fs::write(directory.join("snapshot.json"), "garbage").unwrap();
    std::fs::write(directory.join("history.json"), "garbage").unwrap();
    let output = command("inventory");
    assert!(output.status.success(), "{output:?}");
    let snapshot: Snapshot = state::load(&directory.join("snapshot.json"))
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.candidates.len(), 1);
    assert_eq!(set_aside(&directory, "snapshot.json").len(), 0);
    // Armed shutdown with a corrupt inventory: set aside, nothing deleted,
    // recorded as an attempt that could not run (history restarted).
    let armed = Policy {
        shutdown_enabled: true,
        ..Default::default()
    };
    state::save(&directory.join("policy.json"), &armed).unwrap();
    std::fs::write(directory.join("snapshot.json"), "garbage").unwrap();
    let output = command("shutdown");
    assert!(!output.status.success());
    assert!(profile.join("deps/artifact").exists());
    assert_eq!(set_aside(&directory, "snapshot.json").len(), 1);
    assert_eq!(set_aside(&directory, "history.json").len(), 1);
    let history: Vec<Run> = state::load(&directory.join("history.json"))
        .unwrap()
        .unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].error.contains("unreadable"), "{:?}", history[0]);
}
