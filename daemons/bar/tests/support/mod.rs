//! The session daemons as processes of their own, on a private bus that stands in for both of
//! the host's and in folders of the test.
use anyhow::{Context, Result, bail, ensure};
use bar_api::published::Published;
use rustix::process::{Pid, Signal, kill_process};
use shelllist_daemon_core::{
    api::{CallTo, Daemon, WatchOf},
    socket::{Event, Refused},
};
use std::{
    fmt::Debug,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
pub mod peer;
use peer::{PATIENCE, Peer};

pub struct Session {
    pub root: tempfile::TempDir,
    _bus: Child,
    pub address: String,
    pub connection: zbus::Connection,
}

impl Session {
    pub async fn new() -> Result<Self> {
        // The path of a socket is short, also in the folder of a long build.
        let root = tempfile::Builder::new()
            .prefix("bar-session-")
            .tempdir_in("/tmp")?;
        std::fs::create_dir(root.path().join("run"))?;
        std::fs::set_permissions(
            root.path().join("run"),
            std::fs::Permissions::from_mode(0o700),
        )?;
        let mut bus = Command::new("dbus-daemon")
            .args([
                "--config-file",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/test_support/dbus-session.conf"
                ),
                "--nofork",
                "--print-address=1",
            ])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let address = timeout(
            PATIENCE,
            BufReader::new(bus.stdout.take().context("bus stdout")?)
                .lines()
                .next_line(),
        )
        .await??
        .context("bus address")?;
        let connection = zbus::connection::Builder::address(address.as_str())
            .method_timeout(Duration::from_secs(5))
            .build()
            .await?;
        Ok(Self {
            root,
            _bus: bus,
            address,
            connection,
        })
    }

    /// Nothing of the host: its buses, its hardware and its folders are made up.
    pub fn command(&self, binary: &Path) -> Command {
        let mut command = Command::new(binary);
        command
            .env_clear()
            .env("HOME", self.root.path())
            .env("XDG_RUNTIME_DIR", self.root.path().join("run"))
            .env("XDG_STATE_HOME", self.root.path().join("state"))
            .env("XDG_CONFIG_HOME", self.root.path().join("config"))
            .env("XDG_DATA_HOME", self.root.path().join("data"))
            .env("XDG_CACHE_HOME", self.root.path().join("cache"))
            .env(
                "BAR_DAEMON_BACKLIGHT_ROOT",
                self.root.path().join("backlight"),
            )
            .env(
                "BAR_DAEMON_POWER_SUPPLY_ROOT",
                self.root.path().join("power-supply"),
            )
            .env("BAR_DAEMON_LED_ROOT", self.root.path().join("leds"))
            .env("BAR_DAEMON_UPDATE_DESKTOP", "0")
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .kill_on_drop(true);
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        command
    }

    pub fn start(&self, binary: &Path) -> Result<Child> {
        let mut command = self.command(binary);
        command
            .arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(command.spawn()?)
    }

    pub fn socket<D: Daemon>(&self) -> PathBuf {
        let name = format!("run/{}.sock", D::SOCKET);
        self.root.path().join(name)
    }

    /// A connection of its own. The daemon may not listen yet.
    pub async fn peer<D: Daemon + Copy>(&self, daemon: D) -> Result<Peer<D>> {
        timeout(PATIENCE, async {
            loop {
                if let Ok(peer) = Peer::open(daemon, &self.socket::<D>()).await {
                    return peer;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .context("nobody listens")
    }
}

/// A refusal where the test expects none.
pub fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

/// More than a connection keeps of one watch.
const CHANGES: usize = 24;

/// One caller stops reading while `W` tells every `change`, and then reads again. It hears how
/// many it has missed and then the whole state, and at last the newest one. Another caller hears
/// of every change meanwhile.
///
/// Many answers of `C` wait for the slow caller before all that. One that reads nothing at all for
/// 5 seconds is let go, so on a slow machine it takes some of them every 3 seconds.
pub async fn falls_behind<D, C, W, T>(
    session: &Session,
    daemon: D,
    mut change: impl AsyncFnMut(usize) -> Result<()>,
) -> Result<()>
where
    D: Daemon,
    C: CallTo<D, Params = ()>,
    W: WatchOf<D, Part = (), State = Published<T>, Refused: Debug>,
    T: Debug + PartialEq,
{
    let mut slow = session.peer(daemon).await?;
    let mut slowly = slow.watch::<W>(&()).await?;
    let first = slowly.state().await?;
    let mut other = session.peer(daemon).await?;
    let mut states = other.watch::<W>(&()).await?;
    let mut newest = states.state().await?;
    let bytes = C::write_answer(&other.call::<C>(&()).await?)?.length();
    ensure!(bytes > 30 * 1024, "{bytes} bytes do not fill the socket");
    slow.hang();
    // As many at once as a connection has room for, and the same again when they are done.
    for _ in 0..2 {
        for _ in 0..60 {
            slow.ask::<C>(&()).await?;
        }
        ensure!(
            other.call::<C>(&()).await?.is_ok(),
            "{} is refused",
            C::NAME
        );
    }
    let changes = async {
        for number in 0..CHANGES {
            change(number).await?;
            let known = newest.publication.revision;
            let newer = states.until(|it| it.publication.revision > known).await;
            newest = newer.with_context(|| format!("change {number} was not told"))?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let sips = async {
        loop {
            sleep(Duration::from_secs(3)).await;
            slow.sip();
        }
    };
    tokio::select! {
        changed = changes => changed?,
        () = sips => {}
    }
    slow.read_on();
    let (mut heard, mut all_missed) = (first, 0);
    while heard.publication.revision < newest.publication.revision {
        let mut event = slowly.next().await?;
        if let Ok(Event::Missed(missed)) = event {
            ensure!(missed > 0);
            all_missed += missed;
            event = slowly.next().await?;
        }
        let Ok(Event::State(state)) = event else {
            bail!("no state of {} came: {event:?}", W::NAME);
        };
        ensure!(state.publication.epoch == heard.publication.epoch);
        ensure!(state.publication.revision > heard.publication.revision);
        heard = state;
    }
    if heard.publication == newest.publication {
        ensure!(heard == newest, "one number for two states");
    }
    ensure!(all_missed > 0, "nothing was missed");
    Ok(())
}

/// As the user manager ends it, and it goes away in order.
pub async fn terminate(daemon: &mut Child) -> Result<()> {
    let pid = Pid::from_raw(daemon.id().context("it ended early")? as i32).context("pid")?;
    kill_process(pid, Signal::TERM)?;
    let status = timeout(PATIENCE * 2, daemon.wait()).await??;
    ensure!(status.success(), "{status}");
    Ok(())
}

/// What `ask` gives as soon as it gives something.
pub async fn within<T>(mut ask: impl AsyncFnMut() -> Result<Option<T>>) -> Result<T> {
    timeout(PATIENCE, async {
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
