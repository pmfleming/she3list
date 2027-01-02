use super::*;
use crate::activity::refusal::refused;
use serde_json::{Value, json};
use shelllist_daemon_core::socket::{Refused, Unknown};
use std::os::unix::fs::PermissionsExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn journal(service: &Service) -> tokio::sync::MappedMutexGuard<'_, Journal> {
    tokio::sync::MutexGuard::map(service.loaded.lock().await, |loaded| {
        &mut loaded.as_mut().expect("loaded workspace journal").journal
    })
}

async fn project(service: &Service) {
    service
        .project(&mut crate::model::WorkspaceState::default())
        .await;
}

// Housekeeping may forget only this owner's stale references. Safety assertions
// below continue to reject every window/workspace mutation.
fn reference_cleanup(request: &str) -> bool {
    request == format!("eval {}", compositor::release_prefix(PIN_PREFIX).unwrap())
}

const WAYS: [fn(Which) -> Step; 2] = [Step::Focus, Step::Move];

fn command(step: Step) -> Command {
    Command {
        step,
        monitor: None,
        request_id: None,
    }
}

/// The same with a name.
fn named(step: Step, key: &str) -> Command {
    Command {
        request_id: Some(key.into()),
        ..command(step)
    }
}

/// Where it led to.
async fn went(service: &Arc<Service>, step: Step) -> i64 {
    match service.command(command(step)).await.unwrap() {
        Done::Focused { workspace_id } | Done::Moved { workspace_id } => workspace_id,
        other => panic!("{other:?}"),
    }
}

/// What a caller gets for it.
fn why<T: std::fmt::Debug>(result: Result<T>) -> Refused<NotDone> {
    refused(result.unwrap_err())
}

fn said<T: std::fmt::Debug>(result: Result<T>) -> NotDone {
    match why(result) {
        Refused::Said(why) => why,
        other => panic!("{other:?}"),
    }
}

fn close(key: &str, workspace_id: i64) -> wire::Close {
    wire::Close {
        request_id: key.into(),
        context: Context {
            session: "test".into(),
            monitor: "DP-1".into(),
            workspace_id,
        },
    }
}

fn lookup(key: &str) -> wire::Lookup {
    wire::Lookup {
        session: "test".into(),
        request_id: key.into(),
    }
}

async fn reservation(service: &Service, key: &str) -> Reservation {
    match service.operation(&lookup(key)).await.unwrap() {
        Recorded::Reservation(it) => *it,
        other => panic!("{other:?}"),
    }
}

fn placement(lease: &Lease, pid: u32, follow: bool) -> Placement {
    Placement {
        lease: lease.clone(),
        window: wire::WindowIdentity {
            address: "0x123".into(),
            pid,
            workspace_id: 1,
        },
        follow,
    }
}

#[tokio::test]
async fn reads_skip_capabilities_and_pin_cleanup_retries_before_admission() {
    let fixture = Fixture::new().await;
    fixture.state.lock().await["reject_cleanup"] = true.into();
    fixture.service.context(Some("DP-1")).await.unwrap();
    // A missing operation is a domain error, not a capability error.
    let absent = fixture.service.operation(&lookup("absent")).await;
    assert_eq!(said(absent), NotDone::NoRequest);
    let mut state = crate::model::WorkspaceState {
        available: true,
        ..Default::default()
    };
    fixture.service.project(&mut state).await;
    assert!(state.strip.error.is_none());
    assert_ne!(fixture.state.lock().await["capabilities_requested"], true);
    assert!(
        fixture
            .requests
            .lock()
            .await
            .iter()
            .all(|r| r.starts_with("[[BATCH]]j/"))
    );

    let request = close("close", 1);
    let unclean = fixture.service.close(request.clone()).await;
    assert_eq!(said(unclean), NotDone::NoCompositor);
    assert!(
        !fixture
            .service
            .loaded
            .lock()
            .await
            .as_ref()
            .unwrap()
            .pins_cleaned
    );
    assert!(
        !fixture
            .requests
            .lock()
            .await
            .iter()
            .any(|r| r.starts_with("[[BATCH]]eval "))
    );
    fixture.state.lock().await["reject_cleanup"] = false.into();
    fixture.service.close(request).await.unwrap();
    assert!(
        fixture
            .service
            .loaded
            .lock()
            .await
            .as_ref()
            .unwrap()
            .pins_cleaned
    );
    let requests = fixture.requests.lock().await;
    let pin = requests
        .iter()
        .position(|r| r.starts_with("[[BATCH]]eval "))
        .unwrap();
    let cleanups: Vec<_> = requests
        .iter()
        .enumerate()
        .filter(|(_, r)| reference_cleanup(r))
        .collect();
    assert_eq!(cleanups.len(), 2);
    assert!(cleanups.iter().all(|(i, _)| *i < pin));
}

#[tokio::test]
async fn new_owner_cleans_once_before_first_handoff_pin() {
    let fixture = Fixture::new().await;
    fixture.tracked_launch().await;
    {
        let mut guard = fixture.service.loaded.lock().await;
        fixture
            .service
            .prepare_pins(guard.as_mut().unwrap())
            .await
            .unwrap();
    }
    assert_eq!(
        fixture
            .requests
            .lock()
            .await
            .iter()
            .filter(|r| reference_cleanup(r))
            .count(),
        1
    );
    let restarted = Fixture::service(fixture.root.path());
    restarted.context(Some("DP-1")).await.unwrap();
    assert_eq!(
        fixture
            .requests
            .lock()
            .await
            .iter()
            .filter(|r| reference_cleanup(r))
            .count(),
        1
    );
    {
        let mut guard = restarted.loaded.lock().await;
        restarted
            .prepare_pins(guard.as_mut().unwrap())
            .await
            .unwrap();
    }
    assert_eq!(
        fixture
            .requests
            .lock()
            .await
            .iter()
            .filter(|r| reference_cleanup(r))
            .count(),
        2
    );
}

#[tokio::test]
async fn bar_positions_resolve_gaps_retained_entries_and_monitor_ownership() -> Result<()> {
    let fixture = Fixture::new().await;
    fixture
        .apply_focus
        .store(true, std::sync::atomic::Ordering::Relaxed);
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"id":6,"monitor":"DP-1","windows":1}),
            json!({"id":7,"monitor":"other","windows":1}),
            json!({"id":10,"monitor":"DP-1","windows":1}),
            json!({"id":20,"monitor":"other","windows":1}),
        ]);
    for way in WAYS {
        assert_eq!(went(&fixture.service, way(Which::Position(7))).await, 10);
    }
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend([30, 40, 50].map(|id| json!({"id":id,"monitor":"DP-1","windows":1})));
    for way in WAYS {
        assert_eq!(went(&fixture.service, way(Which::Position(10))).await, 50);
    }
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .retain(|w| w["id"].as_i64().unwrap() < 30);
    // A closed/removed earlier entry shifts later shortcuts without renumbering IDs.
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .retain(|w| w["id"] != 6);
    let sixth = Step::Focus(Which::Position(6));
    assert_eq!(went(&fixture.service, sixth).await, 10);
    let id = fixture.manual("positional-manual").await.lease.workspace_id;
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .retain(|w| w["id"] != id);
    for way in WAYS {
        assert_eq!(went(&fixture.service, way(Which::Position(7))).await, id);
    }
    // The bar always shows standard categories, but selection must not pull one
    // away from another monitor. A stale retained entry also follows live ownership.
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"id":2,"monitor":"other","windows":1}),
            json!({"id":id,"monitor":"other","windows":0}),
        ]);
    let high = journal(&fixture.service).await.high;
    for way in WAYS {
        for position in [0, 2, 7, 8, u32::MAX] {
            fixture.requests.lock().await.clear();
            let step = way(Which::Position(position));
            let refused = why(fixture.service.command(command(step)).await);
            if position == 0 {
                assert!(matches!(refused, Refused::Invalid { .. }), "{refused:?}");
            } else {
                assert_eq!(refused, Refused::Said(NotDone::NoWorkspace), "{position}");
            }
            assert!(
                !fixture
                    .requests
                    .lock()
                    .await
                    .iter()
                    .any(|s| s.starts_with("eval ") && !reference_cleanup(s))
            );
        }
    }
    // Cycling skips foreign standards and stale retained entries, in both directions.
    for (step, current, expected) in [
        (Step::Next, 1, 3),
        (Step::Previous, 3, 1),
        (Step::Next, 10, 1),
    ] {
        fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"] = current.into();
        assert_eq!(went(&fixture.service, step).await, expected);
    }
    assert_eq!(journal(&fixture.service).await.high, high);
    Ok(())
}

#[tokio::test]
async fn numeric_commands_reject_absent_foreign_and_invalid_destinations_without_effects() {
    let fixture = Fixture::new().await;
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":7,"monitor":"other","windows":1}));
    for way in WAYS {
        for id in [0, -1, 6, 7, i64::MAX] {
            fixture.requests.lock().await.clear();
            let refused = why(fixture.service.command(command(way(Which::Id(id)))).await);
            if matches!(id, 6 | 7) {
                assert_eq!(refused, Refused::Said(NotDone::NoWorkspace), "{id}");
            } else {
                assert!(matches!(refused, Refused::Invalid { .. }), "{refused:?}");
            }
            assert!(
                !fixture
                    .requests
                    .lock()
                    .await
                    .iter()
                    .any(|s| s.starts_with("eval ") && !reference_cleanup(s))
            );
        }
    }
    assert!(journal(&fixture.service).await.entries.is_empty());
}

#[tokio::test]
async fn numeric_commands_allow_standard_existing_and_retained_destinations() {
    let fixture = Fixture::new().await;
    fixture
        .apply_focus
        .store(true, std::sync::atomic::Ordering::Relaxed);
    went(&fixture.service, Step::Focus(Which::Id(5))).await;
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":8,"monitor":"DP-1","windows":1}));
    went(&fixture.service, Step::Focus(Which::Id(8))).await;
    let id = fixture.manual("manual-numeric").await.lease.workspace_id;
    fixture.state.lock().await["workspaces"]
        .as_array_mut()
        .unwrap()
        .retain(|w| w["id"] != id);
    fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"] = 1.into();
    for way in WAYS {
        went(&fixture.service, way(Which::Id(id))).await;
    }
    let calls = fixture.requests.lock().await;
    assert!(
        calls
            .iter()
            .any(|c| c.contains("assert(target,'destination disappeared')"))
    );
    assert!(
        calls
            .iter()
            .any(|c| c.contains("follow=true") && c.contains("focused window changed"))
    );
}

struct Fixture {
    root: tempfile::TempDir,
    service: Arc<Service>,
    state: Arc<Mutex<Value>>,
    requests: Arc<Mutex<Vec<String>>>,
    apply_focus: Arc<std::sync::atomic::AtomicBool>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("hypr/test");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = tokio::net::UnixListener::bind(directory.join(".socket.sock")).unwrap();
        let state = Arc::new(Mutex::new(json!({
            "monitors":[{"id":0,"name":"DP-1", "focused":true,"activeWorkspace":{"id":1}}],
            "workspaces":[{"id":1,"monitor":"DP-1","windows":0}], "windows":[]
        })));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let apply_focus = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let focus_effects = apply_focus.clone();
        let shared = state.clone();
        let calls = requests.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut command = String::new();
                stream.read_to_string(&mut command).await.unwrap();
                let preflight = match command.as_str() {
                    "j/status" => Some(r#"{"configProvider":"lua"}"#),
                    "j/version" => Some(r#"{"version":"0.57.1"}"#),
                    _ if command.starts_with("eval assert(type(") => Some("ok"),
                    _ => None,
                };
                if let Some(reply) = preflight {
                    shared.lock().await["capabilities_requested"] = true.into();
                    let _ = stream.write_all(reply.as_bytes()).await;
                    continue;
                }
                calls.lock().await.push(command.clone());
                if focus_effects.load(std::sync::atomic::Ordering::Relaxed)
                    && command.starts_with("eval ")
                    && let Some((_, destination)) = command.split_once("hl.dsp.focus({workspace=")
                {
                    let id: i64 = destination.split('}').next().unwrap().parse().unwrap();
                    let mut state = shared.lock().await;
                    state["monitors"][0]["activeWorkspace"]["id"] = id.into();
                    if !state["workspaces"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|w| w["id"] == id)
                    {
                        state["workspaces"].as_array_mut().unwrap().push(json!({
                            "id":id,"monitor":"DP-1","windows":0
                        }));
                    }
                }
                if focus_effects.load(std::sync::atomic::Ordering::Relaxed)
                    && let Some((_, movement)) =
                        command.split_once("hl.dsp.window.move({window=w,workspace=")
                {
                    let id: i64 = movement.split(',').next().unwrap().parse().unwrap();
                    let address = command
                        .rsplit_once("hl.get_window('address:")
                        .map(|(_, tail)| tail.split('\'').next().unwrap());
                    let mut state = shared.lock().await;
                    for window in state["windows"].as_array_mut().unwrap() {
                        if address.is_some_and(|address| window["address"] == address) {
                            window["workspace"]["id"] = id.into();
                        }
                    }
                    state["pinned_status"] = "present".into();
                }
                let reply = if reference_cleanup(&command)
                    && shared.lock().await["reject_cleanup"] == true
                {
                    "cleanup rejected".into()
                } else if command.contains("shelllist-handoff-gone") {
                    match shared.lock().await["pinned_status"]
                        .as_str()
                        .unwrap_or("present")
                    {
                        "present" => "ok".into(),
                        status => format!("error: shelllist-handoff-{status}"),
                    }
                } else if command.starts_with("[[BATCH]]") {
                    let state = shared.lock().await;
                    format!(
                        "{}{}\n\n{}\n\n{}",
                        if command.starts_with("[[BATCH]]eval ") {
                            "ok\n\n"
                        } else {
                            ""
                        },
                        state["monitors"],
                        state["workspaces"],
                        state["windows"]
                    )
                } else {
                    "ok".into()
                };
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        let service = Self::service(root.path());
        Self {
            root,
            service,
            state,
            requests,
            apply_focus,
            server,
        }
    }
    fn service(root: &std::path::Path) -> Arc<Service> {
        Arc::new(Service {
            client: Client::new(root.into(), Some("test".into())),
            journal_root: Some(root.into()),
            ..Service::default()
        })
    }
    fn request(key: &str) -> Create {
        Create {
            request_id: key.into(),
            context: Context {
                session: "test".into(),
                monitor: "DP-1".into(),
                workspace_id: 1,
            },
            purpose: Purpose::Launch,
            workspace_id: None,
            origin: "Code".into(),
            icon: "code".into(),
        }
    }
    async fn assert_read_only_requests(&self) {
        let requests = self.requests.lock().await;
        assert!(
            requests
                .iter()
                .all(|r| r.starts_with("[[BATCH]]") || reference_cleanup(r)),
            "{requests:?}"
        );
    }
    async fn create(&self, key: &str) -> Reservation {
        self.service.create(Self::request(key)).await.unwrap()
    }
    async fn manual(&self, key: &str) -> Reservation {
        self.apply_focus
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let made = self.service.command(named(Step::Create, key)).await;
        match made.unwrap() {
            Done::Created(it) => *it,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn empty_icon_state_survives_restart_and_cues_use_bounded_first_mapped_identity() -> Result<()>
{
    let fixture = Fixture::new().await;
    fixture.manual("icon-manual").await;
    {
        let mut slot = fixture.service.loaded.lock().await;
        let loaded = slot.as_mut().context("initialized workspace")?;
        let entry = loaded.journal.entries.get_mut(&6).context("manual entry")?;
        entry.icon = "previous-app".into();
        entry.origin = "Previous".into();
        entry.cue_assigned = true;
        entry.cue_empty = false;
        entry.occupied = true;
        loaded.save().await?;
    }
    project(&fixture.service).await;
    let path = fixture.root.path().join("bar-daemon/workspaces-test.json");
    assert!(Journal::load(&path, "test")?.entries[&6].cue_empty);
    let restarted = Fixture::service(fixture.root.path());
    let maximum = "x".repeat(256);
    let oversized = "x".repeat(257);
    for (class, initial, origin) in [
        (
            "unmatched-workspace-test-app",
            "",
            "unmatched-workspace-test-app",
        ),
        ("", "workspace-test-initial", "workspace-test-initial"),
        ("", "", "Workspace"),
        (&maximum, "", &maximum),
        (&oversized, "", "Workspace"),
        ("bad\nclass", "", "Workspace"),
    ] {
        // Unmapped windows and larger addresses must not choose the cue.
        fixture.state.lock().await["windows"] = json!([
            {"address":"0x456","pid":42,"mapped":true,"workspace":{"id":6},"class":"Other"},
            {"address":"0x123","pid":42,"mapped":true,"workspace":{"id":6},"class":class,"initialClass":initial},
            {"address":"0x001","pid":42,"mapped":false,"workspace":{"id":6},"class":"Unmapped"}
        ]);
        for _ in 0..2 {
            project(&restarted).await;
            let journal = Journal::load(&path, "test")?;
            let entry = &journal.entries[&6];
            assert_eq!(entry.icon, "workspace");
            assert_eq!(entry.origin, origin);
            assert!(!entry.cue_empty && entry.cue_assigned && entry.occupied);
            fixture.state.lock().await["windows"][1]["class"] = "Changed while occupied".into();
        }
        fixture.state.lock().await["windows"] = json!([]);
        project(&restarted).await;
    }
    Ok(())
}

#[tokio::test]
async fn manual_workspace_survives_switching_away_becoming_empty_and_restart_until_explicit_close()
{
    let fixture = Fixture::new().await;
    let created = fixture.manual("manual").await;
    assert_eq!(created.status, ReservationStatus::Focused);
    assert_eq!(created.lease.workspace_id, 6);
    let mut projection = crate::model::WorkspaceState {
        available: true,
        monitors: vec![crate::model::MonitorState {
            id: 1,
            name: "DP-1".into(),
            focused: true,
            active_workspace_id: Some(1),
            active_workspace_address: None,
        }],
        ..Default::default()
    };
    {
        let mut state = fixture.state.lock().await;
        state["monitors"][0]["activeWorkspace"]["id"] = 1.into();
        // Hyprland reclaims the empty inactive workspace; the logical ID stays.
        state["workspaces"] = json!([{"id":1,"monitor":"DP-1","windows":0}]);
    }
    fixture.service.project(&mut projection).await;
    let restored = Fixture::service(fixture.root.path());
    restored.project(&mut projection).await;
    assert!(
        projection.strip.monitors["DP-1"]
            .iter()
            .any(|item| item.id == 6)
    );
    {
        let journal = journal(&restored).await;
        let entry = &journal.entries[&6];
        assert!(entry.keep_until_closed);
        assert_eq!(entry.generation, created.lease.generation);
    }
    // Retained destinations can still receive a new launch reservation.
    let mut request = Fixture::request("into-manual");
    request.workspace_id = Some(6);
    let reserved = restored.create(request).await.unwrap();
    {
        let mut state = fixture.state.lock().await;
        state["workspaces"] = json!([{"id":6,"monitor":"DP-1","windows":1}]);
        state["windows"] = json!([{"address":"0x123","pid":42,"workspace":{"id":6},"mapped":true}]);
        state["monitors"][0]["activeWorkspace"]["id"] = 6.into();
    }
    restored.project(&mut projection).await;
    restored.release(reserved.lease).await.unwrap();
    fixture.state.lock().await["windows"] = json!([]);
    restored.project(&mut projection).await;
    assert!(journal(&restored).await.entries[&6].occupied);
    assert_eq!(
        fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"],
        6
    );
    let closing = named(Step::Close, "close-manual");
    restored.command(closing).await.unwrap();
    for _ in 0..50 {
        if journal(&restored).await.closes["close-manual"].status == CloseStatus::Closed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    restored.project(&mut projection).await;
    assert!(!journal(&restored).await.entries.contains_key(&6));
    assert_ne!(
        fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"],
        6
    );
    // Durable close admission must not be migrated back into a kept workspace.
    let restarted = Fixture::service(fixture.root.path());
    restarted.project(&mut projection).await;
    assert!(!journal(&restarted).await.entries.contains_key(&6));
}

#[tokio::test]
async fn pending_empty_close_cannot_readopt_a_manual_workspace() {
    let fixture = Fixture::new().await;
    fixture.manual("manual-close-race").await;
    {
        let mut guard = fixture.service.loaded.lock().await;
        let loaded = guard.as_mut().unwrap();
        let entry = loaded.journal.entries.get_mut(&6).unwrap();
        entry.keep_until_closed = false;
        entry.landing_pad = false;
        loaded.journal.closes.insert(
            "pending-close".into(),
            CloseRecord {
                request: close("pending-close", 6),
                targets: vec![],
                status: CloseStatus::Waiting,
                error: None,
            },
        );
        loaded.save().await.unwrap();
    }
    let mut projection = crate::model::WorkspaceState::default();
    fixture.service.project(&mut projection).await;
    assert!(!journal(&fixture.service).await.entries[&6].landing_pad);
    // Restart fences the observer but must still complete empty retirement.
    let restarted = Fixture::service(fixture.root.path());
    restarted.project(&mut projection).await;
    assert!(!journal(&restarted).await.entries.contains_key(&6));
}

#[tokio::test]
async fn older_manual_journals_migrate_but_close_admission_stays_revoked() {
    let fixture = Fixture::new().await;
    fixture.manual("legacy-manual").await;
    let path = fixture
        .service
        .loaded
        .lock()
        .await
        .as_ref()
        .unwrap()
        .path
        .clone();
    let mut old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old["entries"]["6"]
        .as_object_mut()
        .unwrap()
        .remove("keep_until_closed");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let restored = Journal::load(&path, "test").unwrap();
    assert!(restored.entries[&6].keep_until_closed);
    old["closes"]["legacy-close"] = json!({
        "request":{"request_id":"legacy-close","context":{"session":"test","monitor":"DP-1","workspace_id":6}},
        "targets":[],"status":"dispatching","error":null
    });
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let restored = Journal::load(&path, "test").unwrap();
    assert!(!restored.entries[&6].keep_until_closed);
    assert_eq!(restored.closes["legacy-close"].status, CloseStatus::Unknown);
}

#[tokio::test]
async fn concurrent_reservations_are_unique_and_duplicate_keys_never_reallocate() {
    let fixture = Fixture::new().await;
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..12 {
        let service = fixture.service.clone();
        tasks.spawn(async move {
            let request = Fixture::request(&format!("create-{index}"));
            service.create(request).await.unwrap()
        });
    }
    let mut ids = Vec::new();
    while let Some(result) = tasks.join_next().await {
        ids.push(result.unwrap().lease.workspace_id);
    }
    ids.sort_unstable();
    assert_eq!(ids, (6..18).collect::<Vec<_>>());
    let before = fixture.create("create-0").await;
    assert_eq!(fixture.create("create-0").await, before);
    let mut changed = Fixture::request("create-0");
    changed.origin = "Other".into();
    let changed = fixture.service.create(changed).await;
    assert_eq!(said(changed), NotDone::NameTaken);
    let restored = Fixture::service(fixture.root.path());
    let after = restored.create(Fixture::request("next")).await.unwrap();
    assert_eq!(after.lease.workspace_id, 18);
}

#[tokio::test]
async fn restart_fences_old_placement_and_lookup_retains_indeterminate_receipt() {
    let fixture = Fixture::new().await;
    let lease = fixture.create("before-crash").await.lease;
    let restored = Fixture::service(fixture.root.path());
    let status = reservation(&restored, "before-crash").await;
    assert_eq!(status.status, ReservationStatus::Unknown);
    assert!(status.released);
    let placed = restored.place(placement(&lease, 1, true)).await;
    assert_eq!(said(placed), NotDone::Released);
    restored.release(lease).await.unwrap();
    fixture.assert_read_only_requests().await;
}

#[tokio::test]
async fn close_admission_fences_existing_launch_lease() {
    let fixture = Fixture::new().await;
    let mut request = Fixture::request("pending-launch");
    request.workspace_id = Some(1);
    let lease = fixture.service.create(request).await.unwrap().lease;
    let closing = fixture.service.close(close("close-pending", 1)).await;
    closing.unwrap();
    let placed = fixture.service.place(placement(&lease, 42, true)).await;
    assert_eq!(said(placed), NotDone::Released);
    assert!(
        !fixture
            .requests
            .lock()
            .await
            .iter()
            .any(|r| r.contains("window.move"))
    );
}

#[tokio::test]
async fn special_workspace_windows_are_excluded_from_ordinary_close_targets() {
    let fixture = Fixture::new().await;
    fixture.state.lock().await["windows"] = json!([
        {"address":"0x123","pid":42,"workspace":{"id":1},"mapped":true},
        {"address":"0x456","pid":43,"workspace":{"address":"special:probe","name":"special:probe","type":"special"},"mapped":true}
    ]);
    let admitted = fixture.service.close(close("ordinary-close", 1)).await;
    let [target] = &admitted.unwrap().targets[..] else {
        panic!("only the ordinary window");
    };
    assert_eq!(target.window.address, "0x123");
}

/// The daemon goes away while the windows close. It waits for what becomes of them, and writes
/// that down: otherwise the next one would find a close that nobody looks at.
#[tokio::test]
async fn the_end_waits_for_what_becomes_of_a_close() {
    let fixture = Fixture::new().await;
    fixture.state.lock().await["windows"] =
        json!([{"address":"0x123","pid":42,"workspace":{"id":1},"mapped":true}]);
    let admitted = fixture.service.close(close("close-1", 1)).await.unwrap();
    assert_eq!(admitted.status, CloseStatus::Waiting);
    // The window takes its time, and the service looks more than once.
    let state = Arc::clone(&fixture.state);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        state.lock().await["windows"] = json!([]);
    });
    fixture.service.work.finish(Duration::from_secs(60)).await;
    let result = fixture.service.operation(&lookup("close-1")).await;
    let Recorded::Close(result) = result.unwrap() else {
        panic!("it was a close");
    };
    assert_eq!(result.status, CloseStatus::Closed);
}

#[tokio::test]
async fn lost_close_reply_recovers_without_dispatching_again_or_sweeping_new_arrivals() {
    let fixture = Fixture::new().await;
    fixture.state.lock().await["windows"] =
        json!([{"address":"0x123","pid":42,"workspace":{"id":1},"mapped":true}]);
    let request = close("close-1", 1);
    let admitted = fixture.service.close(request.clone()).await.unwrap();
    assert_eq!(admitted.targets.len(), 1);
    assert!(admitted.targets[0].attempted);
    fixture.state.lock().await["windows"] =
        json!([{"address":"0x456","pid":42,"workspace":{"id":1},"mapped":true}]);
    fixture.service.close(request).await.unwrap();
    fixture.service.observe_close("close-1").await;
    let result = fixture.service.operation(&lookup("close-1")).await;
    let Recorded::Close(result) = result.unwrap() else {
        panic!("it was a close");
    };
    assert_eq!(result.status, CloseStatus::Closed);
    let requests = fixture.requests.lock().await;
    assert_eq!(
        requests
            .iter()
            .filter(|s| s.contains("hl.dsp.window.close"))
            .count(),
        1
    );
    assert!(
        !requests
            .iter()
            .any(|s| s.contains("0x456") || s.contains("kill"))
    );
}

#[tokio::test]
async fn journal_failure_recovers_by_reloading_and_stale_context_is_rejected() {
    let fixture = Fixture::new().await;
    fixture.service.context(None).await.unwrap();
    let mut request = Fixture::request("stale");
    request.purpose = Purpose::LandingPad;
    request.context.workspace_id = 8;
    let stale = fixture.service.create(request).await;
    assert_eq!(said(stale), NotDone::Changed);
    let before = fixture.create("before-failure").await;
    assert!(!before.released);
    let directory = fixture.root.path().join("bar-daemon");
    std::fs::rename(&directory, fixture.root.path().join("saved")).unwrap();
    std::fs::write(&directory, b"not a directory").unwrap();
    for key in ["failure", "still-failing"] {
        let refused = why(fixture.service.create(Fixture::request(key)).await);
        assert!(
            matches!(refused, Refused::Failed { .. }),
            "nothing is admitted while the journal cannot be saved: {refused:?}"
        );
    }
    std::fs::remove_file(&directory).unwrap();
    std::fs::rename(fixture.root.path().join("saved"), &directory).unwrap();
    // No restart: the next operation reloads the durable journal.
    let recovered = fixture.create("recovered").await;
    assert_eq!(recovered.status, ReservationStatus::Reserved);
    let fenced = reservation(&fixture.service, "before-failure").await;
    assert_eq!(
        fenced.status,
        ReservationStatus::Unknown,
        "reload fences like a restart"
    );
    assert!(fenced.released);
    let unsaved = fixture.service.operation(&lookup("failure")).await;
    assert_eq!(
        said(unsaved),
        NotDone::NoRequest,
        "an unsaved admission never resurfaces"
    );
    assert_ne!(
        recovered.lease.workspace_id, before.lease.workspace_id,
        "allocation stays monotonic across the reload"
    );
    fixture.assert_read_only_requests().await;
}

#[tokio::test]
async fn adopted_empty_workspace_survives_unknown_reads_and_output_migration() -> Result<()> {
    let fixture = Fixture::new().await;
    let reserved = fixture.create("adopt").await;
    {
        let mut state = fixture.state.lock().await;
        state["monitors"][0]["activeWorkspace"]["id"] = 6.into();
        state["workspaces"] = json!([{"id":6,"monitor":"DP-1","windows":0}]);
    }
    let mut projection = crate::model::WorkspaceState::default();
    fixture.service.project(&mut projection).await;
    fixture.service.release(reserved.lease).await?;
    let path = fixture.root.path().join("bar-daemon/workspaces-test.json");
    let entry = || -> Result<Value> {
        Ok(serde_json::to_value(
            &Journal::load(&path, "test")?.entries[&6],
        )?)
    };
    let original = entry()?;
    assert_eq!(original["landing_pad"], true);
    fixture.state.lock().await["windows"] = json!("unavailable");
    fixture.service.project(&mut projection).await;
    assert!(!projection.strip.available);
    assert_eq!(
        entry()?,
        original,
        "unknown reads cannot change the durable entry"
    );
    {
        let mut state = fixture.state.lock().await;
        state["windows"] = json!([]);
        state["monitors"][0]["name"] = "DP-2".into();
        state["workspaces"][0]["monitor"] = "DP-2".into();
    }
    let mut migrated = original;
    migrated["monitor"] = "DP-2".into();
    for _ in 0..2 {
        fixture.service.project(&mut projection).await;
        assert!(projection.strip.error.is_none());
        assert_eq!(
            entry()?,
            migrated,
            "only ownership changes, including repeated observations"
        );
    }
    fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"] = 1.into();
    fixture.service.project(&mut projection).await;
    assert!(!Journal::load(&path, "test")?.entries.contains_key(&6));
    fixture.assert_read_only_requests().await;
    Ok(())
}

#[tokio::test]
async fn an_unobserved_fallback_never_retires_the_active_workspace() {
    let fixture = Fixture::new().await;
    let reserved = fixture.create("populated").await;
    {
        let mut state = fixture.state.lock().await;
        state["windows"] = json!([{"address":"0x123","pid":42,"workspace":{"id":6},"mapped":true}]);
        state["workspaces"] = json!([{"id":6,"monitor":"DP-1","windows":1}]);
        state["monitors"][0]["activeWorkspace"]["id"] = 6.into();
    }
    fixture.service.release(reserved.lease).await.unwrap();
    fixture.state.lock().await["windows"] = json!([]);
    // This fixture deliberately acknowledges focus without applying it.
    let mut projection = crate::model::WorkspaceState::default();
    fixture.service.project(&mut projection).await;
    tokio::time::sleep(handoff::GRACE).await;
    fixture.service.project(&mut projection).await;
    assert!(projection.strip.error.unwrap().contains("not observed"));
    assert!(journal(&fixture.service).await.entries.contains_key(&6));
}

impl Fixture {
    async fn tracked_launch(&self) {
        let lease = self.create("tracked").await.lease;
        self.apply_focus
            .store(true, std::sync::atomic::Ordering::Relaxed);
        {
            let mut state = self.state.lock().await;
            state["windows"] = json!([{"address":"0x123","pid":std::process::id(),"workspace":{"id":1},"mapped":true}]);
            state["workspaces"] = json!([{"id":1,"monitor":"DP-1","windows":0},{"id":6,"monitor":"DP-1","windows":1}]);
        }
        let brought = placement(&lease, std::process::id(), false);
        self.service.place(brought).await.unwrap();
        self.service.release(lease).await.unwrap();
    }
    /// The replacement stays where it mapped and no handoff remains.
    async fn assert_not_replaced(&self, service: &Service, case: &str) {
        project(service).await;
        assert_eq!(
            self.state.lock().await["windows"][0]["workspace"]["id"],
            1,
            "{case}"
        );
        assert!(journal(service).await.handoffs.is_empty(), "{case}");
    }
    async fn replacement(&self, pid: u32) {
        let mut state = self.state.lock().await;
        state["pinned_status"] = "gone".into();
        // Recycled address, different compositor object.
        state["windows"] =
            json!([{"address":"0x123","pid":pid,"workspace":{"id":1},"mapped":true}]);
    }
}

#[tokio::test]
async fn replacement_reuses_address_but_preserves_destination_without_following() {
    let fixture = Fixture::new().await;
    fixture.tracked_launch().await;
    fixture.replacement(std::process::id()).await;
    project(&fixture.service).await;
    let state = fixture.state.lock().await;
    assert_eq!(state["windows"][0]["workspace"]["id"], 6);
    assert_eq!(state["monitors"][0]["activeWorkspace"]["id"], 1);
    assert_eq!(
        journal(&fixture.service).await.handoffs["tracked"].replacements,
        1
    );
}

#[tokio::test]
async fn empty_gap_is_retained_then_expires_without_further_window_events() {
    let fixture = Fixture::new().await;
    fixture.tracked_launch().await;
    {
        let mut state = fixture.state.lock().await;
        state["windows"] = json!([]);
        state["pinned_status"] = "gone".into();
    }
    // Of the methods before.
    fixture.service.changed.notified().await;
    project(&fixture.service).await;
    assert!(journal(&fixture.service).await.entries.contains_key(&6));
    tokio::time::timeout(
        handoff::GRACE + Duration::from_secs(1),
        fixture.service.changed.notified(),
    )
    .await
    .unwrap();
    project(&fixture.service).await;
    let journal = journal(&fixture.service).await;
    assert!(!journal.entries.contains_key(&6));
    assert!(journal.handoffs.is_empty());
}

#[tokio::test]
async fn manual_moves_restart_close_and_lost_identity_never_replay_replacement() {
    for case in [
        "movewindowv2>>123,3,3",
        "movewindowv2>>123,special:probe,special:probe",
        "movewindow>>123,project",
        "movewindowv2>>123,project,project",
        "restart",
        "close",
        "lost",
        "disconnect",
    ] {
        let fixture = Fixture::new().await;
        fixture.tracked_launch().await;
        if case.starts_with("movewindow") {
            // A manual move cancels even when followed by a return.
            for line in [case, "movewindowv2>>123,6,6"] {
                fixture
                    .service
                    .handoff_event(&shelllist_hyprland::Event::Compositor(
                        shelllist_hyprland::CompositorEvent::parse(line),
                    ));
            }
        }
        if case == "close" {
            fixture.state.lock().await["monitors"][0]["activeWorkspace"]["id"] = 6.into();
            let closing = named(Step::Close, "close-tracked");
            fixture.service.command(closing).await.unwrap();
        }
        fixture.replacement(std::process::id()).await;
        if case == "lost" {
            fixture.state.lock().await["pinned_status"] = "lost".into();
        }
        if case == "disconnect" {
            fixture
                .service
                .handoff_event(&shelllist_hyprland::Event::Disconnected(None));
        }
        let service = if case == "restart" {
            Fixture::service(fixture.root.path())
        } else {
            fixture.service.clone()
        };
        fixture.assert_not_replaced(&service, case).await;
    }
}

#[tokio::test]
async fn unrelated_process_and_reused_pid_are_not_replacement_authority() {
    let fixture = Fixture::new().await;
    fixture.tracked_launch().await;
    fixture.replacement(std::process::id() + 1).await;
    project(&fixture.service).await;
    assert_eq!(
        fixture.state.lock().await["windows"][0]["workspace"]["id"],
        1
    );
    fixture.replacement(std::process::id()).await;
    journal(&fixture.service)
        .await
        .handoffs
        .get_mut("tracked")
        .unwrap()
        .process_start += 1;
    fixture
        .assert_not_replaced(&fixture.service, "reused pid")
        .await;
}

/// What a launch and a close are refused with, each with its own word.
#[tokio::test]
async fn every_word_of_a_lease_and_a_close() {
    let fixture = Fixture::new().await;
    let service = &fixture.service;
    let lease = fixture.create("words").await.lease;

    let unknown = Lease {
        request_id: "never".into(),
        ..lease.clone()
    };
    assert_eq!(said(service.release(unknown).await), NotDone::NoRequest);
    let other = Lease {
        generation: "another".into(),
        ..lease.clone()
    };
    assert_eq!(said(service.release(other).await), NotDone::Changed);
    let elsewhere = wire::Lookup {
        session: "another".into(),
        ..lookup("words")
    };
    let elsewhere = service.operation(&elsewhere).await;
    assert_eq!(said(elsewhere), NotDone::NoRequest);

    // No window of this description is there.
    let brought = placement(&lease, 42, false);
    assert_eq!(said(service.place(brought.clone()).await), NotDone::Changed);

    fixture.state.lock().await["windows"] =
        json!([{"address":"0x123","pid":42,"workspace":{"id":1},"mapped":true}]);
    // This compositor says that it moved the window, and did not: nobody knows, and it is not
    // done again.
    for _ in 0..2 {
        let brought = service.place(brought.clone()).await;
        assert_eq!(why(brought), Refused::Unknown(Unknown::Unconfirmed));
    }
    let another = placement(&lease, 43, false);
    assert_eq!(said(service.place(another).await), NotDone::Placed);

    service.close(close("close", 1)).await.unwrap();
    let taken = service.close(close("close", 2)).await;
    assert_eq!(said(taken), NotDone::NameTaken);
    let closing = service.command(command(Step::Focus(Which::Id(1)))).await;
    assert_eq!(said(closing), NotDone::Closing);
    let nameless = why(service.close(close("", 1)).await);
    assert!(matches!(nameless, Refused::Invalid { .. }), "{nameless:?}");
    let gone = service.context(Some("DP-9")).await;
    assert_eq!(said(gone), NotDone::NoWorkspace);

    fixture.state.lock().await["windows"] = json!("unavailable");
    let unseen = service.context(None).await;
    assert_eq!(said(unseen), NotDone::NoCompositor);
}

#[tokio::test]
async fn focus_goes_to_any_workspace_that_has_a_number() {
    let fixture = Fixture::new().await;
    let ask = |workspace_id| FocusRequest {
        workspace_id,
        on_current_monitor: true,
    };
    fixture.service.focus(&ask(9)).await.unwrap();
    let asked = fixture.requests.lock().await.clone();
    assert!(
        asked
            .iter()
            .any(|it| it.contains("workspace = 9, on_current_monitor")),
        "{asked:?}"
    );
    for id in [0, -98, i64::MAX] {
        let refused = why(fixture.service.focus(&ask(id)).await);
        assert!(matches!(refused, Refused::Invalid { .. }), "{refused:?}");
    }
    fixture.server.abort();
    std::fs::remove_file(fixture.root.path().join("hypr/test/.socket.sock")).unwrap();
    let gone = fixture.service.focus(&ask(9)).await;
    assert_eq!(said(gone), NotDone::NoCompositor);
}
