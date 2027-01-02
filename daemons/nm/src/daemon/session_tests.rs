//! Every method and every stream, asked over the socket of a whole run of the daemon. The
//! NetworkManager is made up and sits on a private bus, and each test is a process of its own.
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, ensure};
use nm_api::{
    NmDaemon,
    model::{Security, WifiConnectTarget},
    params::ConnectTargetParams,
};
use shelllist_daemon_core::{
    api::{CallTo, Daemon as _},
    socket::Refused,
};
use tokio::{sync::oneshot, task::JoinHandle, time::sleep};
use tracing_subscriber::{filter::Targets, layer::SubscriberExt as _};

use crate::{
    Config,
    model::example_connect_target,
    test_support::{
        bus::TestBus,
        peer::{self, PATIENCE},
        workflows::{FakeNm, Outcome, State, isolated_on_bus},
    },
};

mod absent;
mod ends;
mod failures;
mod large;
mod reads;
mod refusals;
mod secrets;
mod turned_down;
mod work;

type Peer = peer::Peer<NmDaemon>;

/// Begins every secret that a test makes up. Nothing may write one into the log.
const SECRET: &str = "synthetic";
const NETWORK_KEY: &str = "ssid-hex:4578616d706c65|security:open";

/// One run of the daemon.
struct Session<'a> {
    fake: &'a FakeNm,
    socket: PathBuf,
    log: Log,
    stop: Option<oneshot::Sender<()>>,
    daemon: Option<JoinHandle<Result<()>>>,
}

/// Everything that is logged, also what nobody keeps otherwise.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `test` beside a daemon, in a process of its own. `name` is the path of the test.
fn session(
    name: &str,
    fake: impl FnOnce(&TestBus) -> Result<FakeNm>,
    test: impl AsyncFnOnce(&mut Session<'_>) -> Result<()>,
) -> Result<()> {
    session_with(name, fake, |_| Ok(()), test)
}

fn session_with(
    name: &str,
    fake: impl FnOnce(&TestBus) -> Result<FakeNm>,
    configure: impl FnOnce(&mut Config) -> Result<()>,
    test: impl AsyncFnOnce(&mut Session<'_>) -> Result<()>,
) -> Result<()> {
    isolated_on_bus(name, |bus| {
        let fake = fake(bus)?;
        let mut config = Config::from_environment();
        configure(&mut config)?;
        let log = Log::default();
        let (written, ours) = (log.clone(), Targets::new());
        let ours = ours.with_target("nm_daemon", tracing::Level::TRACE);
        let ours = ours.with_target("shelllist_daemon_tokio", tracing::Level::TRACE);
        let layer = tracing_subscriber::fmt::layer().with_writer(move || written.clone());
        let subscriber = tracing_subscriber::registry().with(ours).with(layer);
        tracing::subscriber::set_global_default(subscriber)?;
        tokio::runtime::Handle::current().block_on(async {
            let mut session = Session::start(&fake, log, config).await?;
            let tested = test(&mut session).await;
            let log = session.log.0.lock().unwrap().clone();
            let log = String::from_utf8_lossy(&log).into_owned();
            if let Err(error) = tested {
                eprintln!("{log}");
                return Err(error);
            }
            ensure!(log.contains("nm-daemon started"), "nothing was logged");
            ensure!(!log.contains(SECRET), "a secret is in the log: {log}");
            session.end().await
        })
    })
}

impl<'a> Session<'a> {
    async fn start(fake: &'a FakeNm, log: Log, config: Config) -> Result<Self> {
        let folder = config.runtime_dir.as_ref().context("a runtime folder")?;
        let socket = folder.join(format!("{}.sock", NmDaemon::SOCKET));
        let (stop, stopped) = oneshot::channel();
        let daemon = tokio::spawn(crate::run(config, async {
            let _ = stopped.await;
        }));
        let session = Self {
            fake,
            socket,
            log,
            stop: Some(stop),
            daemon: Some(daemon),
        };
        // It is there before the daemon serves.
        until("the socket", || session.socket.exists()).await?;
        session.peer().await?;
        Ok(session)
    }

    async fn peer(&self) -> Result<Peer> {
        peer::Peer::open(NmDaemon, &self.socket).await
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.fake.state.lock().unwrap()
    }

    /// Asks it to end, which takes a moment.
    fn stop(&mut self) {
        drop(self.stop.take());
    }

    async fn end(&mut self) -> Result<()> {
        self.stop();
        match self.daemon.take() {
            Some(daemon) => tokio::time::timeout(PATIENCE, daemon).await??,
            None => Ok(()),
        }
    }

    /// Sends what NetworkManager sends when something changed.
    async fn emit<B: serde::Serialize + zbus::zvariant::DynamicType>(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        body: &B,
    ) -> Result<()> {
        let server = self.fake.peer.server.inner();
        let interface = format!("org.freedesktop.NetworkManager.{interface}");
        let sent = server.emit_signal(None::<&str>, path, &*interface, name, body);
        Ok(sent.await?)
    }
}

async fn until(what: &str, ready: impl Fn() -> bool) -> Result<()> {
    let wait = async {
        while !ready() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(PATIENCE, wait).await;
    waited.with_context(|| format!("{what} does not come"))
}

fn no(refused: impl std::fmt::Debug) -> anyhow::Error {
    anyhow!("{refused:?}")
}

/// What a method gives.
async fn give<C: CallTo<NmDaemon>>(peer: &mut Peer, params: &C::Params) -> Result<C::Result>
where
    C::Refused: std::fmt::Debug,
{
    let answer = peer.call::<C>(params).await?;
    answer.map_err(|refused| no(refused).context(C::NAME))
}

/// Why a method does not do it.
async fn refuse<C: CallTo<NmDaemon>>(
    peer: &mut Peer,
    params: &C::Params,
) -> Result<Refused<C::Refused>> {
    let answer = peer.call::<C>(params).await?;
    answer.err().with_context(|| format!("{} did it", C::NAME))
}

/// The open network of the made-up NetworkManager.
fn open_network() -> WifiConnectTarget {
    WifiConnectTarget {
        security: Some(Security::Open),
        ..example_connect_target(false)
    }
}

fn to_open_network() -> ConnectTargetParams {
    ConnectTargetParams {
        target: Some(open_network()),
        ..ConnectTargetParams::default()
    }
}

fn with(script: impl IntoIterator<Item = Outcome>) -> impl FnOnce(&TestBus) -> Result<FakeNm> {
    |bus| FakeNm::on_bus(bus, script)
}
