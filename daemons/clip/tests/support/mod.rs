//! A daemon in a process of its own, with everything around it made up: the compositor, and
//! every program that it runs. It finds nothing of the host.
use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use clip_api::{
    ClipDaemon,
    clipboard::{HistoryQuery, SetPaused},
    model::{EntrySummary, History},
    params::{PauseParams, QueryParams},
};
use rustix::process::{Pid, Signal, kill_process};
use shelllist_daemon_core::{api::Daemon as _, socket::Refused};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _, copy},
    net::{UnixListener, UnixStream},
    process::{Child, Command},
    sync::watch,
    time::{sleep, timeout},
};

#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
pub mod peer;
#[path = "../../src/wayland_test_server.rs"]
#[allow(dead_code, reason = "the tests inside the crate use more of it")]
mod wayland_test_server;

use peer::PATIENCE;
use wayland_test_server::{Listening, Representation};

pub type Peer = peer::Peer<ClipDaemon>;

/// A caller that reads only what it is let read. It is between the daemon and a [`Peer`].
pub struct Slow {
    /// How many bytes, since the beginning.
    may: watch::Sender<u64>,
    has: Arc<AtomicU64>,
}

impl Slow {
    pub async fn peer(session: &Session) -> Result<(Self, Peer)> {
        let between = session.root.path().join("between.sock");
        let listener = UnixListener::bind(&between)?;
        let daemon = UnixStream::connect(session.socket()).await?;
        let (may, mut let_through) = watch::channel(u64::MAX);
        let has = Arc::new(AtomicU64::new(0));
        let read = has.clone();
        tokio::spawn(async move {
            let (peer, _) = listener.accept().await?;
            let (mut from_daemon, mut to_daemon) = daemon.into_split();
            let (mut from_peer, mut to_peer) = peer.into_split();
            tokio::spawn(async move { copy(&mut from_peer, &mut to_daemon).await });
            let mut bytes = vec![0; 4096];
            while let_through
                .wait_for(|it| *it > read.load(Relaxed))
                .await
                .is_ok()
            {
                let count = from_daemon.read(&mut bytes).await?;
                if count == 0 {
                    break;
                }
                read.fetch_add(count as u64, Relaxed);
                to_peer.write_all(&bytes[..count]).await?;
            }
            std::io::Result::Ok(())
        });
        let peer = Peer::open(ClipDaemon, &between).await?;
        Ok((Self { may, has }, peer))
    }

    /// From now on so much and no more.
    pub fn reads_only(&self, bytes: u64) {
        self.may.send_replace(self.has.load(Relaxed) + bytes);
    }

    pub fn reads_everything(&self) {
        self.may.send_replace(u64::MAX);
    }
}

pub struct Session {
    pub root: tempfile::TempDir,
    command: Command,
    daemon: Child,
    pub screen: Screen,
}

/// The compositor of the test.
pub struct Screen(Option<Listening>);

impl Screen {
    fn there(&self) -> &Listening {
        self.0.as_ref().unwrap()
    }

    /// The compositor goes, and everybody who is connected to it is left alone.
    pub fn end(&mut self) {
        let listening = self.0.take().unwrap();
        fs::remove_file(listening.socket()).unwrap();
    }

    /// Another program copies something.
    pub fn copy(&self, mime: &'static str, bytes: &'static [u8]) {
        self.there().copy(&[(mime, bytes) as Representation]);
    }

    /// Whoever asks for what is copied from now on waits for what it [gives](Self::gives).
    pub fn holds_back(&self) {
        self.there().state.lock().unwrap().stall = true;
    }

    /// Whether somebody waits for it.
    pub fn is_asked(&self) -> bool {
        self.there().state.lock().unwrap().stalled.is_some()
    }

    pub fn gives(&self, bytes: &[u8]) {
        let mut state = self.there().state.lock().unwrap();
        // Who asked may have stopped meanwhile.
        let _ = state.stalled.as_mut().unwrap().write_all(bytes);
    }

    /// That was all.
    pub fn has_given(&self) {
        self.there().state.lock().unwrap().stalled = None;
    }

    /// The MIME types of what can be pasted.
    pub fn pastable(&self) -> Option<Vec<String>> {
        self.there().pastable()
    }

    /// How often anything was put on the clipboard by the daemon.
    pub fn published(&self) -> usize {
        let state = self.there().state.lock().unwrap();
        // Each of the two seats gets one.
        state.sources.len().div_ceil(2)
    }

    /// It takes so long for what the daemon puts on the clipboard.
    pub fn takes(&self, long: Duration) {
        self.there().state.lock().unwrap().slow_to_meet = long;
    }

    /// What is there stays there, whoever asks to clear it.
    pub fn never_clears(&self) {
        self.there().state.lock().unwrap().stubborn = true;
    }
}

impl Session {
    pub async fn start() -> Result<Self> {
        Self::start_with(|_, _| ()).await
    }

    /// The same, with other surroundings. They are given the folder of the test.
    pub async fn start_with(change: impl FnOnce(&Path, &mut Command)) -> Result<Self> {
        // Keep the paths of the sockets short, also in a deeply nested build folder.
        let root = tempfile::Builder::new()
            .prefix("clip-test-")
            .tempdir_in("/tmp")?;
        prepare(root.path())?;
        let screen = Screen(Some(Listening::on(root.path().join("wayland"))));
        let mut command = program(root.path());
        command.arg("daemon").stdout(Stdio::null());
        change(root.path(), &mut command);
        let daemon = command.spawn()?;
        let session = Self {
            root,
            command,
            daemon,
            screen,
        };
        session.peer().await?;
        Ok(session)
    }

    /// The same, with a log in the file `log`.
    pub async fn logging(level: &str) -> Result<Self> {
        Self::start_with(|root, command| {
            let log = fs::File::create(root.join("log")).unwrap();
            command.env("RUST_LOG", level).stderr(log);
        })
        .await
    }

    /// The same, and it records what is copied.
    pub async fn recording() -> Result<(Self, Peer)> {
        let session = Self::start().await?;
        let mut peer = session.peer().await?;
        record(&mut peer).await?;
        Ok((session, peer))
    }

    pub fn socket(&self) -> PathBuf {
        let name = format!("run/{}.sock", ClipDaemon::SOCKET);
        self.root.path().join(name)
    }

    /// A connection of its own. The daemon may not listen yet.
    pub async fn peer(&self) -> Result<Peer> {
        let open = async {
            loop {
                if let Ok(peer) = Peer::open(ClipDaemon, &self.socket()).await {
                    return peer;
                }
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(PATIENCE, open).await.context("nobody listens")
    }

    /// The same program with other words, in the same surroundings.
    pub fn command(&self, arguments: &[&str]) -> Command {
        let mut command = program(self.root.path());
        command.args(arguments);
        command
    }

    /// The process id of the daemon.
    pub fn pid(&self) -> Result<Pid> {
        let id = self.daemon.id().context("the daemon has ended")?;
        Pid::from_raw(id as i32).context("no process")
    }

    pub fn terminate(&self) -> Result<()> {
        Ok(kill_process(self.pid()?, Signal::TERM)?)
    }

    /// Wait until it has ended in good order.
    pub async fn ended(&mut self) -> Result<()> {
        let status = self.left_within(PATIENCE).await?;
        ensure!(status.success(), "{status}");
        ensure!(!self.socket().exists(), "the socket is still there");
        Ok(())
    }

    pub async fn shutdown(&mut self) -> Result<()> {
        self.terminate()?;
        self.ended().await
    }

    /// How it has ended, if it has until then.
    pub async fn left_within(&mut self, long: Duration) -> Result<ExitStatus> {
        Ok(timeout(long, self.daemon.wait()).await??)
    }

    /// Kill it without a warning.
    pub async fn kill(&mut self) -> Result<()> {
        Ok(self.daemon.kill().await?)
    }

    /// And start another one.
    pub async fn crash(&mut self) -> Result<()> {
        self.kill().await?;
        self.start_again()
    }

    /// After it has ended.
    pub fn start_again(&mut self) -> Result<()> {
        self.daemon = self.command.spawn()?;
        Ok(())
    }

    /// The names of the programs that the daemon has run to some effect, in their order.
    pub fn effects(&self) -> Vec<String> {
        let log = fs::read_to_string(self.root.path().join("effects"));
        log.unwrap_or_default().lines().map(str::to_owned).collect()
    }

    /// The person has chosen a part of the screen, or given up with `false`.
    pub fn choose(&self, chosen: bool) -> Result<()> {
        let path = self.root.path().join("chosen");
        let whole = path.with_extension("new");
        fs::write(&whole, if chosen { "yes" } else { "no" })?;
        Ok(fs::rename(whole, path)?)
    }
}

pub async fn record(peer: &mut Peer) -> Result<()> {
    let on = PauseParams {
        paused: false,
        private_mode: false,
    };
    let recording = peer.call::<SetPaused>(&on).await?.map_err(no)?;
    ensure!(!recording.paused);
    Ok(())
}

/// Every entry, newest first.
pub async fn history(peer: &mut Peer) -> Result<History> {
    let params = QueryParams {
        limit: 200,
        ..QueryParams::default()
    };
    peer.call::<HistoryQuery>(&params).await?.map_err(no)
}

/// Another program copies something, and it is in the history.
pub async fn copied(
    session: &Session,
    peer: &mut Peer,
    mime: &'static str,
    bytes: &'static [u8],
) -> Result<EntrySummary> {
    let before = history(peer).await?.revision;
    session.screen.copy(mime, bytes);
    // 64 MiB take most of the patience on a computer that has much to do.
    let patience = PATIENCE + Duration::from_secs(bytes.len() as u64 >> 20);
    until_within(patience, "it is recorded", async || {
        let now = history(peer).await?;
        let new = now.revision != before && now.current.is_some();
        Ok(now.entries.into_iter().next().filter(|_| new))
    })
    .await
}

/// Ask again until there is an answer.
pub async fn until<T>(what: &str, look: impl AsyncFnMut() -> Result<Option<T>>) -> Result<T> {
    until_within(PATIENCE, what, look).await
}

async fn until_within<T>(
    patience: Duration,
    what: &str,
    mut look: impl AsyncFnMut() -> Result<Option<T>>,
) -> Result<T> {
    let wait = async {
        loop {
            if let Some(found) = look().await? {
                return Ok(found);
            }
            sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = timeout(patience, wait).await;
    waited.with_context(|| format!("never: {what}"))?
}

/// A method said no where the test needs a yes.
pub fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

/// A program of the host, for the scripts that take the place of others.
fn tool(name: &str) -> Result<PathBuf> {
    let path = std::env::var_os("PATH").context("no PATH")?;
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
        .and_then(|path| path.canonicalize().ok().map(|whole| (path, whole)))
        // One program may be many, and goes by the name it was called with.
        .map(|(path, whole)| if whole.ends_with(name) { whole } else { path })
        .with_context(|| format!("no {name}"))
}

fn script(root: &Path, name: &str, text: &str) -> Result<()> {
    let path = root.join("bin").join(name);
    let shell = tool("bash")?;
    // None of them may speak to systemd in the place of the daemon.
    let quiet = format!(
        "[ -z \"${{NOTIFY_SOCKET+set}}\" ] || echo \"{name} can notify\" >> \"$HOME/effects\""
    );
    fs::write(&path, format!("#!{}\n{quiet}\n{text}", shell.display()))?;
    Ok(fs::set_permissions(
        path,
        fs::Permissions::from_mode(0o700),
    )?)
}

/// One pixel.
pub fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn prepare(root: &Path) -> Result<()> {
    for folder in ["bin", "run", "data", "state", "cache"] {
        fs::create_dir(root.join(folder))?;
    }
    fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700))?;
    fs::File::create(root.join("one.png"))?.write_all(&png())?;
    let (sleep, copy) = (tool("sleep")?, tool("cp")?);
    let (sleep, copy) = (sleep.display(), copy.display());
    script(
        root,
        "hyprctl",
        r#"case "$*" in
"-j activewindow")
  [ ! -e "$HOME/hyprland-is-slow" ] || SLEEP 0.6
  echo '{"address":"0x123","class":"made-up"}' ;;
*send_shortcut*) echo paste >> "$HOME/effects"; echo ok ;;
*focus*) echo ok ;;
*) exit 64 ;;
esac
"#
        .replace("SLEEP", &sleep.to_string())
        .as_str(),
    )?;
    // Waits for the person, as the real one does.
    script(
        root,
        "slurp",
        &format!(
            r#"echo choose >> "$HOME/effects"
while [ ! -e "$HOME/chosen" ]; do {sleep} 0.01; done
read -r chosen < "$HOME/chosen"
[ "$chosen" = yes ] || exit 1
printf '0,0 1x1'
"#
        ),
    )?;
    script(
        root,
        "grim",
        &format!(
            r#"echo shoot >> "$HOME/effects"
for last do :; done
exec {copy} "$HOME/one.png" "$last"
"#
        ),
    )?;
    script(
        root,
        "editor",
        &format!("echo edit >> \"$HOME/effects\"\nexec {copy} \"$1\" \"$2\"\n"),
    )?;
    // With the options that the daemon gives it.
    script(
        root,
        "satty",
        &format!("echo satty >> \"$HOME/effects\"\nexec {copy} \"$2\" \"$4\"\n"),
    )?;
    script(root, "xdg-open", "echo \"open $1\" >> \"$HOME/effects\"\n")?;
    script(root, "notify-send", "exit 0\n")
}

fn program(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_clip-daemon"));
    command
        .kill_on_drop(true)
        .env_clear()
        .env("HOME", root)
        .env("PATH", root.join("bin"))
        .env("WAYLAND_DISPLAY", root.join("wayland"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
        .env(
            "CLIP_DAEMON_IMAGE_EDITOR_COMMAND",
            "editor\n{input}\n{output}",
        )
        .env("NOTIFY_SOCKET", root.join("systemd"))
        .env("RUST_LOG", "error");
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    command
}
