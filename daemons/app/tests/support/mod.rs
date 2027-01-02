use anyhow::{Context, Result};
use app_api::{
    AppDaemon,
    applications::{Execute, Operation, Persistence, Query, Refresh},
    model::{ApplicationPage, ApplicationSummary, OperationResult, OperationStatus},
    params::{ExecuteParams, QueryParams},
};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use shelllist_daemon_core::{api::Daemon as _, socket::Refused};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    process::{Child, Command},
    sync::broadcast,
    time::{sleep, timeout},
};
use zbus::Connection;

pub const DEADLINE: Duration = Duration::from_secs(20);
/// While other builds fill the disk, a new database can take ten seconds.
const OPENING: Duration = Duration::from_secs(60);

#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
pub mod peer;
pub mod private_bus;

pub type Peer = peer::Peer<AppDaemon>;

/// A launcher is started as an application is, and nothing of the daemon may be left to it.
const NOT_THE_DAEMONS: &str =
    "test -z \"${NOTIFY_SOCKET+set}\" || { printf 'the notify socket is here' >&2; exit 43; }\n";

pub struct Session {
    pub root: tempfile::TempDir,
    address: String,
    daemon: Child,
    daemon_command: Command,
    _bus: Child,
    pub compositor: MockCompositor,
}

impl Session {
    pub async fn start(uwsm: bool) -> Result<Self> {
        Self::start_with(uwsm, 2, false).await
    }

    /// The daemon writes its launches down, as it does on a desktop with temporary
    /// workspaces. Nobody is there to make one.
    pub async fn start_recording_launches() -> Result<Self> {
        Self::start_with(true, 2, true).await
    }

    /// Configure one or two workers in the fake desktop fixture's child daemon,
    /// independently of the calling test's Tokio runtime.
    pub async fn start_with(
        uwsm: bool,
        daemon_workers: usize,
        temporary_workspaces: bool,
    ) -> Result<Self> {
        anyhow::ensure!(
            (1..=2).contains(&daemon_workers),
            "private fixture worker bound"
        );
        // Keep Unix socket paths short even in a deeply nested Nix build directory.
        let root = tempfile::Builder::new()
            .prefix("ad-test-")
            .tempdir_in("/tmp")?;
        directories(root.path())?;
        let shell = tool("sh")?;
        let sleeper = tool("sleep")?;
        executable(
            root.path(),
            "gtk-launch",
            &shell,
            &format!(
                "{NOT_THE_DAEMONS}case \"$1\" in fail) printf 'fixture launch rejected' >&2; exit 42;; esac\n'{}' 60 </dev/null >/dev/null 2>&1 &\nprintf '%s' \"$!\" > \"$XDG_STATE_HOME/direct.pid\"\nexit 0\n",
                sleeper.display()
            ),
        )?;
        executable(
            root.path(),
            "xdg-terminal-exec",
            &shell,
            &format!(
                "{NOT_THE_DAEMONS}printf '%s\\n' \"$@\" > \"$XDG_STATE_HOME/terminal-arguments\"\npwd > \"$XDG_STATE_HOME/working-directory\"\nexit 0\n"
            ),
        )?;
        if uwsm {
            executable(
                root.path(),
                "uwsm-app",
                &shell,
                &format!(
                    "{NOT_THE_DAEMONS}printf '%s\\n' \"$@\" > \"$XDG_STATE_HOME/arguments\"\nfor arg do last=\"$arg\"; done\ncase \"$last\" in\nfail.desktop) printf 'fixture launch rejected' >&2; exit 17;;\nslow.desktop) printf '%s' \"$$\" > \"$XDG_STATE_HOME/handoff.pid\"; exec '{}' 60;;\nslow-peer.desktop) printf '%s' \"$$\" > \"$XDG_STATE_HOME/handoff-peer.pid\"; exec '{}' 60;;\nesac\n",
                    sleeper.display(),
                    sleeper.display()
                ),
            )?;
        } else {
            // Simulated manager verifies command routing/exit semantics. A separate
            // opt-in test exercises real systemd cgroup lifetime behavior.
            executable(
                root.path(),
                "systemd-run",
                &shell,
                "printf '%s\\n' \"$@\" > \"$XDG_STATE_HOME/arguments\"\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
            )?;
        }
        for id in ["ok", "fail", "slow"] {
            fs::write(
                root.path().join(format!("data/applications/{id}.desktop")),
                format!(
                    "[Desktop Entry]\nType=Application\nName={id}\nExec=true\nActions=inspect;\n[Desktop Action inspect]\nName=Inspect\nExec=true --inspect\n"
                ),
            )?;
        }
        fs::write(
            root.path()
                .join("data/applications/org.example.Bus-Only.desktop"),
            "[Desktop Entry]\nType=Application\nName=Bus Only\nDBusActivatable=true\nActions=inspect;\n[Desktop Action inspect]\nName=Inspect\n",
        )?;
        let compositor = MockCompositor::start(root.path()).await?;
        let (bus, address) =
            private_bus::start(tool("dbus-daemon")?, root.path(), DEADLINE).await?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_app-daemon"));
        command
            .arg("daemon")
            .stdout(Stdio::null())
            .kill_on_drop(true);
        environment(&mut command, root.path(), &address, daemon_workers);
        if temporary_workspaces {
            command.env_remove("SHELLLIST_TEMPORARY_WORKSPACES");
        }
        let daemon = command.spawn()?;
        let session = Self {
            root,
            address,
            daemon,
            daemon_command: command,
            _bus: bus,
            compositor,
        };
        session.until_started().await?;
        Ok(session)
    }

    pub async fn restart(&mut self) -> Result<()> {
        self.shutdown().await?;
        self.start_again().await
    }

    /// Kill the daemon without a warning.
    pub fn crash(&self) -> Result<()> {
        Ok(kill_process(self.daemon_pid()?, Signal::KILL)?)
    }

    /// As [`Self::crash`], and over when this is.
    pub async fn kill(&mut self) -> Result<()> {
        Ok(self.daemon.kill().await?)
    }

    /// Where the next daemons write what belongs into the journal, as much of it as on a
    /// desktop.
    pub fn write_errors_to(&mut self, file: fs::File) {
        self.daemon_command.env_remove("RUST_LOG").stderr(file);
    }

    /// One more daemon with the same files, the same bus and the same compositor.
    pub fn another_daemon(&mut self) -> Result<Child> {
        Ok(self.daemon_command.spawn()?)
    }

    pub async fn crash_restart(&mut self) -> Result<()> {
        // SIGKILL the private OS process: no graceful owner cleanup or unlink.
        self.kill().await?;
        self.start_again().await
    }

    async fn start_again(&mut self) -> Result<()> {
        self.daemon = self.daemon_command.spawn()?;
        self.until_started().await
    }

    pub fn socket(&self) -> PathBuf {
        let name = format!("run/{}.sock", AppDaemon::SOCKET);
        self.root.path().join(name)
    }

    /// A connection of its own. The daemon may not listen yet.
    pub async fn peer(&self) -> Result<Peer> {
        timeout(DEADLINE, async {
            loop {
                if let Ok(peer) = Peer::open(AppDaemon, &self.socket()).await {
                    return peer;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .context("nobody listens")
    }

    /// The daemon answers, and both its databases are open or will not be soon.
    async fn until_started(&self) -> Result<()> {
        let mut peer = self.peer().await?;
        refresh(&mut peer).await?;
        // The daemon does not wait for a slow disk, but most tests need what is on it.
        timeout(OPENING, async {
            loop {
                let now = peer.call::<Persistence>(&()).await?.map_err(no)?;
                let mut details = now.parts.iter().map(|part| &part.detail);
                if !opening(&now.detail) && !details.any(|it| opening(it)) {
                    return Ok(());
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await?
    }

    pub async fn other_connection(&self) -> Result<Connection> {
        Ok(zbus::connection::Builder::address(self.address.as_str())
            .build()
            .await?)
    }
    pub fn state_path(&self, name: &str) -> PathBuf {
        self.root.path().join("state").join(name)
    }
    pub async fn pid(&self, name: &str) -> Result<Pid> {
        timeout(DEADLINE, async {
            loop {
                if let Ok(text) = fs::read_to_string(self.state_path(name))
                    && let Ok(raw) = text.parse()
                    && let Some(pid) = Pid::from_raw(raw)
                {
                    return pid;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .context("fixture process did not start")
    }
    pub fn daemon_pid(&self) -> Result<Pid> {
        let id = self.daemon.id().context("daemon exited early")?;
        Pid::from_raw(id as i32).context("daemon pid")
    }
    /// Ask the daemon to end, and wait until it has.
    pub async fn terminate(&mut self) -> Result<()> {
        kill_process(self.daemon_pid()?, Signal::TERM)?;
        let status = timeout(DEADLINE, self.daemon.wait()).await??;
        anyhow::ensure!(status.success(), "daemon shutdown failed: {status}");
        Ok(())
    }
    pub async fn shutdown(&mut self) -> Result<()> {
        self.terminate().await?;
        self.validate_history_after_shutdown().await
    }

    pub async fn replace_compositor_session(&mut self) -> Result<()> {
        fs::rename(
            self.root.path().join("run/hypr/fixture"),
            self.root.path().join("run/hypr/replacement"),
        )?;
        self.compositor.disconnect();
        let status = timeout(DEADLINE, self.daemon.wait()).await??;
        anyhow::ensure!(!status.success(), "session loss must exit non-zero");
        self.validate_history_after_shutdown().await
    }

    async fn validate_history_after_shutdown(&self) -> Result<()> {
        // The daemon has let go of its database, and it opens as what it should be.
        let directory = self.state_path("she3list");
        for file in ["she3list.app.db", "she3list.apphistory.db"] {
            anyhow::ensure!(directory.join(file).is_file(), "no {file} after shutdown");
        }
        let config = store::StoreConfig::new(directory);
        let store = store::Store::start(config, app_daemon::registrations());
        for name in ["app", "apphistory"] {
            let opened = store.namespace(name).ready_within(DEADLINE).await;
            opened.map(drop).context("the database after shutdown")?;
        }
        // This one is replaced without a question, and that must not go unseen.
        let files = store.health().files;
        let history = files
            .iter()
            .find(|it| it.path.ends_with("she3list.apphistory.db"));
        let replaced = history.and_then(|it| it.last_recovery.as_ref());
        anyhow::ensure!(replaced.is_none(), "damaged: {replaced:?}");
        anyhow::ensure!(store.shutdown(DEADLINE).await, "the store did not close");
        Ok(())
    }

    /// Start the daemon again after [`Self::shutdown`].
    pub async fn start_after_shutdown(&mut self) -> Result<()> {
        self.start_again().await
    }
}

fn opening(detail: &str) -> bool {
    detail == "the database is being opened" || detail == "the namespace is being prepared"
}

/// The folders that [`environment`] points to.
pub fn directories(root: &Path) -> Result<()> {
    for dir in [
        "bin",
        "data/applications",
        "config",
        "state",
        "cache",
        "run",
        "empty",
    ] {
        fs::create_dir_all(root.join(dir))?;
    }
    fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Gives the daemon the private bus, compositor and folders, and nothing of the host.
pub fn environment(command: &mut Command, root: &Path, address: &str, daemon_workers: usize) {
    command
        .env_clear()
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", address)
        .env("HOME", root)
        .env("PATH", root.join("bin"))
        .env("XDG_DATA_DIRS", root.join("empty"))
        .env(
            "APP_DAEMON_UPDATE_WORKER",
            "/nonexistent/fixture-update-worker",
        )
        .env("HYPRLAND_INSTANCE_SIGNATURE", "fixture")
        // Preserve the legacy standalone-launch qualification as rollback
        // coverage. workspace_journey exercises the coordinated Rust owner.
        .env("SHELLLIST_TEMPORARY_WORKSPACES", "0")
        .env("RUST_LOG", "error")
        // As in a unit with `NotifyAccess=`. Every launcher below fails if it gets this.
        .env("NOTIFY_SOCKET", root.join("notify"))
        .env("TOKIO_WORKER_THREADS", daemon_workers.to_string());
    for (variable, dir) in [
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_RUNTIME_DIR", "run"),
    ] {
        command.env(variable, root.join(dir));
    }
    // Keep instrumented children in cargo-llvm-cov's collection directory
    // without exposing the rest of the host environment to the fixture.
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for name in ["handoff.pid", "handoff-peer.pid", "direct.pid"] {
            if let Ok(text) = fs::read_to_string(self.state_path(name))
                && let Ok(raw) = text.parse()
                && let Some(pid) = Pid::from_raw(raw)
                && fs::read(format!("/proc/{raw}/environ")).is_ok_and(|environment| {
                    let expected = format!(
                        "XDG_STATE_HOME={}",
                        self.root.path().join("state").display()
                    );
                    environment
                        .split(|byte| *byte == 0)
                        .any(|entry| entry == expected.as_bytes())
                })
            {
                let _ = kill_process(pid, Signal::KILL);
            }
        }
    }
}

pub struct MockCompositor {
    state: Arc<Mutex<CompositorState>>,
    events: broadcast::Sender<String>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

struct CompositorState {
    response: String,
    active_workspace: Value,
    commands: Vec<String>,
    move_behavior: (bool, bool),
    reject_focus: bool,
    reject_capabilities: bool,
    capability_checks: Vec<String>,
}

impl CompositorState {
    fn respond(&mut self, request: String) -> String {
        if request == "j/status"
            || request == "j/version"
            || request.starts_with("eval assert(type(")
        {
            self.capability_checks.push(request.clone());
        }
        if request == "j/status" {
            if self.reject_capabilities {
                return r#"{"configProvider":"unsupported"}"#.into();
            }
            return r#"{"configProvider":"lua"}"#.into();
        }
        if request == "j/version" {
            return r#"{"version":"0.57.1"}"#.into();
        }
        if request.starts_with("eval assert(type(") {
            return "ok".into();
        }
        let output = if self.reject_focus
            && (request.contains("hl.dsp.focus") || request.contains("focuswindow"))
        {
            "fixture rejected focus".into()
        } else if request == "j/activeworkspace" {
            self.active_workspace.to_string()
        } else if request == "j/clients" {
            self.response.clone()
        } else if request.contains("hl.dsp.window.move")
            || request.contains("movetoworkspacesilent")
        {
            let (accept, apply) = self.move_behavior;
            if accept && apply {
                apply_move(&mut self.response, &request);
            }
            if accept {
                "ok".into()
            } else {
                "fixture rejected move".into()
            }
        } else {
            "ok".into()
        };
        self.commands.push(request);
        output
    }
}
impl MockCompositor {
    pub async fn start(root: &Path) -> Result<Self> {
        let path = root.join("run/hypr/fixture");
        fs::create_dir_all(&path)?;
        let command = UnixListener::bind(path.join(".socket.sock"))?;
        let event = UnixListener::bind(path.join(".socket2.sock"))?;
        let state = Arc::new(Mutex::new(CompositorState {
            response: "[]".into(),
            active_workspace: json!({"id":1,"name":"1","address":"1","type":"normal"}),
            commands: Vec::new(),
            move_behavior: (true, true),
            reject_focus: false,
            reject_capabilities: false,
            capability_checks: Vec::new(),
        }));
        let reply = Arc::clone(&state);
        let (events, _) = broadcast::channel::<String>(32);
        let sender = events.clone();
        let command_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = command.accept().await {
                let reply = Arc::clone(&reply);
                tokio::spawn(async move {
                    let mut request = String::new();
                    if stream.read_to_string(&mut request).await.is_ok() {
                        let output = reply.lock().unwrap().respond(request);
                        let _ = stream.write_all(output.as_bytes()).await;
                    }
                });
            }
        });
        let event_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = event.accept().await {
                let mut events = sender.subscribe();
                tokio::spawn(async move {
                    while let Ok(line) = events.recv().await {
                        if line == "disconnect"
                            || stream
                                .write_all(format!("{line}\n").as_bytes())
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                });
            }
        });
        Ok(Self {
            state,
            events,
            tasks: vec![command_task, event_task],
        })
    }
    pub fn active_workspace(&self, workspace: Value) {
        self.state.lock().unwrap().active_workspace = workspace;
    }
    pub fn set(&self, response: &str) {
        self.state.lock().unwrap().response = response.to_owned();
        let _ = self.events.send("openwindow>>fixture".into());
    }
    pub fn disconnect(&self) {
        let _ = self.events.send("disconnect".into());
    }
    pub fn commands(&self) -> Vec<String> {
        self.state.lock().unwrap().commands.clone()
    }
    pub fn capabilities(&self, available: bool) {
        self.state.lock().unwrap().reject_capabilities = !available;
    }
    pub fn capability_checks(&self) -> Vec<String> {
        self.state.lock().unwrap().capability_checks.clone()
    }
    pub fn reject_focus(&self) {
        self.state.lock().unwrap().reject_focus = true;
    }
    pub fn moves(&self, accept: bool, apply: bool) {
        self.state.lock().unwrap().move_behavior = (accept, apply);
    }
}

fn apply_move(response: &mut String, request: &str) {
    let Some(workspace) = request.split("workspace = ").nth(1).and_then(|value| {
        value
            .get(1..)
            .and_then(|tail| tail.split(value.chars().next()?).next())
    }) else {
        return;
    };
    let Some(address) = request
        .split("window = 'address:")
        .nth(1)
        .and_then(|value| value.split('\'').next())
    else {
        return;
    };
    if let Ok(mut windows) = serde_json::from_str::<Vec<Value>>(response) {
        for window in &mut windows {
            if window["address"] == address {
                window["workspace"] = if let Ok(id) = workspace.parse::<i64>() {
                    json!({"id":id,"address":workspace,"name":workspace,"type":"normal"})
                } else {
                    let address = workspace.strip_prefix("name:").unwrap_or(workspace);
                    json!({"address":address,"name":address,"type":"normal"})
                };
            }
        }
        *response = serde_json::to_string(&windows).unwrap();
    }
}
impl Drop for MockCompositor {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// A refusal where the test expects none.
pub fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

pub async fn query(peer: &mut Peer, params: &QueryParams) -> Result<ApplicationPage> {
    peer.call::<Query>(params).await?.map_err(no)
}

/// All applications, as they are now.
pub async fn applications(peer: &mut Peer) -> Result<ApplicationPage> {
    query(peer, &QueryParams::default()).await
}

pub async fn refresh(peer: &mut Peer) -> Result<ApplicationPage> {
    let page = peer.call::<Refresh>(&QueryParams::default()).await?;
    page.map_err(no)
}

pub fn row<'a>(page: &'a ApplicationPage, id: &str) -> Result<&'a ApplicationSummary> {
    let mut rows = page.applications.iter();
    rows.find(|row| row.identity.id == id)
        .context("no such application")
}

/// An operation that was accepted, and what comes of it.
pub struct Begun {
    pub id: String,
    pub states: peer::Watching<Operation>,
}

pub async fn begin(peer: &mut Peer, params: &ExecuteParams) -> Result<Begun> {
    let mut asked = peer.ask::<Execute>(params).await?;
    let accepted = asked.answer().await?.map_err(no)?;
    anyhow::ensure!(accepted.status == OperationStatus::Accepted, "{accepted:?}");
    Ok(Begun {
        id: accepted.id,
        states: asked.then(),
    })
}

impl Begun {
    /// The first state with this status, for a status that comes before the end also the
    /// only one that is waited for.
    pub async fn until(&mut self, status: OperationStatus) -> Result<OperationResult> {
        let state = self
            .states
            .until(|now| now.status == status || now.status.is_over());
        let state = state.await?;
        anyhow::ensure!(state.status == status, "{state:?}");
        assert_eq!(state.id, self.id);
        Ok(state)
    }

    /// The program was handed over, and its window is awaited.
    pub async fn handed_over(&mut self) -> Result<OperationResult> {
        self.states.until(|now| now.launch_backend.is_some()).await
    }
}

pub fn running(pid: Pid) -> bool {
    fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_pid()))
        .is_ok_and(|stat| !stat.contains(") Z"))
}
/// Sooner than after the ten seconds that a launcher has: then it would end by itself.
pub async fn stopped(pid: Pid) -> Result<()> {
    timeout(Duration::from_secs(7), async {
        while running(pid) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .context("fixture child survived cancellation/shutdown")
}
pub fn tool(name: &str) -> Result<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .with_context(|| format!("integration tests require {name}"))
}
fn executable(root: &Path, name: &str, shell: &Path, body: &str) -> Result<()> {
    let path = root.join("bin").join(name);
    fs::write(&path, format!("#!{}\n{body}", shell.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// What `ask` gives as soon as it gives something.
pub async fn within<T>(mut ask: impl AsyncFnMut() -> Result<Option<T>>) -> Result<T> {
    timeout(DEADLINE, async {
        loop {
            if let Some(found) = ask().await? {
                return Ok(found);
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("it did not come")?
}
