//! What the daemon's program does for its callers, over its own socket. BlueZ, obexd and the
//! keyring are made up, on a private bus, and there is no PipeWire. Nothing of the host is in
//! the environment of the program.
//!
//! How the daemon starts, and what is left when it stops, is in `tests/in_process`.
use std::{
    io::{BufRead, BufReader, Lines},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bt_api::{
    BtDaemon,
    bluetooth::{GetSnapshot, StartScan, StopScan},
    model::{Adapter, Device, Seen, Snapshot},
};
use shelllist_daemon_core::{api::CallTo, socket::Answer};
use tokio::{task::JoinHandle, time::sleep};
use zbus::{Connection, OwnedObjectPath};

#[path = "../made_up/bluez.rs"]
mod bluez;
#[allow(dead_code)]
#[path = "../../src/keyring/made_up.rs"]
mod keyring;
#[path = "../made_up/obexd.rs"]
mod obexd;
#[allow(dead_code)]
#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;
#[allow(dead_code)]
#[path = "../made_up/profiles.rs"]
mod profiles;
#[allow(dead_code)]
#[path = "../../src/test_bus.rs"]
mod test_bus;

mod adapters;
mod connection;
mod devices;
mod fast_pair;
mod files;
mod pairing;
mod scans;

use bluez::{Connects, Radio};
use test_bus::{Bus, Process};

type Caller = peer::Peer<BtDaemon>;

const NOBODY: &str = "device-nobody";
/// The adapters, and the devices by the last byte of their addresses.
const STUDY: &str = "02:00:00:00:00:A0";
const ATTIC: &str = "02:00:00:00:00:A1";
const LANTERN: &str = "01";
const KEYBOARD: &str = "02";
const BELL: &str = "04";

/// The program, who calls it, and what it finds.
struct Story {
    caller: Caller,
    daemon: Process,
    bluez: Connection,
    obexd: Connection,
    desk: obexd::Desk,
    radio: Radio,
    bus: Bus,
    home: PathBuf,
    _files: tempfile::TempDir,
}

impl Story {
    /// Returns when the daemon has found BlueZ.
    async fn begins() -> Self {
        let mut story = Self::starts(&[]).await;
        story.until_there().await;
        story
    }

    /// Returns when the daemon lets somebody in. BlueZ holds these methods.
    async fn starts(held: &[&'static str]) -> Self {
        Self::starts_on(Bus::new(), held).await
    }

    async fn starts_on(bus: Bus, held: &[&'static str]) -> Self {
        let files = tempfile::tempdir().unwrap();
        std::fs::set_permissions(files.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let home = files.path().canonicalize().unwrap();
        let radio = Radio {
            connects: Arc::new(Mutex::new(Connects::Well)),
            agent: Arc::default(),
            held: Default::default(),
        };
        let desk = obexd::Desk::new(&radio.held);
        let bluez = bluez::start(&bus, &radio).await;
        let profiles = bluez
            .object_server()
            .at("/org/bluez", profiles::Profiles::default());
        assert!(profiles.await.unwrap().is_none());
        // Not before: what is new on the bus is told with all its properties.
        held.iter().for_each(|it| radio.held.hold(it));
        let obexd = obexd::serve(bus.builder(), &desk).await;
        let daemon = Process(program(&bus, &home, "daemon").spawn().unwrap());
        Self {
            caller: enters(&home).await,
            daemon,
            bluez,
            obexd,
            desk,
            radio,
            bus,
            home,
            _files: files,
        }
    }

    /// The daemon is killed.
    fn stops(&mut self) {
        drop(std::mem::replace(
            &mut self.daemon,
            Process(Command::new("true").spawn().unwrap()),
        ));
    }

    /// The daemon is killed, and there is another one.
    async fn begins_again(&mut self) {
        self.stops();
        self.daemon = Process(program(&self.bus, &self.home, "daemon").spawn().unwrap());
        self.caller = enters(&self.home).await;
        self.until_there().await;
    }

    async fn until_there(&mut self) -> Arc<Snapshot> {
        self.until_state(|_| true).await
    }

    /// Asks until the state is as expected, for what the daemon learns by itself.
    async fn until_state(&mut self, expected: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let since = Instant::now();
        loop {
            if let Seen::There(state) = ask::<GetSnapshot>(&mut self.caller, &()).await.seen
                && expected(&state)
            {
                return state;
            }
            assert!(since.elapsed() < peer::PATIENCE, "never the expected state");
            sleep(Duration::from_millis(10)).await;
        }
    }

    async fn state(&mut self) -> Arc<Snapshot> {
        match ask::<GetSnapshot>(&mut self.caller, &()).await.seen {
            Seen::There(state) => state,
            other => panic!("{other:?}"),
        }
    }

    /// Somebody else on the socket.
    async fn other(&self) -> Caller {
        enters(&self.home).await
    }

    async fn adapter(&mut self, address: &str) -> String {
        adapter(&*self.state().await, address).key.clone()
    }

    async fn device(&mut self, last: &str) -> String {
        device(&*self.state().await, last).key.clone()
    }

    /// The device is heard, once. One that is not paired is shown only while an adapter searches.
    async fn hears(&mut self, last: &str) -> String {
        let path = bluez::device(bluez::STUDY, last);
        let server = self.bluez.object_server();
        let heard = server.interface::<_, bluez::Device>(path).await.unwrap();
        heard.get().await.heard(heard.signal_emitter()).await;
        let address = address(last);
        let there = |it: &Snapshot| {
            let mut devices = it.devices.iter();
            devices.any(|it| it.identity.address == address)
        };
        device(&*self.until_state(there).await, last).key.clone()
    }

    /// Searches until the device is found, and gives its key.
    async fn finds(&mut self, last: &str) -> String {
        ask::<StartScan>(&mut self.caller, &Default::default()).await;
        let key = self.hears(last).await;
        ask::<StopScan>(&mut self.caller, &Default::default()).await;
        key
    }

    fn connects(&self, how: Connects) {
        *self.radio.connects.lock().unwrap() = how;
    }

    /// Returns when BlueZ or obexd is asked for `method`, which is held.
    async fn is_held(&self, method: &str) {
        let calls = &self.radio.held.calls;
        until(method, async || {
            calls.lock().unwrap().iter().any(|it| it == method)
        })
        .await;
    }

    /// BlueZ asks its agent, which is the daemon.
    fn bluez_asks<B>(&self, method: &'static str, body: B) -> JoinHandle<zbus::Result<String>>
    where
        B: serde::Serialize + zbus::DynamicType + Send + Sync + 'static,
    {
        let (name, path) = self.radio.agent.lock().unwrap().clone().unwrap();
        let bluez = self.bluez.clone();
        tokio::spawn(async move {
            let interface = Some("org.bluez.Agent1");
            let answer = bluez
                .call_method(Some(name.as_str()), path, interface, method, &body)
                .await?;
            // A PIN is a string, a passkey a number, and a yes nothing.
            let body = answer.body();
            Ok(match body.signature().to_string().as_str() {
                "s" => body.deserialize::<String>()?,
                "u" => body.deserialize::<u32>()?.to_string(),
                _ => String::new(),
            })
        })
    }
}

/// Another program on the socket: this one once more, with one test that is its work. It says
/// numbers, and goes when this is dropped.
struct Program {
    /// The first one that it said.
    first: usize,
    said: Option<Lines<BufReader<ChildStdout>>>,
    _process: Process,
}

impl Program {
    const INSIDE: &str = "BT_DAEMON_TEST_PROGRAM";

    async fn begins(home: &Path, test: &str) -> Self {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(Self::INSIDE, home)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut program = Self {
            first: 0,
            said: Some(said),
            _process: Process(process),
        };
        program.first = program.next().await;
        program
    }

    /// The next one. BlueZ goes on in here while this waits.
    async fn next(&mut self) -> usize {
        let mut said = self.said.take().unwrap();
        let next = tokio::task::spawn_blocking(move || {
            let number = said.find_map(|it| it.unwrap().strip_prefix("says: ")?.parse().ok());
            (number.expect("the other program has failed"), said)
        });
        let (number, said) = next.await.unwrap();
        self.said = Some(said);
        number
    }

    /// Where the daemon is, if this is such a program.
    fn is_this_one() -> Option<PathBuf> {
        std::env::var_os(Self::INSIDE).map(Into::into)
    }

    fn says(number: usize) {
        println!("\nsays: {number}");
    }
}

fn address(last: &str) -> String {
    format!("02:00:00:00:00:{last}")
}

fn adapter<'a>(state: &'a Snapshot, address: &str) -> &'a Adapter {
    let mut adapters = state.adapters.iter();
    adapters.find(|it| it.address == address).unwrap()
}

fn device<'a>(state: &'a Snapshot, last: &str) -> &'a Device {
    let address = address(last);
    let mut devices = state.devices.iter();
    devices.find(|it| it.identity.address == address).unwrap()
}

/// As BlueZ names it.
fn path(adapter: &str, last: &str) -> OwnedObjectPath {
    bluez::device(adapter, last).try_into().unwrap()
}

/// The daemon's program with nothing of the host in its environment.
fn program(bus: &Bus, home: &Path, command: &str) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_bt-daemon"));
    program
        .arg(command)
        .env_clear()
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("BT_DAEMON_STATE_DIR", home.join("state"))
        .env("BT_DAEMON_DOWNLOAD_DIR", home.join("downloads"))
        .env("BT_DAEMON_FAST_PAIR_METADATA", home.join("no-models.json"))
        .env("BT_DAEMON_OBEX_INCOMING", "1")
        .env("PIPEWIRE_REMOTE", "bt-daemon-test-no-server")
        .env(
            "RUST_LOG",
            std::env::var("RUST_LOG").unwrap_or("off".into()),
        )
        .stdout(Stdio::null());
    program
}

/// Waits until the daemon lets somebody in.
async fn enters(home: &Path) -> Caller {
    let socket = home.join("bt-daemon.sock");
    let since = Instant::now();
    loop {
        match Caller::open(BtDaemon, &socket).await {
            Ok(caller) => return caller,
            Err(error) => assert!(since.elapsed() < peer::PATIENCE, "{error:#}"),
        }
        sleep(Duration::from_millis(10)).await;
    }
}

/// The answer, whatever it is.
async fn answer<C: CallTo<BtDaemon>>(
    caller: &mut Caller,
    params: &C::Params,
) -> Answer<C::Result, C::Refused> {
    caller.call::<C>(params).await.unwrap()
}

/// The result of a call that is not refused.
async fn ask<C: CallTo<BtDaemon>>(caller: &mut Caller, params: &C::Params) -> C::Result
where
    C::Refused: std::fmt::Debug,
{
    let answer = answer::<C>(caller, params).await;
    answer.unwrap_or_else(|refused| panic!("{}: {refused:?}", C::NAME))
}

async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let since = Instant::now();
    while !done().await {
        assert!(since.elapsed() < peer::PATIENCE, "never: {what}");
        sleep(Duration::from_millis(5)).await;
    }
}
