//! Private bus/compositor regressions. No host application or workspace changes.
use super::support::{Session, applications, begin, lender, no, row};
use anyhow::{Context, Result};
use app_api::{
    applications::{OperationStatus, UpdateSettings},
    model::{OperationStatus as Status, PlacementStatus, WorkspacePlacement},
    params::{ApplicationAction as Action, ExecuteParams, OperationParams, UpdateSettingsParams},
};
use serde_json::{Value, json};
use shelllist_daemon_core::workspace_wire::LaunchTarget;
use std::sync::atomic::Ordering;

struct Manager;
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn get_unit(&self, name: &str) -> zbus::fdo::Result<zbus::OwnedObjectPath> {
        if !name.starts_with("app-") || !name.ends_with(".service") {
            return Err(zbus::fdo::Error::Failed("not a launch service".into()));
        }
        Ok("/org/freedesktop/systemd1/unit/fixture".try_into().unwrap())
    }
}
struct Service;
#[zbus::interface(name = "org.freedesktop.systemd1.Service")]
impl Service {
    #[zbus(property, name = "MainPID")]
    fn main_pid(&self) -> u32 {
        std::process::id()
    }
}
async fn manager(session: &Session) -> Result<zbus::Connection> {
    let connection = session.other_connection().await?;
    connection
        .object_server()
        .at("/org/freedesktop/systemd1", Manager)
        .await?;
    connection
        .object_server()
        .at("/org/freedesktop/systemd1/unit/fixture", Service)
        .await?;
    connection.request_name("org.freedesktop.systemd1").await?;
    Ok(connection)
}
fn window(address: &str, class: &str, pid: u32, workspace: i64) -> Value {
    json!({"address":address, "class":class, "pid":pid, "workspace":{"id":workspace,"name":workspace.to_string()}})
}
fn placed(placement: Option<&WorkspacePlacement>, status: PlacementStatus) -> &str {
    let placement = placement.expect("a placement");
    assert_eq!(placement.status, status, "{placement:?}");
    &placement.workspace_id
}
fn with_category(target_id: &str, category: &str) -> UpdateSettingsParams {
    UpdateSettingsParams {
        target_id: target_id.into(),
        category: Some(Some(category.into())),
        ..UpdateSettingsParams::default()
    }
}
/// As the launcher sends it, with more than some of the actions need.
fn execute(target_id: &str, action: Action, workspace: &str) -> ExecuteParams {
    ExecuteParams {
        desktop_action_id: Some("inspect".into()),
        workspace_id: Some(workspace.into()),
        ..ExecuteParams::of(target_id, action)
    }
}

#[tokio::test]
async fn category_overrides_context_for_all_launch_paths_despite_scope_migration() -> Result<()> {
    let mut session = Session::start(true).await?;
    let _manager = manager(&session).await?;
    let mut peer = session.peer().await?;
    // The manager's MainPID lives in the test runner's unrelated cgroup, exactly
    // the ownership situation after Spotify/Chromium migrates out of UWSM's unit.
    for (category, workspace) in [
        ("shell", 1),
        ("browser", 2),
        ("code", 3),
        ("media", 4),
        ("text", 5),
    ] {
        let change = with_category("ok.desktop", category);
        peer.call::<UpdateSettings>(&change).await?.map_err(no)?;
        for action in [Action::Launch, Action::Activate, Action::DesktopAction] {
            session.compositor.set("[]");
            let params = execute("ok.desktop", action, "9");
            let mut begun = begin(&mut peer, &params).await?;
            let progress = begun.handed_over().await?;
            let pending = placed(progress.placement.as_ref(), PlacementStatus::Pending);
            assert_eq!(pending, workspace.to_string());
            session
                .compositor
                .set(&json!([window("0x123", "ok", std::process::id(), 9)]).to_string());
            let result = begun.until(Status::Completed).await?;
            placed(result.placement.as_ref(), PlacementStatus::Placed);
            assert_eq!(result.launch_backend.as_deref(), Some("uwsm-app"));
            let which = OperationParams {
                operation_id: begun.id,
            };
            let recovered = peer.call::<OperationStatus>(&which).await?;
            assert_eq!(recovered.map_err(no)?.placement, result.placement);
        }
    }
    let moves = session
        .compositor
        .commands()
        .into_iter()
        .filter(|command| command.contains("hl.dsp.window.move"))
        .collect::<Vec<_>>();
    assert_eq!(moves.len(), 15);
    assert!(
        moves
            .iter()
            .all(|command| !command.contains("workspace = '9'"))
    );
    session.restart().await?;
    let restored = applications(&mut session.peer().await?).await?;
    let app = &row(&restored, "ok.desktop")?.identity;
    assert_eq!(app.category, "text");
    assert_eq!(app.default_workspace_id.as_deref(), Some("5"));
    session.shutdown().await
}

/// The workspace comes from the daemon that lends them: which one it is, and who moves the window
/// there. Nothing of it is asked of the compositor.
#[tokio::test]
async fn a_launch_starts_on_the_workspace_that_was_lent_to_it() -> Result<()> {
    let mut session = Session::start_recording_launches().await?;
    let lender = session.lender().await?;
    let _manager = manager(&session).await?;
    let mut peer = session.peer().await?;
    for (target, workspace, asked_for) in [
        (LaunchTarget::New, lender::NEW, None),
        (LaunchTarget::Current, lender::HERE, Some(lender::HERE)),
    ] {
        session.compositor.set("[]");
        let params = ExecuteParams {
            launch_target: target.clone(),
            ..ExecuteParams::of("ok.desktop", Action::Launch)
        };
        let mut begun = begin(&mut peer, &params).await?;
        let progress = begun.handed_over().await?;
        let pending = placed(progress.placement.as_ref(), PlacementStatus::Pending);
        assert_eq!(pending, workspace.to_string());
        let address = format!("0x{workspace}");
        let opened = json!([window(&address, "ok", std::process::id(), 9)]);
        session.compositor.set(&opened.to_string());
        let result = begun.until(Status::Completed).await?;
        placed(result.placement.as_ref(), PlacementStatus::Placed);

        let reserved = lender.books.reserved.lock().unwrap().pop();
        let reserved = reserved.context("nothing was borrowed")?;
        assert_eq!(reserved.request.request_id, begun.id);
        assert_eq!(reserved.request.workspace_id, asked_for);
        let done = lender.books.placed.lock().unwrap().pop();
        let done = done.context("nothing was placed")?;
        assert_eq!(done.lease, reserved.lease);
        assert_eq!(
            (done.window.address, done.window.workspace_id),
            (address, 9)
        );
        assert!(done.follow);
    }
    let commands = session.compositor.commands();
    assert!(commands.iter().all(|it| !it.contains("hl.dsp.window.move")));
    session.shutdown().await?;
    assert_eq!(lender.books.released.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn singleton_new_window_is_placed_but_existing_window_and_activation_stay_put() -> Result<()>
{
    let mut session = Session::start(true).await?;
    // No systemd service fixture: only the established singleton process proves
    // ownership. Its old window is never an eligible placement candidate.
    let mut peer = session.peer().await?;
    let old = window("0x100", "ok", std::process::id(), 9);
    session.compositor.set(&json!([old]).to_string());
    let params = execute("ok.desktop", Action::Launch, "3");
    let mut begun = begin(&mut peer, &params).await?;
    begun.handed_over().await?;
    session
        .compositor
        .set(&json!([old, window("0x200", "ok", std::process::id(), 9)]).to_string());
    let result = begun.until(Status::Completed).await?;
    placed(result.placement.as_ref(), PlacementStatus::Placed);
    let params = execute("ok.desktop", Action::Activate, "3");
    let mut begun = begin(&mut peer, &params).await?;
    let result = begun.until(Status::Completed).await?;
    assert_eq!(result.placement, None);
    let commands = session.compositor.commands();
    let moves = commands
        .iter()
        .filter(|command| command.contains("hl.dsp.window.move"))
        .collect::<Vec<_>>();
    assert_eq!(moves.len(), 1);
    assert!(moves[0].contains("address:0x200"));
    session.shutdown().await
}

struct BusApplication(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
#[zbus::interface(name = "org.freedesktop.Application")]
impl BusApplication {
    fn activate(&self, _platform: std::collections::HashMap<String, zbus::OwnedVariant>) {
        self.0.lock().unwrap().push("activate".into());
    }
    fn activate_action(
        &self,
        action: &str,
        _parameters: Vec<zbus::OwnedVariant>,
        _platform: std::collections::HashMap<String, zbus::OwnedVariant>,
    ) {
        self.0.lock().unwrap().push(action.into());
    }
}
#[tokio::test]
async fn dbus_owner_proves_new_window_ownership_for_launch_and_desktop_action() -> Result<()> {
    let mut session = Session::start(true).await?;
    let app = session.other_connection().await?;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    app.object_server()
        .at("/org/example/Bus_Only", BusApplication(calls.clone()))
        .await?;
    app.request_name("org.example.Bus-Only").await?;
    let mut peer = session.peer().await?;
    let change = with_category("org.example.Bus-Only.desktop", "text");
    peer.call::<UpdateSettings>(&change).await?.map_err(no)?;
    for action in [Action::Activate, Action::Launch, Action::DesktopAction] {
        session.compositor.set("[]");
        let params = execute("org.example.Bus-Only.desktop", action, "1");
        let mut begun = begin(&mut peer, &params).await?;
        let progress = begun.handed_over().await?;
        assert_eq!(progress.launch_backend.as_deref(), Some("dbus-activation"));
        session.compositor.set(
            &json!([window(
                "0x300",
                "org.example.Bus-Only",
                std::process::id(),
                1
            )])
            .to_string(),
        );
        let result = begun.until(Status::Completed).await?;
        let workspace = placed(result.placement.as_ref(), PlacementStatus::Placed);
        assert_eq!(workspace, "5");
    }
    assert_eq!(
        &*calls.lock().unwrap(),
        &["activate", "activate", "inspect"]
    );
    assert!(!session.state_path("arguments").exists());
    session.shutdown().await
}

#[tokio::test]
async fn placement_requires_confirmation_without_losing_successful_launch_receipts() -> Result<()> {
    let mut session = Session::start(true).await?;
    let _manager = manager(&session).await?;
    let mut peer = session.peer().await?;
    for (action, accept, apply, workspace) in [
        (Action::Launch, false, false, "3"),
        (Action::Launch, true, false, "3"),
        (Action::MoveToWorkspace, true, false, "3"),
        (Action::MoveToWorkspace, true, true, "3"),
        (Action::MoveToWorkspace, true, true, "name:code"),
        (Action::MoveToWorkspace, true, true, "special:scratchpad"),
        (Action::MoveToWorkspace, true, true, "name:2"),
        (Action::Activate, true, true, "3"),
    ] {
        let launching = action != Action::MoveToWorkspace;
        if action == Action::Activate {
            // Placement succeeds, then focus fails: the launch receipt must survive.
            session.compositor.reject_focus();
        }
        let mut initial = window("0x123", "ok", std::process::id(), 9);
        // A numeric name is not proof of the corresponding numeric workspace ID.
        initial["workspace"]["name"] = json!("3");
        let windows = json!([initial]).to_string();
        session
            .compositor
            .set(if launching { "[]" } else { &windows });
        session.compositor.moves(accept, apply);
        let params = ExecuteParams {
            window_id: (!launching).then(|| "window-123".into()),
            ..execute("ok.desktop", action, workspace)
        };
        let mut begun = begin(&mut peer, &params).await?;
        if launching {
            begun.handed_over().await?;
            session.compositor.set(&windows);
        }
        let terminal = if action != Action::Activate && (launching || apply) {
            Status::Completed
        } else {
            Status::Failed
        };
        let result = begun.until(terminal).await?;
        let message = if launching {
            let expected = if apply {
                PlacementStatus::Placed
            } else {
                PlacementStatus::Failed
            };
            placed(result.placement.as_ref(), expected);
            assert_eq!(result.launch_backend.as_deref(), Some("uwsm-app"));
            if apply {
                Some(&result.message)
            } else {
                result.placement.as_ref().unwrap().reason.as_ref()
            }
        } else {
            Some(&result.message)
        };
        assert!(
            message
                .context("a sentence")?
                .contains(if action == Action::Activate {
                    "rejected"
                } else if apply {
                    "Moved"
                } else if accept {
                    "not confirmed"
                } else {
                    "rejected"
                }),
            "{result:?}"
        );
    }
    session.shutdown().await
}

#[tokio::test]
async fn unrelated_same_class_and_ambiguous_windows_are_never_moved() -> Result<()> {
    let mut session = Session::start(true).await?;
    let _manager = manager(&session).await?;
    let mut peer = session.peer().await?;
    for windows in [
        json!([window("0x123", "ok", 1, 9)]),
        json!([
            window("0x123", "ok", std::process::id(), 9),
            window("0x456", "ok", std::process::id(), 9)
        ]),
    ] {
        session.compositor.set("[]");
        let params = execute("ok.desktop", Action::Launch, "3");
        let mut begun = begin(&mut peer, &params).await?;
        begun.handed_over().await?;
        session.compositor.set(&windows.to_string());
        // The launch has succeeded, and only its place is not known.
        let result = begun.until(Status::Completed).await?;
        placed(result.placement.as_ref(), PlacementStatus::Unavailable);
    }
    assert!(
        !session
            .compositor
            .commands()
            .iter()
            .any(|command| command.starts_with("dispatch"))
    );
    session.shutdown().await
}

#[tokio::test]
async fn explicit_current_launch_routes_to_a_named_workspace_without_a_number() -> Result<()> {
    let mut session = Session::start(true).await?;
    let _manager = manager(&session).await?;
    session
        .compositor
        .active_workspace(json!({"address":"ipc-review","name":"display name","type":"normal"}));
    let mut peer = session.peer().await?;
    let params = ExecuteParams {
        launch_target: LaunchTarget::Current,
        ..ExecuteParams::of("ok.desktop", Action::Launch)
    };
    let mut begun = begin(&mut peer, &params).await?;
    let progress = begun.handed_over().await?;
    let pending = placed(progress.placement.as_ref(), PlacementStatus::Pending);
    assert_eq!(pending, "name:ipc-review");
    session
        .compositor
        .set(&json!([window("0x123", "ok", std::process::id(), 9)]).to_string());
    let result = begun.until(Status::Completed).await?;
    placed(result.placement.as_ref(), PlacementStatus::Placed);
    assert!(
        session
            .compositor
            .commands()
            .iter()
            .any(|command| command.contains("workspace = \"name:ipc-review\""))
    );
    session.shutdown().await
}
