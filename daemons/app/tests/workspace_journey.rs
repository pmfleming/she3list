//! Opt-in real-daemon journey. All mutations use a private compositor and bus.

use anyhow::{Context, Result, ensure};
use app_api::{
    AppDaemon,
    applications::{Execute, OperationStatus, Query, Refresh},
    model::{OperationResult, OperationStatus as Status, PlacementStatus},
    params::{ApplicationAction, ExecuteParams, OperationParams, QueryParams},
};
use bar_api::{
    CompositorDaemon,
    compositor::{
        Snapshot,
        workspaces::{
            CloseStatus, Command as Order, Done, Lookup, ReadContext, ReadOperation, Recorded, Run,
            Step,
        },
    },
};
use peer::{PATIENCE, Peer};
use shelllist_daemon_core::{api::Daemon as _, workspace_wire::LaunchTarget};
use shelllist_hyprland::{Client, workspace};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
#[expect(dead_code, reason = "the journey watches nothing")]
mod peer;

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone)]
struct Activation {
    root: PathBuf,
    display: String,
    signature: String,
    weston: PathBuf,
    children: std::sync::Arc<std::sync::Mutex<Vec<Process>>>,
    delayed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
#[zbus::interface(name = "org.freedesktop.Application")]
impl Activation {
    fn activate(&self, _platform: std::collections::HashMap<String, zbus::OwnedVariant>) {
        if self.delayed.load(std::sync::atomic::Ordering::Relaxed) {
            let activation = self.clone();
            fs::write(self.root.join("handoff"), "accepted").unwrap();
            tokio::spawn(async move {
                for _ in 0..1000 {
                    if activation.root.join("release-late-window").exists() {
                        activation.open();
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
        } else {
            self.open();
        }
    }
}
impl Activation {
    fn open(&self) {
        let child = spawn(
            &self.weston.join("bin/weston-flower"),
            &[],
            &self.root,
            &self.display,
            &self.signature,
            "flower.log",
        );
        self.children.lock().unwrap().push(child);
    }
}
fn spawn(
    binary: &Path,
    args: &[&str],
    root: &Path,
    display: &str,
    signature: &str,
    log: &str,
) -> Process {
    let file = fs::File::create(root.join(log)).unwrap();
    Process(
        Command::new(binary)
            .args(args)
            .env_clear()
            .env("XDG_RUNTIME_DIR", root)
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_DATA_DIRS", root.join("none"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("HOME", root)
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_SESSION_TYPE", "wayland")
            .env("PATH", root.join("bin"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}/bus", root.display()),
            )
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}/no-system-bus", root.display()),
            )
            .env("WAYLAND_DISPLAY", display)
            .env("HYPRLAND_INSTANCE_SIGNATURE", signature)
            .env("HYPRLAND_NO_SD_NOTIFY", "1")
            .env("AQ_DRM_DEVICES", "/dev/null")
            .env("LIBSEAT_BACKEND", "noop")
            .env_remove("DISPLAY")
            .env_remove("NOTIFY_SOCKET")
            .env_remove("SHELLLIST_TEMPORARY_WORKSPACES")
            .stdout(Stdio::from(file.try_clone().unwrap()))
            .stderr(Stdio::from(file))
            .spawn()
            .unwrap(),
    )
}
fn no<E: std::fmt::Debug>(refused: E) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

/// The daemon that lends workspaces, as soon as it answers.
async fn lender(root: &Path) -> Peer<CompositorDaemon> {
    let socket = root.join(format!("{}.sock", CompositorDaemon::SOCKET));
    for _ in 0..150 {
        if let Ok(mut peer) = Peer::open(CompositorDaemon, &socket).await
            && let Ok(Ok(_)) = peer.call::<ReadContext>(&None).await
        {
            return peer;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the compositor daemon does not answer");
}

async fn order(lender: &mut Peer<CompositorDaemon>, step: Step, key: &str) -> Result<Done> {
    let order = Order {
        step,
        monitor: None,
        request_id: Some(key.into()),
    };
    lender.call::<Run>(&order).await?.map_err(no)
}

async fn recorded(
    lender: &mut Peer<CompositorDaemon>,
    session: &str,
    key: &str,
) -> Result<Recorded> {
    let which = Lookup {
        session: session.into(),
        request_id: key.into(),
    };
    lender.call::<ReadOperation>(&which).await?.map_err(no)
}

/// The app daemon, as soon as it answers.
async fn app_peer(root: &Path) -> Peer<AppDaemon> {
    let socket = root.join(format!("{}.sock", AppDaemon::SOCKET));
    for _ in 0..150 {
        if let Ok(mut peer) = Peer::open(AppDaemon, &socket).await
            && let Ok(Ok(_)) = peer.call::<Query>(&QueryParams::default()).await
        {
            return peer;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the app daemon does not answer");
}
fn launch(key: &str) -> ExecuteParams {
    ExecuteParams {
        launch_target: LaunchTarget::New,
        request_id: Some(key.into()),
        ..ExecuteParams::of(
            "org.example.WorkspaceFixture.desktop",
            ApplicationAction::Launch,
        )
    }
}
async fn execute(app: &mut Peer<AppDaemon>, params: &ExecuteParams) -> Result<OperationResult> {
    let accepted = app.call::<Execute>(params).await?;
    accepted.map_err(no)
}
async fn terminal(app: &mut Peer<AppDaemon>, id: &str) -> Result<OperationResult> {
    let operation_id = id.into();
    let params = OperationParams { operation_id };
    let wait = async {
        loop {
            let status = app.call::<OperationStatus>(&params).await?;
            let status = status.map_err(no)?;
            if status.status.is_over() {
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(PATIENCE, wait).await?
}

fn still_open(recorded: &Recorded) -> bool {
    matches!(recorded, Recorded::Close(it) if it.status == CloseStatus::StillOpen)
}

async fn wait_for_workspace_strip(
    lender: &mut Peer<CompositorDaemon>,
    workspace: i64,
    present: bool,
    active: i64,
) -> Result<()> {
    for _ in 0..100 {
        let state = lender.call::<Snapshot>(&()).await?.map_err(no)?.workspaces;
        let mut items = state.strip.monitors.values().flatten();
        let observed = items.any(|item| item.id == workspace);
        let mut monitors = state.monitors.iter();
        if observed == present
            && monitors.any(|monitor| monitor.active_workspace_id == Some(active))
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!(
        "workspace {workspace} strip presence did not become {present} with active {active}"
    );
}

#[tokio::test]
#[ignore = "requires WORKSPACE_TEST_PARENT_DISPLAY, WORKSPACE_TEST_BAR, and installed compositor/test client"]
async fn real_daemons_launch_recover_and_close_on_private_compositor() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("wsj-")
        .tempdir_in("/tmp")?
        .keep();
    eprintln!("private daemon journey directory: {}", root.display());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    for directory in ["config", "cache", "data/applications", "bin"] {
        fs::create_dir_all(root.join(directory))?;
    }
    let parent = std::env::var("WORKSPACE_TEST_PARENT_DISPLAY")?;
    let hyprland = PathBuf::from(std::env::var("WORKSPACE_TEST_HYPRLAND")?);
    let bar_binary = PathBuf::from(std::env::var("WORKSPACE_TEST_BAR")?);
    let weston = PathBuf::from(std::env::var("WORKSPACE_TEST_WESTON")?);
    let dbus_binary = PathBuf::from(std::env::var("WORKSPACE_TEST_DBUS")?);
    let config = root.join("config/hyprland.lua");
    fs::write(
        &config,
        "-- Private daemon acceptance; no startup commands.\n",
    )?;
    let mut compositor = spawn(
        &hyprland,
        &["--config", config.to_str().unwrap()],
        &root,
        &parent,
        "",
        "hyprland.log",
    );
    let mut transport = None;
    for _ in 0..150 {
        ensure!(
            compositor.0.try_wait()?.is_none(),
            "compositor exited; logs in {}",
            root.display()
        );
        if let Ok(entries) = fs::read_dir(root.join("hypr")) {
            for entry in entries.flatten() {
                let client = Client::new(
                    root.clone(),
                    Some(entry.file_name().to_string_lossy().into_owned()),
                );
                if workspace::snapshot(&client).await.is_ok() {
                    transport = Some(client);
                    break;
                }
            }
        }
        if transport.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let transport = transport.context("private compositor socket")?;
    let snapshot = workspace::snapshot(&transport).await?;
    let signature = snapshot.session;
    let display = fs::read_dir(&root)?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with("wayland-") && !name.ends_with(".lock"))
        .context("private Wayland socket")?;
    let bus_address = format!("unix:path={}/bus", root.display());
    let _dbus = spawn(
        &dbus_binary,
        &["--session", "--nofork", "--address", &bus_address],
        &root,
        &display,
        &signature,
        "dbus.log",
    );
    for _ in 0..100 {
        if root.join("bus").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let children = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let delayed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let activation = Activation {
        root: root.clone(),
        display: display.clone(),
        signature: signature.clone(),
        weston: weston.clone(),
        children: children.clone(),
        delayed: delayed.clone(),
    };
    let _bus = zbus::connection::Builder::address(bus_address.as_str())
        .name("org.example.WorkspaceFixture")
        .serve_at("/org/example/WorkspaceFixture", activation)
        .build()
        .await?;
    fs::write(
        root.join("data/applications/org.example.WorkspaceFixture.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Workspace fixture\nDBusActivatable=true\nExec={}/bin/weston-flower\nStartupWMClass=org.freedesktop.weston.flower\nCategories=Development;\n",
            weston.display()
        ),
    )?;
    let mut compositor_daemon = spawn(
        &bar_binary,
        &["daemon"],
        &root,
        &display,
        &signature,
        "compositor-daemon.log",
    );
    lender(&root).await;
    let app_binary = PathBuf::from(env!("CARGO_BIN_EXE_app-daemon"));
    let mut app = spawn(
        &app_binary,
        &["daemon"],
        &root,
        &display,
        &signature,
        "app.log",
    );
    let mut apps = app_peer(&root).await;
    let fixture = QueryParams {
        query: "Workspace fixture".into(),
        ..QueryParams::default()
    };
    let page = apps.call::<Refresh>(&fixture).await?;
    let page = page.map_err(no)?;
    ensure!(
        page.applications
            .iter()
            .any(|row| row.identity.id == "org.example.WorkspaceFixture.desktop"),
        "fixture catalog: {page:?}"
    );
    let params = launch("journey-new");
    let id = "operation-journey-new";
    ensure!(
        execute(&mut apps, &params).await?.id == id,
        "unexpected operation identity"
    );
    let result = terminal(&mut apps, id).await?;
    let placement = result.placement.as_ref().context("placement")?;
    ensure!(
        result.launch_backend.is_some() && placement.status == PlacementStatus::Placed,
        "launch/placement: {result:?}; logs {}",
        root.display()
    );
    let destination: i64 = placement.workspace_id.parse()?;
    ensure!(destination > 5, "temporary allocation");
    let before = workspace::snapshot(&transport).await?;
    ensure!(
        before
            .windows
            .iter()
            .any(|w| w.workspace.id == Some(destination)),
        "window not placed"
    );
    // Lost terminal/admission replies resolve to the same operation, without launch.
    ensure!(
        execute(&mut apps, &params).await?.id == id,
        "duplicate request changed operation"
    );
    app.0.kill()?;
    app.0.wait()?;
    app = spawn(
        &app_binary,
        &["daemon"],
        &root,
        &display,
        &signature,
        "app-restarted.log",
    );
    apps = app_peer(&root).await;
    ensure!(
        terminal(&mut apps, id).await?.id == id,
        "durable status lost"
    );
    ensure!(
        execute(&mut apps, &params).await?.id == id,
        "restart replayed launch"
    );
    ensure!(
        workspace::snapshot(&transport).await?.windows.len() == before.windows.len(),
        "duplicate launch window"
    );
    compositor_daemon.0.kill()?;
    compositor_daemon.0.wait()?;
    compositor_daemon = spawn(
        &bar_binary,
        &["daemon"],
        &root,
        &display,
        &signature,
        "compositor-daemon-restarted.log",
    );
    let mut workspaces = lender(&root).await;
    let created = order(&mut workspaces, Step::Create, "journey-add").await?;
    let Done::Created(created) = created else {
        anyhow::bail!("{created:?}");
    };
    let manual = created.lease.workspace_id;
    ensure!(manual > destination, "restart reused allocation");
    let current = workspace::snapshot(&transport).await?;
    let monitor = current.monitors.iter().find(|m| m.focused).unwrap();
    workspace::execute(
        &transport,
        &workspace::focus_local(
            &monitor.name,
            monitor.active_workspace.id.unwrap(),
            destination,
            true,
        )?,
    )
    .await?;
    // A manual workspace survives switching away while empty, even if Hyprland
    // discards its underlying inactive object. Native number-row actions must
    // still be able to focus it and move the focused application into it.
    wait_for_workspace_strip(&mut workspaces, manual, true, destination).await?;
    workspace::execute(
        &transport,
        &shelllist_hyprland::lua::focus_workspace(manual, false)?,
    )
    .await?;
    wait_for_workspace_strip(&mut workspaces, manual, true, manual).await?;
    workspace::execute(
        &transport,
        &shelllist_hyprland::lua::focus_workspace(destination, false)?,
    )
    .await?;
    workspace::execute(
        &transport,
        &workspace::select_local(&monitor.name, destination, manual, true, true)?,
    )
    .await?;
    let moved = workspace::snapshot(&transport).await?;
    ensure!(
        moved
            .windows
            .iter()
            .any(|window| window.workspace.id == Some(manual)),
        "native move into manual workspace failed"
    );
    wait_for_workspace_strip(&mut workspaces, manual, true, manual).await?;
    workspace::execute(
        &transport,
        &workspace::select_local(&monitor.name, manual, destination, true, true)?,
    )
    .await?;
    wait_for_workspace_strip(&mut workspaces, manual, true, destination).await?;
    workspace::execute(
        &transport,
        &shelllist_hyprland::lua::focus_workspace(manual, false)?,
    )
    .await?;
    order(&mut workspaces, Step::Close, "journey-close-manual").await?;
    wait_for_workspace_strip(&mut workspaces, manual, false, destination).await?;
    order(&mut workspaces, Step::Close, "journey-close").await?;
    for _ in 0..100 {
        if workspace::snapshot(&transport).await?.windows.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ensure!(
        workspace::snapshot(&transport).await?.windows.is_empty(),
        "normal workspace close did not finish"
    );
    // Crash after checked activation, while the new window is deliberately late.
    delayed.store(true, std::sync::atomic::Ordering::Relaxed);
    let late = launch("journey-late");
    let _ = execute(&mut apps, &late).await;
    for _ in 0..100 {
        if root.join("handoff").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    ensure!(
        root.join("handoff").exists(),
        "delayed activation never handed off"
    );
    let reservation = recorded(&mut workspaces, &signature, "operation-journey-late").await?;
    let Recorded::Reservation(reservation) = reservation else {
        anyhow::bail!("{reservation:?}");
    };
    let late_destination = reservation.lease.workspace_id;
    app.0.kill()?;
    app.0.wait()?;
    app = spawn(
        &app_binary,
        &["daemon"],
        &root,
        &display,
        &signature,
        "app-crash-recovery.log",
    );
    apps = app_peer(&root).await;
    let recovered = terminal(&mut apps, "operation-journey-late").await?;
    ensure!(
        recovered.status == Status::Unknown,
        "unfinished launch must recover unknown: {recovered:?}"
    );
    ensure!(
        execute(&mut apps, &late).await?.status == Status::Unknown,
        "unknown launch replayed"
    );
    fs::write(root.join("release-late-window"), "release")?;
    for _ in 0..100 {
        if !workspace::snapshot(&transport).await?.windows.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let after = workspace::snapshot(&transport).await?;
    ensure!(
        after.windows.len() == 1 && after.windows[0].workspace.id != Some(late_destination),
        "late window revived retired placement"
    );
    ensure!(
        children.lock().unwrap().len() == 2,
        "recovery duplicated activation"
    );
    order(&mut workspaces, Step::Close, "journey-close-late").await?;
    if let (Ok(qml), Ok(fixture), Ok(plugins)) = (
        std::env::var("WORKSPACE_TEST_QML"),
        std::env::var("WORKSPACE_TEST_VETO_FIXTURE"),
        std::env::var("WORKSPACE_TEST_QT_PLUGINS"),
    ) {
        for _ in 0..100 {
            if workspace::snapshot(&transport).await?.windows.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let log = fs::File::create(root.join("veto.log"))?;
        let imports = Path::new(&qml)
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("lib/qt-6/qml");
        let _veto = Process(
            Command::new(qml)
                .arg("-I")
                .arg(imports)
                .arg(fixture)
                .env_clear()
                .env("HOME", &root)
                .env("XDG_RUNTIME_DIR", &root)
                .env("WAYLAND_DISPLAY", &display)
                .env("QT_QPA_PLATFORM", "wayland")
                .env("QT_QUICK_BACKEND", "software")
                .env("QT_PLUGIN_PATH", plugins)
                .stdout(Stdio::from(log.try_clone()?))
                .stderr(Stdio::from(log))
                .spawn()?,
        );
        for _ in 0..100 {
            if workspace::snapshot(&transport).await?.windows.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        ensure!(
            workspace::snapshot(&transport).await?.windows.len() == 1,
            "veto fixture did not map"
        );
        order(&mut workspaces, Step::Close, "journey-veto").await?;
        for _ in 0..100 {
            let status = recorded(&mut workspaces, &signature, "journey-veto").await?;
            if still_open(&status) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        ensure!(
            workspace::snapshot(&transport).await?.windows.len() == 2,
            "close killed refusing client or its new dialog"
        );
        let status = recorded(&mut workspaces, &signature, "journey-veto").await?;
        ensure!(
            still_open(&status),
            "close did not retain honest refusal state"
        );
    }
    drop(app);
    drop(compositor_daemon);
    eprintln!("private daemon journey evidence: {}", root.display());
    Ok(())
}
