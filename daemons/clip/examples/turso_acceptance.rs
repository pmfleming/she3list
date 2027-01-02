//! Disposable real-daemon rehearsal: a compositor, a runtime directory and a history of its own.
//! Build: cargo build --bin clip-daemon --example turso_acceptance --example acceptance-offer
//! Run: cargo run --example turso_acceptance -- --binary target/debug/clip-daemon --nested
//! Omit --nested for a headless compositor; --package OUT checks the installed files and
//! rehearses with the installed daemon. Failed runs retain private logs.
use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Parser;
use clip_api::{
    ClipDaemon,
    clipboard::{
        Action, CancelOperation, EditBegin, EditCommit, GetSettings, HistoryQuery,
        OperationStatus as StatusOf, PublishFiles, PublishSensitive, Screenshot, SessionBegin,
        SessionEnd, SessionHidden, SessionWait, SetPaused, UpdateSettings, WipeCommit, WipePrepare,
    },
    model::{EntryKind, EntrySummary, History, OperationResult, OperationStatus},
    params::{
        ActionParams, EditCommitParams, EntryAction, EntryParams, FilePath, FileSelection,
        FileSelectionOperation, OperationParams, PauseParams, QueryParams, ScreenshotRegion,
        SensitiveTextParams, SessionParams, SettingsUpdate, WipeParams,
    },
    refusals::NoPage,
};
use serde::{Deserialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    api::{CallTo, Daemon as _},
    socket::{Refused, Secret},
};
use std::{
    collections::BTreeMap,
    fmt::Debug,
    fs::{self, File},
    io::Write,
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[allow(dead_code, reason = "the session tests use all of it")]
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;

const DEADLINE: Duration = Duration::from_secs(20);
const LINES_OF_A_LOG: usize = 120;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "target/debug/clip-daemon")]
    binary: PathBuf,
    #[arg(long, default_value = "target/debug/examples/acceptance-offer")]
    offer: PathBuf,
    /// Installed package prefix: checks its files too, and takes its daemon for `--binary`.
    #[arg(long)]
    package: Option<PathBuf>,
    /// Nest only the test compositor on the current Wayland display.
    #[arg(long)]
    nested: bool,
    #[arg(long)]
    keep: bool,
}

pub fn inspect_package(root: &Path) -> Result<PathBuf> {
    let binary = root.join("bin/clip-daemon");
    ensure!(binary.is_file(), "missing {}", binary.display());
    let units = root.join("share/systemd/user");
    let names = fs::read_dir(&units)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        names == ["clip-daemon.service"],
        "package must install exactly one unit: {names:?}"
    );
    let unit = fs::read_to_string(units.join("clip-daemon.service"))?;
    // A file there would start a second daemon by a name that nobody owns any more.
    ensure!(
        !root.join("share/dbus-1").exists(),
        "the daemon has no name on the bus"
    );
    // The Ringboard cutover is complete: no unit line may name it any more.
    ensure!(
        !unit.to_lowercase().contains("ringboard"),
        "obsolete Ringboard reference"
    );
    ensure!(!unit.contains("@out@"), "unrendered package");
    ensure!(
        !unit.contains("[DEFAULT]"),
        "unit commands cannot inherit defaults"
    );
    ensure!(
        unit.lines()
            .any(|line| line == format!("ExecStart={} daemon", binary.display())),
        "unit selects wrong binary"
    );
    ensure!(
        unit.lines().any(|line| line == "Type=simple") && !unit.contains("BusName"),
        "the unit waits for a name on the bus"
    );
    // An end without a failure stays an end. After one with a failure the unit never gives up,
    // and waits longer each time.
    let (head, service) = unit.split_once("[Service]\n").context("no [Service]")?;
    let says = |section: &str, name: &str| -> Vec<String> {
        let lines = section.lines().filter(|line| line.starts_with(name));
        lines.map(str::to_owned).collect()
    };
    ensure!(
        says(head, "StartLimit") == ["StartLimitIntervalSec=0"],
        "the unit gives up"
    );
    ensure!(
        says(service, "NotifyAccess") == ["NotifyAccess=main"],
        "systemd does not hear of a healthy minute"
    );
    ensure!(
        says(service, "Restart")
            == [
                "Restart=on-failure",
                "RestartSec=2",
                "RestartSteps=4",
                "RestartMaxDelaySec=30"
            ],
        "the unit does not wait longer each time"
    );
    Ok(binary)
}

fn tool(name: &str) -> Result<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .with_context(|| format!("required tool {name} is unavailable; enter the dev shell"))
}

// Each long-lived process has a private process group. Never reap the leader before
// group cleanup: retaining it prevents PID reuse from authorizing a foreign signal.
struct Process {
    child: Child,
    kill: PathBuf,
}
impl Process {
    fn signal(&self, signal: &str) {
        let _ = Command::new(&self.kill)
            .args([signal, "--", &format!("-{}", self.child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    fn graceful(mut self) -> Result<()> {
        self.signal("-TERM");
        // Shutdown gets its full service deadline; no reaping before group cleanup.
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let stat = fs::read_to_string(format!("/proc/{}/stat", self.child.id()))?;
            if stat
                .rsplit_once(") ")
                .is_some_and(|(_, tail)| tail.starts_with('Z'))
            {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "daemon did not shut down within 30 seconds"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        self.signal("-KILL");
        let status = self.child.wait()?;
        // Drop must not signal a reaped PID.
        self.kill = PathBuf::new();
        ensure!(status.success(), "daemon shutdown failed: {status}");
        Ok(())
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !self.kill.as_os_str().is_empty() {
            self.signal("-KILL");
            let _ = self.child.wait();
        }
    }
}

struct Sandbox {
    root: PathBuf,
    env: BTreeMap<String, String>,
    kill: PathBuf,
    timeout: PathBuf,
}
impl Sandbox {
    fn new(root: PathBuf) -> Result<Self> {
        let mut env = BTreeMap::new();
        for (key, dir) in [
            ("HOME", "home"),
            ("XDG_RUNTIME_DIR", "r"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_DIRS", "share"),
            ("XDG_CONFIG_DIRS", "etc"),
            ("TMPDIR", "tmp"),
        ] {
            let path = root.join(dir);
            fs::create_dir_all(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            env.insert(key.into(), path.to_string_lossy().into_owned());
        }
        // Executable search is the only inherited environment setting. In particular
        // no host bus, socket, service manager, preload or clipboard variables survive.
        env.insert("PATH".into(), std::env::var("PATH")?);
        env.insert("LANG".into(), "C.UTF-8".into());
        env.insert("RUST_LOG".into(), "clip_daemon=info".into());
        Ok(Self {
            root,
            env,
            kill: tool("kill")?,
            timeout: tool("timeout")?,
        })
    }
    fn command(&self, binary: &Path) -> Command {
        let mut command = Command::new(binary);
        command
            .env_clear()
            .envs(&self.env)
            .current_dir(&self.root)
            .stdin(Stdio::null());
        command
    }
    fn spawn(
        &self,
        name: &str,
        binary: &Path,
        args: &[&str],
        input: Option<&[u8]>,
    ) -> Result<Process> {
        let log = File::create(self.root.join(format!("{name}.log")))?;
        let mut command = self.command(binary);
        command
            .args(args)
            .process_group(0)
            .stdout(log.try_clone()?)
            .stderr(log);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut process = Process {
            child: command.spawn().with_context(|| format!("start {name}"))?,
            kill: self.kill.clone(),
        };
        if let Some(input) = input {
            process.child.stdin.take().unwrap().write_all(input)?;
        }
        Ok(process)
    }
    fn run(&self, binary: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        // Fixtures are small. File-backed output and input cannot deadlock on pipe
        // capacity; timeout bounds even clients that wait for a missing selection.
        let input_path = self.root.join("command.stdin");
        fs::write(&input_path, input)?;
        let output_path = self.root.join("command.stdout");
        let error_path = self.root.join("command.stderr");
        let status = self
            .command(&self.timeout)
            .args(["--kill-after=2", "20"])
            .arg(binary)
            .args(args)
            .stdin(File::open(input_path)?)
            .stdout(File::create(&output_path)?)
            .stderr(File::create(&error_path)?)
            .status()?;
        ensure!(
            status.success(),
            "{} failed ({status}); see {}",
            binary.display(),
            error_path.display()
        );
        Ok(fs::read(output_path)?)
    }
}

async fn wait_socket(path: &Path) -> Result<()> {
    let end = Instant::now() + DEADLINE;
    while !fs::metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
        ensure!(
            Instant::now() < end,
            "socket {} not ready; inspect private logs",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    Ok(())
}

/// A connection to the daemon of this sandbox. Nothing else can have made its socket.
struct Api(peer::Peer<ClipDaemon>);
impl Api {
    async fn connect(sandbox: &Sandbox) -> Result<Self> {
        let socket = sandbox.root.join("r").join(ClipDaemon::SOCKET);
        let socket = socket.with_extension("sock");
        let end = Instant::now() + DEADLINE;
        loop {
            match peer::Peer::open(ClipDaemon, &socket).await {
                Ok(peer) => return Ok(Self(peer)),
                Err(error) => ensure!(Instant::now() < end, "daemon does not listen: {error:#}"),
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    async fn call<C: CallTo<ClipDaemon>>(&mut self, params: &C::Params) -> Result<C::Result>
    where
        C::Refused: Debug,
    {
        let answer = self.0.call::<C>(params).await?;
        answer.map_err(|refused| anyhow!("{} failed: {refused:?}", C::NAME))
    }
    async fn history(&mut self, query: &str) -> Result<History> {
        let params = QueryParams {
            query: query.into(),
            limit: 200,
            ..QueryParams::default()
        };
        let end = Instant::now() + DEADLINE;
        loop {
            match self.0.call::<HistoryQuery>(&params).await? {
                Ok(history) => return Ok(history),
                // Capture can invalidate a read snapshot. Retry only this side-effect-free
                // query, never a mutation/publication whose commit may already have won.
                Err(Refused::Said(NoPage::CursorOver)) if Instant::now() < end => {}
                Err(refused) => bail!("history query failed: {refused:?}"),
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    async fn entries(&mut self) -> Result<Vec<EntrySummary>> {
        Ok(self.history("").await?.entries)
    }
    async fn entry(&mut self, preview: &str) -> Result<EntrySummary> {
        self.found("synthetic capture", |entry| entry.preview == preview)
            .await
    }
    /// Waits for an entry that fits.
    async fn found(
        &mut self,
        what: &str,
        fits: impl Fn(&EntrySummary) -> bool,
    ) -> Result<EntrySummary> {
        let end = Instant::now() + DEADLINE;
        loop {
            if let Some(entry) = self.entries().await?.into_iter().find(&fits) {
                return Ok(entry);
            }
            ensure!(Instant::now() < end, "{what} not visible");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    /// What is on the clipboard may change meanwhile, and so which entry is the current one.
    async fn unchanged(&mut self, before: &[EntrySummary]) -> Result<()> {
        let recorded = |entries: Vec<EntrySummary>| {
            let none_current = entries.into_iter().map(|entry| EntrySummary {
                current: false,
                ..entry
            });
            none_current.collect::<Vec<_>>()
        };
        let before = recorded(before.to_vec());
        // Multiple samples, rather than an immediate read that could miss a late write.
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let now = recorded(self.entries().await?);
            ensure!(
                now == before,
                "excluded selection changed history from {before:#?} to {now:#?}"
            );
        }
        Ok(())
    }
    async fn pause(&mut self, paused: bool, private_mode: bool) -> Result<()> {
        self.call::<SetPaused>(&PauseParams {
            paused,
            private_mode,
        })
        .await?;
        let capture = self.call::<GetSettings>(&()).await?.capture;
        ensure!(
            capture.verified && capture.paused == Some(paused),
            "unverified capture barrier: {capture:?}"
        );
        Ok(())
    }
    async fn action(
        &mut self,
        entry: &EntrySummary,
        action: EntryAction,
    ) -> Result<OperationResult> {
        self.call::<Action>(&ActionParams::of(&entry.id, entry.revision, action))
            .await
    }
}

// Discover only beneath the disposable runtime directory, never `hyprctl instances`
// on the user's runtime. The daemon inherits this exact instance for session paste.
async fn connect_hyprland(sandbox: &mut Sandbox) -> Result<()> {
    let end = Instant::now() + DEADLINE;
    loop {
        if let Ok(entries) = fs::read_dir(sandbox.root.join("r/hypr")) {
            for entry in entries.flatten() {
                if fs::metadata(entry.path().join(".socket.sock"))
                    .is_ok_and(|m| m.file_type().is_socket())
                {
                    sandbox.env.insert(
                        "HYPRLAND_INSTANCE_SIGNATURE".into(),
                        entry.file_name().to_string_lossy().into_owned(),
                    );
                    return Ok(());
                }
            }
        }
        ensure!(Instant::now() < end, "private Hyprland IPC not ready");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// Without a keyboard the compositor pastes nowhere. A headless one has none, and a nested one
/// may lose that of its parent while it starts, for good. So it gets one of its own, as long
/// as the process runs.
async fn give_keyboard(sandbox: &Sandbox) -> Result<Process> {
    #[derive(Deserialize)]
    struct Devices {
        keyboards: Vec<Keyboard>,
    }
    #[derive(Deserialize)]
    struct Keyboard {
        name: String,
    }
    // It has just the keys that it is to press: those that are sent in this rehearsal. It never
    // presses them itself, because it waits for a day before the first.
    let keys = ["-s", "86400000", "-k", "v", "-k", "Return", "-k", "Escape"];
    let keyboard = sandbox.spawn("keyboard", &tool("wtype")?, &keys, None)?;
    let begun = Instant::now();
    loop {
        let devices: Devices = hyprland(sandbox, "devices")?;
        if devices.keyboards.iter().any(|it| it.name.contains("wtype")) {
            return Ok(keyboard);
        }
        ensure!(
            begun.elapsed() < DEADLINE,
            "the compositor lists no keyboard after {} seconds",
            DEADLINE.as_secs()
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// What the compositor says of its keyboards and windows at the end, while it still runs.
struct LastWords(Vec<Command>);

impl LastWords {
    fn of(sandbox: &Sandbox) -> Result<Self> {
        let hyprctl = tool("hyprctl")?;
        let log = File::create(sandbox.root.join("last-words.log"))?;
        let ask = |what: &str| {
            let mut command = sandbox.command(&sandbox.timeout);
            command.arg("5").arg(&hyprctl).arg(what);
            command.stdout(log.try_clone()?).stderr(log.try_clone()?);
            Ok(command)
        };
        ["devices", "clients", "activewindow"]
            .map(ask)
            .into_iter()
            .collect::<Result<_>>()
            .map(Self)
    }
}

impl Drop for LastWords {
    fn drop(&mut self) {
        for command in &mut self.0 {
            let _ = command.status();
        }
    }
}

/// The end of every log, for whoever has only what this program prints.
fn print_logs(root: &Path) -> Result<()> {
    let mut logs = fs::read_dir(root)?
        .map(|it| Ok(it?.path()))
        .collect::<Result<Vec<_>>>()?;
    logs.retain(|it| it.extension().is_some_and(|it| it == "log"));
    logs.sort();
    for log in logs {
        let text = String::from_utf8_lossy(&fs::read(&log)?).into_owned();
        let lines: Vec<_> = text.lines().collect();
        let end = &lines[lines.len().saturating_sub(LINES_OF_A_LOG)..];
        eprintln!(
            "--- {} of {} lines of {}",
            end.len(),
            lines.len(),
            log.display()
        );
        end.iter().for_each(|line| eprintln!("{line}"));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Monitor {
    name: String,
    x: i32,
    y: i32,
    width: u32,
    scale: f64,
}

#[derive(Debug, Deserialize)]
struct Window {
    address: String,
    class: String,
    title: String,
    mapped: bool,
    visible: bool,
    monitor: i64,
}

/// The window with the keyboard. Without one the answer is an empty object.
#[derive(Deserialize)]
struct ActiveWindow {
    address: Option<String>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
fn hyprland<T: DeserializeOwned>(sandbox: &Sandbox, query: &str) -> Result<T> {
    let answer = sandbox.run(&tool("hyprctl")?, &["-j", query], &[])?;
    Ok(serde_json::from_slice(&answer)?)
}

async fn prepare_output(sandbox: &Sandbox) -> Result<()> {
    // A nested Wayland socket may exist before its parent-backed output is usable.
    // Give native UI fixtures a deterministic output, independent of host focus,
    // minimization and configure timing. This is still the real private compositor.
    let output = sandbox.run(
        &tool("hyprctl")?,
        &["output", "create", "headless", "CLIP-ACCEPTANCE"],
        &[],
    )?;
    ensure!(
        output.trim_ascii() == b"ok",
        "create private output: {}",
        String::from_utf8_lossy(&output)
    );
    let end = Instant::now() + DEADLINE;
    loop {
        let monitors: Vec<Monitor> = hyprland(sandbox, "monitors")?;
        if monitors
            .iter()
            .any(|m| m.name == "CLIP-ACCEPTANCE" && m.width > 0)
        {
            // Parent-backed outputs can asynchronously resize or steal the
            // private seat's focus. Keep only the deterministic virtual output.
            for monitor in &monitors {
                if monitor.name != "CLIP-ACCEPTANCE" {
                    let response = sandbox.run(
                        &tool("hyprctl")?,
                        &["keyword", "monitor", &format!("{},disable", monitor.name)],
                        &[],
                    )?;
                    ensure!(
                        response.trim_ascii() == b"ok",
                        "disable private parent output failed"
                    );
                }
            }
            dispatch(sandbox, "focusmonitor", "CLIP-ACCEPTANCE")?;
            fs::write(
                sandbox.root.join("monitors.txt"),
                sandbox.run(&tool("hyprctl")?, &["monitors"], &[])?,
            )?;
            return Ok(());
        }
        ensure!(
            Instant::now() < end,
            "private UI output did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

fn dispatch(sandbox: &Sandbox, dispatcher: &str, argument: &str) -> Result<()> {
    let output = sandbox.run(&tool("hyprctl")?, &["dispatch", dispatcher, argument], &[])?;
    ensure!(
        output.trim_ascii() == b"ok",
        "Hyprland {dispatcher}: {}",
        String::from_utf8_lossy(&output)
    );
    Ok(())
}

async fn window(sandbox: &Sandbox, title: Option<&str>) -> Result<Window> {
    let end = Instant::now() + DEADLINE;
    loop {
        let windows: Vec<Window> = hyprland(sandbox, "clients")?;
        let wanted = windows.into_iter().find(|window| {
            window.mapped
                && window.visible
                && window.monitor >= 0
                && title.map_or_else(
                    || window.class.to_lowercase().contains("satty"),
                    |title| window.title == title,
                )
        });
        if let Some(window) = wanted {
            return Ok(window);
        }
        ensure!(
            Instant::now() < end,
            "fixture window {title:?} did not appear"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn focus(sandbox: &Sandbox, window: &Window) -> Result<()> {
    let address = &window.address;
    dispatch(sandbox, "focuswindow", &format!("address:{address}"))?;
    let end = Instant::now() + DEADLINE;
    while hyprland::<ActiveWindow>(sandbox, "activewindow")?
        .address
        .as_ref()
        != Some(address)
    {
        ensure!(Instant::now() < end, "fixture window did not acquire focus");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    Ok(())
}

async fn targeted_paste(sandbox: &mut Sandbox, api: &mut Api, entry: &EntrySummary) -> Result<()> {
    let quickshell = tool("quickshell")?;
    let spawn_target = |sandbox: &mut Sandbox, name: &str| -> Result<Process> {
        let fixture = sandbox.root.join(format!("{name}.qml"));
        fs::write(&fixture, include_str!("../test_support/paste-target.qml"))?;
        sandbox
            .env
            .insert("CLIP_ACCEPTANCE_TITLE".into(), name.into());
        sandbox.env.insert(
            "CLIP_ACCEPTANCE_RECEIVED".into(),
            sandbox.root.join(name).to_string_lossy().into(),
        );
        sandbox.spawn(
            name,
            &quickshell,
            &["--path", fixture.to_str().unwrap()],
            None,
        )
    };
    let target = spawn_target(sandbox, "paste-target")?;
    let recipient = window(sandbox, Some("paste-target")).await?;
    focus(sandbox, &recipient).await?;
    let session = api.call::<SessionBegin>(&()).await?;
    ensure!(
        session.target_available,
        "no private paste target: {session:?}"
    );
    let decoy = spawn_target(sandbox, "paste-decoy")?;
    let other = window(sandbox, Some("paste-decoy")).await?;
    focus(sandbox, &other).await?;
    // Refresh after publication echoes/window setup, before the one-shot mutation.
    // Never retry an action whose clipboard/session side effects may have won.
    let refreshed = api.entry(&entry.preview).await?;
    ensure!(refreshed.id == entry.id, "paste entry identity changed");
    let prepared = api
        .call::<Action>(&ActionParams {
            session_id: Some(session.id.clone()),
            ..ActionParams::of(&refreshed.id, refreshed.revision, EntryAction::Paste)
        })
        .await?;
    ensure!(
        prepared.status == OperationStatus::PastePrepared,
        "paste not armed: {prepared:?}"
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    for name in ["paste-target", "paste-decoy"] {
        ensure!(
            fs::read(sandbox.root.join(name))
                .unwrap_or_default()
                .is_empty(),
            "paste injected before hidden handshake"
        );
    }
    let params = SessionParams {
        session_id: session.id.clone(),
    };
    let hidden = api.call::<SessionHidden>(&params).await?;
    let finished = api.call::<SessionWait>(&params).await?;
    fs::write(
        sandbox.root.join("paste-receipt.txt"),
        format!(
            "{session:#?}\n{prepared:#?}\n{hidden:#?}\n{finished:#?}\n{recipient:#?}\n{other:#?}\n"
        ),
    )?;
    let end = Instant::now() + DEADLINE;
    let expected = entry.preview.as_bytes();
    while fs::read(sandbox.root.join("paste-target")).unwrap_or_default() != expected {
        ensure!(
            Instant::now() < end,
            "target did not receive exact paste bytes"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    ensure!(
        api.0.call::<SessionHidden>(&params).await?.is_err(),
        "hidden handshake replay accepted"
    );
    api.call::<SessionEnd>(&params).await?;
    tokio::time::sleep(Duration::from_millis(800)).await;
    ensure!(
        fs::read(sandbox.root.join("paste-target"))? == expected,
        "paste replayed"
    );
    ensure!(
        fs::read(sandbox.root.join("paste-decoy"))
            .unwrap_or_default()
            .is_empty(),
        "paste reached the wrong window"
    );
    drop(decoy);
    drop(target);
    sandbox.env.remove("CLIP_ACCEPTANCE_TITLE");
    sandbox.env.remove("CLIP_ACCEPTANCE_RECEIVED");
    println!(
        "PASS targeted QML paste: hidden barrier, original-window handoff, exact bytes, no replay/decoy input"
    );
    Ok(())
}

async fn annotation(sandbox: &Sandbox, api: &mut Api, paste: &Path, original: &[u8]) -> Result<()> {
    tool("satty")?;
    let mut selected = api
        .found("image entry", |entry| entry.kind == EntryKind::Image)
        .await?;
    for mode in ["save", "escape", "cancel"] {
        let before = api.entries().await?;
        selected = before
            .iter()
            .find(|entry| entry.id == selected.id)
            .context("annotation entry disappeared")?
            .clone();
        let clipboard = sandbox.run(paste, &["--type", "image/png"], &[])?;
        let started = api.action(&selected, EntryAction::Annotate).await?;
        ensure!(
            started.status == OperationStatus::Started,
            "annotation did not start: {started:?}"
        );
        let operation = OperationParams {
            operation_id: started.id,
        };
        let editor = window(sandbox, None).await?;
        focus(sandbox, &editor).await?;
        // Mapping precedes GTK's first rendered frame/input readiness. Allow the
        // software renderer to settle, then reassert focus immediately before the
        // one-shot shortcut (never retry an ambiguous save/cancel input).
        tokio::time::sleep(Duration::from_millis(1500)).await;
        focus(sandbox, &editor).await?;
        if mode == "cancel" {
            // An editor that is over already would be refused.
            api.call::<CancelOperation>(&operation).await?;
        } else {
            let key = if mode == "save" { "Return" } else { "Escape" };
            dispatch(
                sandbox,
                "sendshortcut",
                &format!(",{key},address:{}", editor.address),
            )?;
        }
        let end = Instant::now() + DEADLINE;
        let terminal = loop {
            let now = api.call::<StatusOf>(&operation).await?;
            if now.status.is_over() {
                break now;
            }
            ensure!(
                Instant::now() < end,
                "Satty {mode} did not terminate: {now:?}"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        };
        fs::write(
            sandbox.root.join(format!("satty-{mode}-receipt.txt")),
            format!("{terminal:#?}\n"),
        )?;
        while hyprland::<Vec<Window>>(sandbox, "clients")?
            .iter()
            .any(|window| window.address == editor.address)
        {
            ensure!(Instant::now() < end, "Satty {mode} left its window running");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        if mode == "save" {
            ensure!(
                terminal.status == OperationStatus::Completed && terminal.warning.is_none(),
                "Satty save failed: {terminal:?}"
            );
            let saved = api.entries().await?;
            let saved = saved
                .into_iter()
                .find(|entry| entry.id == selected.id)
                .context("annotation lost stable identity")?;
            ensure!(
                saved.revision != selected.revision,
                "annotation did not advance revision"
            );
            let bytes = sandbox.run(paste, &["--type", "image/png"], &[])?;
            ensure!(
                image::load_from_memory(&bytes)?.to_rgba8()
                    == image::load_from_memory(original)?.to_rgba8(),
                "Satty save changed unedited pixels"
            );
            fs::write(sandbox.root.join("satty-saved.png"), &bytes)?;
            api.action(&saved, EntryAction::Copy).await?;
            ensure!(
                sandbox.run(paste, &["--type", "image/png"], &[])? == bytes,
                "stored annotation differs from published bytes"
            );
            selected = saved;
        } else {
            let expected = if mode == "cancel" {
                OperationStatus::Cancelled
            } else {
                OperationStatus::Failed
            };
            ensure!(
                terminal.status == expected && terminal.message.contains("cancelled"),
                "unexpected cancellation receipt: {terminal:?}"
            );
            api.unchanged(&before).await?;
            ensure!(
                sandbox.run(paste, &["--type", "image/png"], &[])? == clipboard,
                "cancelled editor changed clipboard bytes"
            );
        }
        println!(
            "PASS real Satty {mode}: terminal receipt, editor exit, clipboard/history integrity"
        );
    }
    Ok(())
}

async fn rehearse(args: &Args, sandbox: &mut Sandbox) -> Result<()> {
    let binary = fs::canonicalize(if let Some(package) = &args.package {
        inspect_package(&fs::canonicalize(package)?)?
    } else {
        args.binary.clone()
    })?;
    let offer = fs::canonicalize(&args.offer)?;
    let compositor_binary = tool("Hyprland")?;
    let copy = tool("wl-copy")?;
    let paste = tool("wl-paste")?;
    // Nothing is set but that it tells what it does, so that a failure shows its cause. It
    // chooses its default output mode, and no generated Lua configuration or executable
    // scripts are needed.
    let config = sandbox.root.join("hyprland.conf");
    let tells = "debug:disable_logs = false\ndebug:enable_stdout_logs = true\n";
    fs::write(&config, tells)?;
    sandbox
        .env
        .insert("AQ_DRM_DEVICES".into(), "/dev/null".into());
    sandbox
        .env
        .insert("LIBGL_ALWAYS_SOFTWARE".into(), "1".into());
    let parent = if args.nested {
        let display = PathBuf::from(
            std::env::var("WAYLAND_DISPLAY")
                .context("--nested requires a parent Wayland display")?,
        );
        Some(if display.is_absolute() {
            display
        } else {
            PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?).join(display)
        })
    } else {
        None
    };
    if let Some(parent) = &parent {
        sandbox
            .env
            .insert("WAYLAND_DISPLAY".into(), parent.to_string_lossy().into());
    } else {
        sandbox.env.insert("AQ_BACKEND".into(), "headless".into());
    }
    let compositor_args = ["--config", config.to_str().unwrap()];
    let compositor = sandbox.spawn("compositor", &compositor_binary, &compositor_args, None)?;
    let end = Instant::now() + DEADLINE;
    let socket = loop {
        if let Some(socket) = fs::read_dir(sandbox.root.join("r"))?
            .filter_map(Result::ok)
            .find(|entry| {
                entry.file_name().to_string_lossy().starts_with("wayland-")
                    && entry.file_type().is_ok_and(|kind| kind.is_socket())
            })
        {
            break socket.path();
        }
        ensure!(
            Instant::now() < end,
            "compositor socket not ready; inspect private logs"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    let display = socket.file_name().unwrap().to_string_lossy().into_owned();
    sandbox
        .env
        .insert("WAYLAND_DISPLAY".into(), display.clone());

    connect_hyprland(sandbox).await?;
    let _last_words = LastWords::of(sandbox)?;
    let _keyboard = give_keyboard(sandbox).await?;
    prepare_output(sandbox).await?;
    sandbox
        .env
        .insert("QT_QPA_PLATFORM".into(), "wayland".into());
    sandbox.env.insert("GDK_BACKEND".into(), "wayland".into());
    // Keep native GTK fixtures independent of host GPU/Vulkan initialization and
    // accessibility services, which are deliberately absent from the private bus.
    sandbox.env.insert("GSK_RENDERER".into(), "cairo".into());
    sandbox.env.insert("GTK_A11Y".into(), "none".into());

    // What GTK asks for on a bus is asked for on one without any service, and never on the
    // host's. The daemon itself has no name there.
    let bus_path = sandbox.root.join("r/bus");
    let bus_config = sandbox.root.join("bus.conf");
    fs::write(
        &bus_config,
        format!(
            "<busconfig><type>session</type><listen>unix:path={}</listen><policy context=\"default\"><allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>",
            bus_path.display(),
        ),
    )?;
    sandbox.env.insert(
        "DBUS_SESSION_BUS_ADDRESS".into(),
        format!("unix:path={}", bus_path.display()),
    );
    let _bus = sandbox.spawn(
        "bus",
        &tool("dbus-daemon")?,
        &["--nofork", "--config-file", bus_config.to_str().unwrap()],
        None,
    )?;
    wait_socket(&bus_path).await?;
    let mut daemon = sandbox.spawn("daemon", &binary, &["daemon"], None)?;
    let mut api = Api::connect(sandbox).await?;
    ensure!(
        api.entries().await?.is_empty(),
        "refusing nonempty initial history"
    );
    let initial = api.call::<GetSettings>(&()).await?;
    ensure!(
        initial.capture.desired_paused,
        "missing intent must start paused"
    );
    api.pause(false, false).await?;
    api.call::<UpdateSettings>(&SettingsUpdate {
        max_entry_bytes: Some(65536),
        ..SettingsUpdate::default()
    })
    .await?;
    println!("PASS isolated empty store, fail-closed defaults and direct policy update");

    let started = Instant::now();
    let _producer = sandbox.spawn(
        "external-copy",
        &copy,
        &["--foreground", "--type", "text/plain"],
        Some(b"acceptance orchard"),
    )?;
    let entry = api.entry("acceptance orchard").await?;
    println!(
        "PASS external capture ({} ms)",
        started.elapsed().as_millis()
    );
    ensure!(
        api.history("orchard").await?.total == 1,
        "the search missed captured text"
    );
    api.action(&entry, EntryAction::Favorite).await?;
    let favorite = api.entry("acceptance orchard").await?;
    ensure!(favorite.favorite, "favorite did not persist");
    let lease = api
        .call::<EditBegin>(&EntryParams {
            entry_id: favorite.id.clone(),
            revision: Some(favorite.revision),
        })
        .await?;
    api.call::<EditCommit>(&EditCommitParams {
        edit_id: lease.id,
        value: Secret::new("acceptance edited orchard".into()),
        paste_session_id: None,
    })
    .await?;
    let edited = api.entry("acceptance edited orchard").await?;
    ensure!(
        edited.id == entry.id && edited.favorite && edited.revision != favorite.revision,
        "edit lost identity/favorite/revision"
    );
    api.action(&edited, EntryAction::Copy).await?;
    ensure!(
        sandbox.run(&paste, &["--no-newline", "--type", "text/plain"], &[])?
            == b"acceptance edited orchard",
        "copy bytes changed"
    );
    let before = api.entries().await?;
    api.unchanged(&before).await?;
    println!("PASS query, favorite, edit, exact copy and echo exclusion");
    targeted_paste(sandbox, &mut api, &edited).await?;

    sandbox.run(
        &binary,
        &["publish", "--mime", "text/plain"],
        b"acceptance cli publication",
    )?;
    api.entry("acceptance cli publication").await?;
    println!("PASS binary publish");

    let before = api.entries().await?;
    api.pause(true, false).await?;
    let _paused = sandbox.spawn(
        "paused-copy",
        &copy,
        &["--foreground", "--type", "text/plain"],
        Some(b"excluded paused selection"),
    )?;
    api.unchanged(&before).await?;
    api.pause(false, false).await?;
    api.unchanged(&before).await?;
    api.pause(true, true).await?;
    let _private = sandbox.spawn(
        "private-copy",
        &copy,
        &["--foreground", "--type", "text/plain"],
        Some(b"excluded private selection"),
    )?;
    api.unchanged(&before).await?;
    // Persist private intent across a graceful checkpoint/restart with selection held.
    drop(api);
    daemon.graceful()?;
    daemon = sandbox.spawn("daemon-restarted", &binary, &["daemon"], None)?;
    api = Api::connect(sandbox).await?;
    ensure!(
        api.call::<GetSettings>(&()).await?.capture.private_mode,
        "private intent lost on restart"
    );
    api.unchanged(&before).await?;
    println!("PASS graceful restart durability and persisted private startup");
    api.pause(false, false).await?;
    api.unchanged(&before).await?;
    let _secret = sandbox.spawn(
        "sensitive-offer",
        &offer,
        &["--sensitive"],
        Some(b"excluded sensitive offer"),
    )?;
    let end = Instant::now() + DEADLINE;
    while !String::from_utf8(sandbox.run(&paste, &["--list-types"], &[])?)?
        .contains("x-kde-passwordManagerHint")
    {
        ensure!(Instant::now() < end, "sensitive producer not selected");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    api.unchanged(&before).await?;
    api.call::<PublishSensitive>(&SensitiveTextParams {
        text: Secret::new("excluded sensitive API".into()),
        expiry_seconds: 30,
    })
    .await?;
    ensure!(
        sandbox.run(&paste, &["--no-newline", "--type", "text/plain"], &[])?
            == b"excluded sensitive API",
        "sensitive publication missing"
    );
    api.unchanged(&before).await?;
    println!("PASS pause/private barriers, resume skip and sensitive offer/API exclusion");

    let path = sandbox.root.join("fixture.txt");
    fs::write(&path, "synthetic fixture")?;
    api.call::<PublishFiles>(&FileSelection {
        operation: FileSelectionOperation::Cut,
        paths: vec![FilePath::new(path.clone())],
    })
    .await?;
    let uri = format!("{}\r\n", url::Url::from_file_path(&path).unwrap());
    ensure!(
        sandbox.run(&paste, &["--no-newline", "--type", "text/uri-list"], &[])? == uri.as_bytes(),
        "URI MIME mismatch"
    );
    ensure!(
        sandbox.run(
            &paste,
            &["--no-newline", "--type", "x-special/gnome-copied-files"],
            &[]
        )? == format!("cut\n{uri}").as_bytes(),
        "cut MIME mismatch"
    );
    println!("PASS file publication MIME aliases");

    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(320, 240).write_to(&mut png, image::ImageFormat::Png)?;
    let png = png.into_inner();
    sandbox.run(&binary, &["publish", "--mime", "image/png"], &png)?;
    ensure!(
        sandbox.run(&paste, &["--type", "image/png"], &[])? == png,
        "image publication bytes changed"
    );
    annotation(sandbox, &mut api, &paste, &png).await?;
    let before = api.entries().await?;
    let _primary = sandbox.spawn(
        "primary-copy",
        &copy,
        &["--foreground", "--primary", "--type", "text/plain"],
        Some(b"excluded primary selection"),
    )?;
    api.unchanged(&before).await?;
    let _oversize = sandbox.spawn(
        "oversize-copy",
        &copy,
        &["--foreground", "--type", "application/octet-stream"],
        Some(&vec![42; 65537]),
    )?;
    api.unchanged(&before).await?;
    let _boundary = sandbox.spawn(
        "boundary-copy",
        &copy,
        &["--foreground", "--type", "application/octet-stream"],
        Some(&vec![42; 65536]),
    )?;
    api.found("an entry of exactly the policy limit", |entry| {
        entry.byte_size == 65536
    })
    .await?;
    println!("PASS image bytes, primary exclusion and exact capture size boundary");

    let monitors: Vec<Monitor> = hyprland(sandbox, "monitors")?;
    let monitor = monitors
        .iter()
        .find(|monitor| monitor.name == "CLIP-ACCEPTANCE")
        .context("private screenshot output")?;
    let capture = api
        .call::<Screenshot>(&ScreenshotRegion {
            x: monitor.x,
            y: monitor.y,
            width: 64,
            height: 64,
        })
        .await?;
    ensure!(capture.status == OperationStatus::Completed, "{capture:?}");
    let screenshot = sandbox.run(&paste, &["--type", "image/png"], &[])?;
    let decoded = image::load_from_memory(&screenshot)?;
    // Region coordinates are logical pixels; grim defaults to the largest
    // output scale (the isolated compositor may inherit a HiDPI default).
    let scale = monitors
        .iter()
        .map(|monitor| monitor.scale)
        .fold(1.0_f64, f64::max);
    let edge = (64.0 * scale).round() as u32;
    ensure!(
        decoded.width() == edge && decoded.height() == edge,
        "wrong capture dimensions: {}x{} vs {edge}",
        decoded.width(),
        decoded.height()
    );
    let captured = api.entries().await?;
    let captured = captured
        .iter()
        .find(|entry| entry.current && entry.kind == EntryKind::Image)
        .context("screenshot not stored as current image")?;
    api.action(captured, EntryAction::Copy).await?;
    ensure!(
        sandbox.run(&paste, &["--type", "image/png"], &[])? == screenshot,
        "stored screenshot differs from publication"
    );
    println!("PASS real grim screenshot, dimensions and exact SQL restoration");

    let selected = api.entry("acceptance edited orchard").await?;
    api.action(&selected, EntryAction::Delete).await?;
    ensure!(
        api.history("orchard").await?.total == 0,
        "a deleted entry is still found"
    );
    drop(api);
    daemon.graceful()?;
    daemon = sandbox.spawn("daemon-delete-restarted", &binary, &["daemon"], None)?;
    api = Api::connect(sandbox).await?;
    ensure!(
        api.history("orchard").await?.total == 0,
        "deleted entry returned after restart"
    );
    api.entry("acceptance cli publication").await?;
    println!("PASS durable deletion and surviving new history");

    drop(compositor);
    let end = Instant::now() + DEADLINE;
    while api.call::<GetSettings>(&()).await?.capture.verified {
        ensure!(
            Instant::now() < end,
            "compositor loss not reflected in health"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if let Some(parent) = parent {
        sandbox
            .env
            .insert("WAYLAND_DISPLAY".into(), parent.to_string_lossy().into());
    } else {
        sandbox.env.remove("WAYLAND_DISPLAY");
    }
    let _reconnected = sandbox.spawn(
        "compositor-reconnected",
        &compositor_binary,
        &compositor_args,
        None,
    )?;
    wait_socket(&socket).await?;
    sandbox.env.insert("WAYLAND_DISPLAY".into(), display);
    let end = Instant::now() + DEADLINE;
    while !api.call::<GetSettings>(&()).await?.capture.verified {
        ensure!(
            Instant::now() < end,
            "capture did not recover after compositor reconnect"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _after = sandbox.spawn(
        "after-reconnect",
        &copy,
        &["--foreground", "--type", "text/plain"],
        Some(b"acceptance reconnected"),
    )?;
    api.entry("acceptance reconnected").await?;
    println!("PASS compositor health and reconnect capture");
    let selected = api.entry("acceptance reconnected").await?;
    let edit = api
        .call::<EditBegin>(&EntryParams {
            entry_id: selected.id,
            revision: Some(selected.revision),
        })
        .await?;
    let challenge = api.call::<WipePrepare>(&()).await?;
    api.call::<WipeCommit>(&WipeParams {
        challenge_id: challenge.id,
        response: challenge.confirmation,
    })
    .await?;
    let late = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new("must not resurrect wiped entry".into()),
        paste_session_id: None,
    };
    ensure!(
        api.0.call::<EditCommit>(&late).await?.is_err(),
        "wipe did not fence editor lease"
    );
    api.unchanged(&[]).await?;
    ensure!(path.is_file(), "wipe deleted a user-owned copied file");
    println!("PASS wipe, editor fence, no selection replay and user file preservation");
    daemon.graceful()?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let directory = tempfile::Builder::new()
        .prefix("clip-at-")
        .tempdir_in("/tmp")?;
    let mut sandbox = Sandbox::new(directory.path().into())?;
    let result = rehearse(&args, &mut sandbox).await;
    if args.keep || result.is_err() {
        eprintln!(
            "Private synthetic fixtures/logs retained at {}",
            directory.keep().display()
        );
    }
    if let Err(error) = result {
        print_logs(&sandbox.root)?;
        bail!("acceptance failed: {error:#}");
    }
    println!("PASS Turso desktop acceptance");
    Ok(())
}
