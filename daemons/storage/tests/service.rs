use serde_json::{Value, json};
use std::{fs, path::Path, sync::atomic::AtomicBool};
use storage_daemon::{
    model::{Candidate, Config, GIB, Policy, Run, Snapshot, Trigger, now, plan},
    scan,
    service::Service,
    state,
};
use tempfile::TempDir;

// Spawned commands briefly inherit every open descriptor, including another
// test's operation lock, until exec closes it. Tests that lock or spawn run
// one at a time so a lock is only ever held by its own test.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
type Fixture = (TempDir, std::sync::MutexGuard<'static, ()>);
fn setup(shutdown_enabled: bool) -> (Fixture, Config) {
    let guard = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        agent_scratch: None,
        state_directory: None,
        policy: Policy {
            shutdown_enabled,
            ..Default::default()
        },
    };
    // Only the owner's saved policy arms unattended cleanup.
    if shutdown_enabled {
        state::save_policy(&config, &config.policy).unwrap();
    }
    ((temp, guard), config)
}
fn snapshot_path(config: &Config) -> std::path::PathBuf {
    state::directory(config).join("snapshot.json")
}
fn profile(config: &Config) -> std::path::PathBuf {
    let profile = config.workspace_roots[0].join("p/target/debug");
    fs::create_dir_all(profile.join("deps")).unwrap();
    fs::write(profile.join(".cargo-lock"), "").unwrap();
    fs::write(profile.join("deps/artifact"), "artifact").unwrap();
    profile
}
fn set_aside(directory: &Path, name: &str) -> Vec<String> {
    fs::read_dir(directory)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("{name}.unreadable-")))
        .collect()
}
fn get_state(service: &std::sync::Arc<Service>) -> Value {
    service.dispatch("storage.getState", json!({})).unwrap()
}
fn set_policy(service: &std::sync::Arc<Service>, policy: &Policy) {
    let policy = serde_json::to_value(policy).unwrap();
    service.dispatch("storage.setPolicy", policy).unwrap();
}
fn shutdown_enabled(config: &Config) -> bool {
    state::policy(config, state::Access::Locked).shutdown_enabled
}

#[test]
fn policy_changes_keep_measurements_and_invalidate_only_the_manual_revision() {
    let (_temp, config) = setup(false);
    let original = Snapshot {
        revision: "previous".into(),
        scanned_at: 123,
        complete: true,
        ..Default::default()
    };
    let path = snapshot_path(&config);
    state::save(&path, &original).unwrap();
    let service = Service::new(config.clone()).unwrap();
    let revision = || state::load::<Snapshot>(&path).unwrap().unwrap().revision;
    set_policy(&service, &config.policy);
    assert_eq!(revision(), "previous");
    let mut policy = config.policy.clone();
    policy.shutdown_enabled = true;
    set_policy(&service, &policy);
    let saved = state::load::<Snapshot>(&path).unwrap().unwrap();
    assert_eq!(saved.scanned_at, 123);
    assert_ne!(saved.revision, "previous");
    assert!(shutdown_enabled(&config));
    let clean = |revision: &str| service.dispatch("storage.clean", json!({ "revision": revision }));
    assert!(clean("previous").is_err());
}

#[test]
fn service_starts_during_external_work_and_defers_checkpoint_recovery() {
    let (_temp, config) = setup(false);
    let lock = state::lock(&config).unwrap();
    let checkpoint = state::directory(&config).join("running.json");
    let dead = Run {
        removed: 7,
        ..Default::default()
    };
    state::save(&checkpoint, &dead).unwrap();
    let service = Service::new(config.clone()).unwrap();
    assert!(checkpoint.exists());
    assert_eq!(get_state(&service)["busy"], "external inventory or cleanup");
    assert!(service.dispatch("storage.scan", json!({})).is_err());
    let config_path = config.home.join("config.json");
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
    let idle = get_state(&service);
    assert_eq!(idle["busy"], "");
    assert_eq!(idle["history"][0]["removed"], 7);
    assert_eq!(idle["history"][0]["cancelled"], true);
    assert!(!checkpoint.exists());
}

#[test]
fn state_previews_what_shutdown_would_select_beyond_the_manual_plan() {
    let (_temp, config) = setup(true);
    // In use when measured: kept by the manual plan, retried at shutdown.
    let snapshot = Snapshot {
        revision: "measured".into(),
        scanned_at: 123,
        complete: true,
        candidates: vec![Candidate {
            path: config.home.join("Projects/p/target/debug"),
            project: config.home.join("Projects/p"),
            kind: "cargo".into(),
            bytes: 4096,
            newest: 1,
            activity_blocked: true,
            reason: "Active build or unavailable Cargo lock".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    state::save(&snapshot_path(&config), &snapshot).unwrap();
    let service = Service::new(config.clone()).unwrap();
    let state = get_state(&service);
    assert_eq!(state["snapshot"]["candidates"][0]["eligible"], false);
    assert_eq!(
        state["shutdown_preview"],
        json!({"bytes": 4096, "candidates": 1})
    );
    let mut policy = config.policy.clone();
    policy.shutdown_enabled = false;
    set_policy(&service, &policy);
    assert!(get_state(&service)["shutdown_preview"].is_null());
}

#[test]
fn state_reports_live_free_space_outside_the_cached_snapshot() {
    let (_temp, config) = setup(false);
    let service = Service::new(config.clone()).unwrap();
    let state = get_state(&service);
    assert!(state["snapshot"].is_null());
    let live = &state["live"];
    let disk = rustix::fs::statvfs(&config.home).unwrap();
    let field = |name: &str| live[name].as_u64().unwrap();
    assert_eq!(field("total"), disk.f_blocks * disk.f_frsize);
    // Used counts reserved blocks; available excludes them. Others may
    // write meanwhile, so compare within a margin.
    let near = |a: u64, b: u64| a.abs_diff(b) < GIB;
    let used = (disk.f_blocks - disk.f_bfree) * disk.f_frsize;
    assert!(near(field("used"), used), "{live}");
    assert!(
        near(field("available"), disk.f_bavail * disk.f_frsize),
        "{live}"
    );
    assert!(
        field("used") + field("available") <= field("total"),
        "{live}"
    );
}

#[test]
fn state_shows_the_saved_accounting_and_advice_and_never_walks() {
    use storage_daemon::{
        advise::{Advisory, Detail},
        model::{NOT_MEASURED, Usage},
    };
    let (_temp, mut config) = setup(false);
    let observed = config.home.join("system");
    fs::create_dir_all(&observed).unwrap();
    config.observation_roots = vec![observed.clone()];
    // Nothing measured yet: no advice, not an error.
    let service = Service::new(config.clone()).unwrap();
    assert_eq!(get_state(&service)["advisories"], json!([]));
    let row = |path: &Path, category: &str, bytes: u64, remainder: bool| Usage {
        path: path.into(),
        category: category.into(),
        bytes,
        partial: false,
        unreadable: 0,
        measured_at: 100,
        remainder,
    };
    let advisory = Advisory {
        kind: "nix-gc-roots".into(),
        subject: "workspace".into(),
        count: 637,
        bytes: None,
        details: vec![Detail {
            subject: "/home/u/Projects/p".into(),
            count: 637,
            bytes: None,
        }],
        partial: false,
    };
    let saved = Snapshot {
        revision: "saved".into(),
        scanned_at: 100,
        complete: true,
        filesystem_used: 5 * GIB,
        usage: vec![
            row(Path::new("/"), NOT_MEASURED, 4 * GIB, true),
            row(&observed, "managed elsewhere", GIB, false),
        ],
        advisories: vec![advisory],
        ..Default::default()
    };
    state::save(&snapshot_path(&config), &saved).unwrap();
    // The disk now differs from what was measured.
    fs::write(observed.join("data"), vec![1u8; 1 << 20]).unwrap();
    let service = Service::new(config.clone()).unwrap();
    for _ in 0..2 {
        let state = get_state(&service);
        let snapshot = &state["snapshot"];
        assert_eq!(snapshot["revision"], "saved");
        assert_eq!(snapshot["filesystem_used"], 5 * GIB);
        assert_eq!(
            snapshot["usage"],
            serde_json::to_value(&saved.usage).unwrap()
        );
        assert_eq!(snapshot["usage"][0]["remainder"], true);
        assert!(snapshot.get("advisories").is_none(), "{snapshot}");
        let advisories = serde_json::to_value(&saved.advisories).unwrap();
        assert_eq!(state["advisories"], advisories);
        assert_eq!(state["busy"], "");
    }
    let on_disk: Snapshot = state::load(&snapshot_path(&config)).unwrap().unwrap();
    assert_eq!(on_disk.revision, "saved");
}

#[test]
fn shutdown_cleanup_starts_off_and_the_panel_write_path_enables_it() {
    let (_temp, config) = setup(false);
    let service = Service::new(config.clone()).unwrap();
    let state = get_state(&service);
    assert_eq!(state["policy"]["shutdown_enabled"], false);
    // The panel sends the policy it was given with one field changed.
    let mut policy = state["policy"].clone();
    policy["shutdown_enabled"] = json!(true);
    service.dispatch("storage.setPolicy", policy).unwrap();
    assert!(shutdown_enabled(&config));
    assert_eq!(get_state(&service)["policy"]["shutdown_enabled"], true);
}

#[test]
fn unreadable_state_is_set_aside_and_the_daemon_starts_with_shutdown_cleanup_off() {
    // Even with an administrator opt-in, a corrupt saved choice means off.
    let (_temp, config) = setup(true);
    let directory = state::directory(&config);
    fs::create_dir_all(&directory).unwrap();
    let files = [
        ("snapshot.json", "garbage"),
        ("policy.json", "{"),
        ("history.json", "[1,"),
        ("running.json", "nope"),
        ("resume.json", "{\"path\":"),
    ];
    for (name, contents) in files {
        fs::write(directory.join(name), contents).unwrap();
    }
    let service = Service::new(config.clone()).unwrap();
    let state = get_state(&service);
    assert!(state["snapshot"].is_null());
    assert_eq!(state["policy"]["shutdown_enabled"], false);
    assert_eq!(state["history"], json!([]));
    assert_eq!(state["interrupted"], json!([]));
    assert!(state["shutdown_preview"].is_null());
    for (name, _) in files {
        assert_eq!(set_aside(&directory, name).len(), 1, "{name}");
    }
    // The off state replaced the unreadable policy; it does not fall back to
    // the configured opt-in on the next read.
    assert!(!shutdown_enabled(&config));
    assert_eq!(get_state(&service)["policy"]["shutdown_enabled"], false);
}

#[test]
fn saved_policy_tolerates_unknown_fields_but_not_bad_values_and_requests_stay_strict() {
    let (_temp, config) = setup(false);
    let directory = state::directory(&config);
    fs::create_dir_all(&directory).unwrap();
    // Written by a newer version before a rollback.
    let mut newer = serde_json::to_value(Policy {
        shutdown_enabled: true,
        warm_hours: 48,
        ..Default::default()
    })
    .unwrap();
    newer["future_option"] = json!("kept by the newer version");
    fs::write(directory.join("policy.json"), newer.to_string()).unwrap();
    let policy = state::policy(&config, state::Access::Locked);
    assert!(policy.shutdown_enabled);
    assert_eq!(policy.warm_hours, 48);
    assert!(set_aside(&directory, "policy.json").is_empty());
    // Values are still validated: an out-of-range policy is set aside, off.
    fs::write(
        directory.join("policy.json"),
        r#"{"shutdown_enabled":true,"project_budget_gib":0}"#,
    )
    .unwrap();
    assert!(!shutdown_enabled(&config));
    assert_eq!(set_aside(&directory, "policy.json").len(), 1);
    // Requests still reject fields the daemon does not know, and bad values.
    let service = Service::new(config.clone()).unwrap();
    let request = |field: &str, value: Value| {
        let mut request = serde_json::to_value(Policy::default()).unwrap();
        request[field] = value;
        service.dispatch("storage.setPolicy", request)
    };
    assert!(request("future_option", json!(1)).is_err());
    assert!(request("warm_hours", json!(0)).is_err());
    request("shutdown_enabled", json!(true)).unwrap();
    assert!(shutdown_enabled(&config));
}

#[test]
fn a_missing_corrupt_invalid_or_rolled_back_policy_leaves_every_opt_in_off() {
    let (_temp, mut config) = setup(false);
    // An administrator opt-in in the configuration permits nothing.
    config.policy.shutdown_enabled = true;
    config.policy.auto_enabled = true;
    config.policy.units_enabled = true;
    let directory = state::directory(&config);
    fs::create_dir_all(&directory).unwrap();
    let opt_ins = |config: &Config| {
        let policy = state::policy(config, state::Access::Locked);
        (
            policy.shutdown_enabled,
            policy.auto_enabled,
            policy.units_enabled,
        )
    };
    let off = (false, false, false);
    assert_eq!(opt_ins(&config), off);
    let armed = Policy {
        shutdown_enabled: true,
        auto_enabled: true,
        units_enabled: true,
        min_free_gib: 20,
        target_free_gib: 40,
        ..Default::default()
    };
    let written = |policy: &Value| {
        fs::write(directory.join("policy.json"), policy.to_string()).unwrap();
    };
    let armed_json = serde_json::to_value(&armed).unwrap();
    for (case, policy) in [
        ("corrupt", json!("{")),
        (
            "target below floor",
            json!({"auto_enabled": true, "min_free_gib": 50, "target_free_gib": 40}),
        ),
        ("no floor", json!({"auto_enabled": true, "min_free_gib": 0})),
        (
            "unit retention under two days",
            json!({"units_enabled": true, "unit_retention_days": 1}),
        ),
    ] {
        written(&armed_json);
        assert_eq!(opt_ins(&config), (true, true, true), "{case}");
        if case == "corrupt" {
            fs::write(directory.join("policy.json"), "{").unwrap();
        } else {
            written(&policy);
        }
        assert_eq!(opt_ins(&config), off, "{case}");
        // The off state replaced it: the next read cannot fall back either.
        assert_eq!(opt_ins(&config), off, "{case}");
    }
    assert_eq!(set_aside(&directory, "policy.json").len(), 4);
    // Saved by a version that predates automatic cleanup (a rollback, then
    // the owner saved again): the field is absent, so it is off.
    let mut older = armed_json.clone();
    for field in [
        "auto_enabled",
        "min_free_gib",
        "target_free_gib",
        "units_enabled",
        "unit_retention_days",
    ] {
        older.as_object_mut().unwrap().remove(field);
    }
    written(&older);
    let policy = state::policy(&config, state::Access::Locked);
    assert!(policy.shutdown_enabled && !policy.auto_enabled && !policy.units_enabled);
    assert_eq!((policy.min_free_gib, policy.target_free_gib), (100, 150));
    assert_eq!(policy.unit_retention_days, 7);
    // The daemon itself starts with both off when nothing usable is saved.
    fs::remove_file(directory.join("policy.json")).unwrap();
    let service = Service::new(config.clone()).unwrap();
    let state = get_state(&service);
    assert_eq!(state["policy"]["shutdown_enabled"], false);
    assert_eq!(state["policy"]["auto_enabled"], false);
    assert_eq!(state["policy"]["units_enabled"], false);
    assert!(state["shutdown_preview"].is_null());
}

#[test]
fn requests_reject_unknown_methods_and_parameters() {
    let (_temp, config) = setup(false);
    let service = Service::new(config).unwrap();
    for (method, params) in [
        ("storage.delete", json!({})),
        ("storage.getState", json!({"verbose": true})),
        ("storage.cancel", json!({"now": true})),
        ("storage.scan", json!({"path": "/"})),
        ("storage.clean", json!({})),
        ("storage.clean", json!({"revision": "r", "owner": "/"})),
    ] {
        assert!(service.dispatch(method, params).is_err(), "{method}");
    }
    let cancel = service.dispatch("storage.cancel", json!({})).unwrap();
    assert_eq!(cancel["cancelling"], false);
}

#[tokio::test]
async fn a_cleanup_request_is_checked_against_the_persisted_preview_and_its_owners() {
    let (_temp, config) = setup(false);
    let profile = profile(&config);
    let project = config.workspace_roots[0].clone();
    let shown = scan::scan(&config, &config.policy, &AtomicBool::new(false)).unwrap();
    assert_eq!(shown.candidates[0].project, project);
    state::save(&snapshot_path(&config), &shown).unwrap();
    let service = Service::new(config.clone()).unwrap();
    assert_eq!(get_state(&service)["snapshot"]["revision"], shown.revision);
    let clean = |params: Value| service.dispatch("storage.clean", params);
    let refusal = |params: Value| format!("{:#}", clean(params).unwrap_err());
    // Owners, when given, are a non-empty list of candidate owners.
    let reviewed = shown.revision.as_str();
    assert_eq!(
        refusal(json!({"revision": reviewed, "owners": []})),
        "No owners named"
    );
    let stranger = config.home.join("elsewhere");
    assert_eq!(
        refusal(json!({"revision": reviewed, "owners": [project, stranger]})),
        format!("Unknown owner {}", stranger.display())
    );
    // An external inventory replaces the preview between two polls: the
    // revision the view still shows is refused under the lock.
    let mut external = shown.clone();
    external.revision = "external".into();
    state::save(&snapshot_path(&config), &external).unwrap();
    assert_eq!(
        refusal(json!({"revision": reviewed, "owners": [project]})),
        "Preview changed; scan and review again"
    );
    assert_eq!(get_state(&service)["busy"], "");
    assert!(profile.join("deps/artifact").exists());
    // The persisted one, for one owner, is accepted.
    let accepted = clean(json!({"revision": "external", "owners": [project]}));
    assert_eq!(accepted.unwrap(), json!({"accepted": true}));
    let state = settled(&service).await;
    assert_eq!(state["error"], "", "{state}");
    assert_eq!(state["history"][0]["trigger"], "manual");
}

// Poll as the panel does until the accepted operation has published.
async fn settled(service: &std::sync::Arc<Service>) -> Value {
    let mut state = get_state(service);
    for _ in 0..1000 {
        if state["busy"] == "" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        state = get_state(service);
    }
    assert_eq!(state["busy"], "", "operation did not finish");
    state
}

#[tokio::test]
async fn accepted_operations_run_in_the_background_and_publish_their_outcome() {
    let (_temp, config) = setup(false);
    let profile = profile(&config);
    // A reviewed preview in which the profile has aged out. The fixture was
    // just written, so its fresh last use refuses it: the service cleans at
    // the real time, and a fixture's ctime cannot be made old.
    let mut preview = scan::scan(&config, &config.policy, &AtomicBool::new(false)).unwrap();
    preview.candidates[0].newest = 1;
    plan(
        &mut preview,
        &config.policy,
        now(),
        Trigger::Manual,
        u64::MAX,
    );
    assert!(preview.candidates[0].eligible);
    state::save(&snapshot_path(&config), &preview).unwrap();
    let service = Service::new(config.clone()).unwrap();
    let accepted = service.dispatch("storage.clean", json!({"revision": preview.revision}));
    assert_eq!(accepted.unwrap(), json!({"accepted": true}));
    let state = settled(&service).await;
    assert_eq!(state["error"], "", "{state}");
    let run = &state["history"][0];
    assert_eq!((&run["removed"], &run["skipped"]), (&json!(0), &json!(1)));
    assert!(
        run["details"][0]
            .as_str()
            .unwrap()
            .ends_with("Used since scan")
    );
    assert_eq!(run["trigger"], "manual");
    assert!(profile.join("deps/artifact").exists());
    // The follow-up inventory replaced the reviewed preview.
    let refreshed = state["snapshot"]["revision"].as_str().unwrap();
    assert_ne!(refreshed, preview.revision);
    let saved = state::load::<Snapshot>(&snapshot_path(&config)).unwrap();
    assert_eq!(saved.unwrap().revision, refreshed);
    // A scan alone deletes nothing and records no run.
    assert!(service.dispatch("storage.scan", json!({})).is_ok());
    let state = settled(&service).await;
    assert_eq!(state["history"].as_array().unwrap().len(), 1);
    assert_eq!(state["snapshot"]["complete"], true);
}

#[test]
fn tend_command_is_silent_unless_opted_in_and_yields_to_running_work() {
    let (_temp, config) = setup(false);
    let profile = profile(&config);
    let config_path = config.home.join("config.json");
    state::save(&config_path, &config).unwrap();
    let tend = || {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
            .arg("tend")
            .env("STORAGE_DAEMON_CONFIG", &config_path)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    };
    // Off: nothing to do, and no lock taken.
    assert!(tend().is_empty());
    assert!(!state::directory(&config).join("operation.lock").exists());
    let armed = Policy {
        auto_enabled: true,
        ..Default::default()
    };
    state::save_policy(&config, &armed).unwrap();
    // Due (housekeeping never ran), but another operation is running.
    let lock = state::lock(&config).unwrap();
    assert!(tend().is_empty());
    drop(lock);
    assert!(!snapshot_path(&config).exists());
    // Free of it, it runs: housekeeping, or pressure on a fuller disk. The
    // fixture was just written, so its warm protection keeps it.
    let run: Run = serde_json::from_slice(&tend()).unwrap();
    assert!(matches!(run.trigger.as_str(), "housekeeping" | "pressure"));
    assert_eq!(run.removed, 0);
    assert!(profile.join("deps/artifact").exists());
    assert!(snapshot_path(&config).exists());
    let history: Vec<Run> = state::load(&state::directory(&config).join("history.json"))
        .unwrap()
        .unwrap();
    assert_eq!(history[0].id, run.id);
}

#[test]
fn timer_and_shutdown_commands_survive_unreadable_state() {
    let (_temp, config) = setup(true);
    let profile = profile(&config);
    let config_path = config.home.join("config.json");
    state::save(&config_path, &config).unwrap();
    let directory = state::directory(&config);
    fs::create_dir_all(&directory).unwrap();
    let command = |mode: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
            .arg(mode)
            .env("STORAGE_DAEMON_CONFIG", &config_path)
            .output()
            .unwrap()
    };
    // Shutdown with an unreadable policy: off, nothing deleted, no failure.
    fs::write(directory.join("policy.json"), "{").unwrap();
    let output = command("shutdown");
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(profile.join("deps/artifact").exists());
    // The timer inventory replaces an unreadable snapshot.
    fs::write(directory.join("snapshot.json"), "garbage").unwrap();
    fs::write(directory.join("history.json"), "garbage").unwrap();
    let output = command("inventory");
    assert!(output.status.success(), "{output:?}");
    let snapshot: Snapshot = state::load(&snapshot_path(&config)).unwrap().unwrap();
    assert_eq!(snapshot.candidates.len(), 1);
    assert_eq!(set_aside(&directory, "snapshot.json").len(), 0);
    // The manual scan prints an inventory and an unknown command fails.
    let output = command("scan");
    assert!(output.status.success(), "{output:?}");
    let printed: Snapshot = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed.candidates.len(), 1);
    assert!(!command("purge").status.success());
    // Armed shutdown with a corrupt inventory: set aside, nothing deleted,
    // recorded as an attempt that could not run (history restarted).
    let armed = Policy {
        shutdown_enabled: true,
        ..Default::default()
    };
    state::save(&directory.join("policy.json"), &armed).unwrap();
    fs::write(directory.join("snapshot.json"), "garbage").unwrap();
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
