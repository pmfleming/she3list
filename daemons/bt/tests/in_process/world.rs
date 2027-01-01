//! What the tests of the library run in: a process of their own, a private bus with a
//! made-up BlueZ and obexd, and somebody who starts the daemon and calls it.
use std::{
    collections::BTreeSet,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bt_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{GetRequests, GetSnapshot, OperateDevice, SendFile},
    model::Snapshot,
    params::{DeviceOperation, DeviceOperationParams, ObexSend, Param},
    read_result,
};
use bt_daemon::Config;
use futures::StreamExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot, watch},
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use zbus::{OwnedObjectPath, fdo};

use super::{bluez, obexd, profiles::Profiles, test_bus};

const INSIDE: &str = "BT_DAEMON_TEST_IN_PROCESS";
/// Nobody answers there, unless a test does.
const PIPEWIRE: &str = "pipewire";
const DOOR: &str = "door";
/// How the daemon says that it did not end as it should. The last one is about tasks that
/// may belong to `bluer`.
const SAID: [&str; 4] = [
    "outlived",
    "did not answer",
    "did not end",
    "not the tasks that bluer keeps",
];
/// What the log must not say: the addresses of devices, as a person or BlueZ writes them,
/// their names, and those of files.
const THE_PERSONS: [&str; 9] = [
    "02:00:00:00:00",
    "02_00_00_00_00",
    "Lantern",
    "Keyboard",
    "Speaker",
    "Bell",
    "star.txt",
    "Loft",
    "Cellar",
];
/// Ends a hung test; nothing waits for this long.
pub const DEADLINE: Duration = Duration::from_secs(60);
/// Longer than any answer needs, shorter than the minute that a person has for one.
pub const SOON: Duration = Duration::from_secs(10);

/// Runs `test` in a child. What is made up runs there too, on threads of its own.
pub fn alone<F: Future<Output = ()>>(name: &str, test: impl FnOnce(World) -> F) {
    child(name, None, test);
}

/// The same, but the daemon, and nobody else, finds the session bus behind a [`Door`].
pub fn alone_behind_a_door<F: Future<Output = ()>>(name: &str, test: impl FnOnce(World) -> F) {
    child(name, Some(DOOR), test);
}

fn child<F: Future<Output = ()>>(name: &str, door: Option<&str>, test: impl FnOnce(World) -> F) {
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
        let runtime = |name| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name(name)
                .enable_all()
                .build()
                .unwrap()
        };
        let (made_up, caller) = (runtime("made-up"), runtime("caller"));
        let world = made_up.block_on(World::start());
        caller.block_on(async {
            timeout(DEADLINE, test(world)).await.expect("hung");
        });
        return;
    }
    let files = tempfile::tempdir().unwrap();
    std::fs::set_permissions(files.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let home = files.path().canonicalize().unwrap();
    let bus = test_bus::Bus::new();
    let session = door.map_or(bus.address.clone(), |door| {
        format!("unix:path={}", home.join(door).display())
    });
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env_clear()
        .env(INSIDE, &bus.address)
        .env("DBUS_SESSION_BUS_ADDRESS", session)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("PIPEWIRE_REMOTE", home.join(PIPEWIRE))
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &home)
        .env("BT_DAEMON_FAST_PAIR_METADATA", home.join("no-models.json"))
        .env("BT_DAEMON_OBEX_INCOMING", "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The bus with BlueZ, obexd and a caller on it, and what the daemon is given.
pub struct World {
    pub bluez: zbus::Connection,
    pub obexd: zbus::Connection,
    pub radio: bluez::Radio,
    pub profiles: Profiles,
    pub desk: obexd::Desk,
    /// Somebody else on the bus.
    pub stranger: zbus::Connection,
    pub config: Config,
    pub home: PathBuf,
    pub log: Log,
}

impl World {
    pub async fn start() -> Self {
        let address = std::env::var(INSIDE).unwrap();
        let connect = || zbus::connection::Builder::address(address.as_str());
        let radio = bluez::Radio {
            // So that an operation still runs when the daemon stops.
            connects: Arc::new(Mutex::new(bluez::Connects::Never)),
            agent: Arc::default(),
            held: Default::default(),
        };
        let desk = obexd::Desk {
            asked: Arc::default(),
            held: radio.held.clone(),
        };
        let bluez = bluez::serve(connect(), &radio).await;
        let profiles = Profiles {
            held: radio.held.clone(),
            ..Default::default()
        };
        let manager = profiles.clone();
        let server = bluez.object_server();
        assert!(server.at("/org/bluez", manager).await.unwrap().is_none());
        let obexd = obexd::serve(connect(), &desk).await;
        obexd.request_name("org.bluez.obex").await.unwrap();
        let config = Config::from_environment();
        let home = config.runtime_dir.clone().unwrap();
        assert_eq!(config.state_dir, Some(home.join(".local/state/bt-daemon")));
        assert_eq!(config.download_dir, Some(home.join("Downloads")));
        assert!(config.receives_files);
        // Its BlueZ is not that of this machine.
        assert!(config.radio_switch.is_none());
        std::fs::write(home.join("star.txt"), "twinkle").unwrap();
        let log = Log::default();
        let writer = log.clone();
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_env_filter("warn,bt_daemon=trace")
            .with_writer(move || writer.clone())
            .init();
        Self {
            obexd,
            stranger: connect().build().await.unwrap(),
            bluez,
            radio,
            profiles,
            desk,
            config,
            home,
            log,
        }
    }

    /// The names on the bus that hold a profile, one for each.
    pub fn holders(&self) -> Vec<String> {
        let profiles = self.profiles.registered.lock().unwrap();
        profiles.iter().map(|it| it.owner.clone()).collect()
    }

    /// How often BlueZ or obexd was asked for `method` and has done it.
    pub fn done(&self, method: &str) -> usize {
        let answered = self.radio.held.answered.lock().unwrap();
        answered.iter().filter(|it| *it == method).count()
    }

    pub async fn is_held(&self, method: &str) {
        let calls = &self.radio.held.calls;
        let arrived = async || calls.lock().unwrap().iter().any(|it| it == method);
        until(method, arrived).await;
    }

    pub fn agent(&self) -> String {
        self.radio.agent.lock().unwrap().clone().unwrap().0
    }

    pub fn asked(&self) -> Vec<&'static str> {
        self.desk.asked.lock().unwrap().clone()
    }

    /// What there is besides the daemon.
    pub async fn baseline(&self) -> Baseline {
        // A thread has the name of its parent until it runs.
        let ours = |it: &&String| *it == "made-up" || *it == "caller";
        let named = async || threads().iter().filter(ours).count() == 4;
        until("the threads of the test", named).await;
        Baseline {
            threads: threads(),
            files: files(),
            connections: self.connections().await,
        }
    }

    pub async fn connections(&self) -> Vec<String> {
        let bus = fdo::DBusProxy::new(&self.stranger).await.unwrap();
        let names = bus.list_names().await.unwrap();
        let mut names: Vec<_> = names
            .iter()
            .map(ToString::to_string)
            .filter(|name| name.starts_with(':'))
            .collect();
        names.sort();
        names
    }

    /// Asserts, as soon as `run` has returned, that nothing of the daemon is left, and that
    /// it ended by itself: the daemon says so in its log if it had to break something off.
    pub async fn nothing_is_left(&self, baseline: &Baseline) {
        self.only_that_was_broken_off(baseline, &[]).await;
    }

    /// The same after a start that did not get far: a session with BlueZ may have begun, and
    /// nobody knows what `bluer` keeps of such a one.
    pub async fn nothing_is_left_of_a_start(&self, baseline: &Baseline) {
        self.was_broken_off(&[], &SAID[..3]);
        self.has_no_trace(baseline).await;
    }

    /// The same as [`Self::nothing_is_left`], but this alone did not end by itself.
    pub async fn only_that_was_broken_off(&self, baseline: &Baseline, what: &[&str]) {
        self.was_broken_off(what, &SAID);
        self.has_no_trace(baseline).await;
    }

    fn was_broken_off(&self, what: &[&str], signs: &[&str]) {
        let log = self.log.take();
        for line in log.lines() {
            let found = THE_PERSONS.iter().find(|it| line.contains(*it));
            assert!(found.is_none(), "in the log: {line}");
        }
        let mut said: Vec<_> = log
            .lines()
            .filter(|line| signs.iter().any(|it| line.contains(it)))
            .collect();
        for what in what {
            let before = said.len();
            said.retain(|line| !line.contains(what));
            assert!(said.len() < before, "{what}: {log}");
        }
        assert!(said.is_empty(), "{log}");
    }

    async fn has_no_trace(&self, baseline: &Baseline) {
        assert_eq!(threads(), baseline.threads, "not the threads from before");
        assert!(!self.home.join("bt-daemon.sock").exists());
        // The daemon has closed them. The bus notices when it comes to it, and so do those
        // of the test who have the other end of a socket.
        let since = Instant::now();
        loop {
            let (connections, files) = (self.connections().await, files());
            // One from before may be closed: it was open only for a moment.
            let new: Vec<_> = files.difference(&baseline.files).collect();
            if connections == baseline.connections && new.is_empty() {
                return;
            }
            assert!(
                since.elapsed() < SOON,
                "on the bus: {connections:?}, before {:?}; still open: {new:?}",
                baseline.connections,
            );
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// The same call on D-Bus.
    pub fn ask_on_the_bus<C: Call>(&self, params: &C::Params) -> JoinHandle<zbus::Result<String>>
    where
        C::Params: Serialize,
    {
        let params = serde_json::to_string(params).unwrap();
        self.ask_the_bus("Call", &(C::NAME, params))
    }

    fn ask_the_bus<B>(&self, member: &'static str, body: &B) -> JoinHandle<zbus::Result<String>>
    where
        B: Serialize + zbus::Type + Clone + Send + Sync + 'static,
    {
        let bus = self.stranger.clone();
        let body = body.clone();
        tokio::spawn(async move {
            let reply = bus
                .call_method(
                    Some(bt_api::BUS_NAME),
                    bt_api::OBJECT_PATH,
                    Some(bt_api::INTERFACE),
                    member,
                    &body,
                )
                .await?;
            reply.body().deserialize()
        })
    }

    /// What D-Bus gives a subscriber.
    pub async fn events_on_the_bus(
        &self,
        stream: &'static str,
    ) -> mpsc::UnboundedReceiver<serde_json::Value> {
        let (name, path, interface) = (bt_api::BUS_NAME, bt_api::OBJECT_PATH, bt_api::INTERFACE);
        let daemon = zbus::Proxy::new(&self.stranger, name, path, interface);
        let mut signals = daemon.await.unwrap().receive_signal("Event").await.unwrap();
        let reply = self.ask_the_bus("Subscribe", &(vec![stream],));
        assert!(reply.await.unwrap().unwrap().contains(r#""ok":true"#));
        let (events, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(signal) = signals.next().await {
                let (_, text): (String, String) = signal.body().deserialize().unwrap();
                let _ = events.send(serde_json::from_str(&text).unwrap());
            }
        });
        received
    }

    /// A device begins to pair, and BlueZ asks the daemon to confirm the number.
    pub fn asks_to_confirm(&self) -> JoinHandle<zbus::Result<()>> {
        let (name, path) = self.radio.agent.lock().unwrap().clone().unwrap();
        let bluez = self.bluez.clone();
        let device: OwnedObjectPath = bluez::device(bluez::STUDY, "02").try_into().unwrap();
        tokio::spawn(async move {
            let agent = Some("org.bluez.Agent1");
            let body = (device, 4711_u32);
            bluez
                .call_method(
                    Some(name.as_str()),
                    path.as_str(),
                    agent,
                    "RequestConfirmation",
                    &body,
                )
                .await?;
            Ok(())
        })
    }

    /// A device offers a file, and obexd asks the daemon whether it may come.
    pub fn offers_a_file(&self) -> JoinHandle<zbus::Result<()>> {
        let obexd = self.obexd.clone();
        let transfer: OwnedObjectPath = obexd::transfer(101).try_into().unwrap();
        tokio::spawn(async move {
            let path = format!("{}/ObexAgent", bt_api::OBJECT_PATH);
            let agent = Some("org.bluez.obex.Agent1");
            obexd
                .call_method(
                    Some(bt_api::BUS_NAME),
                    path.as_str(),
                    agent,
                    "AuthorizePush",
                    &(transfer,),
                )
                .await?;
            Ok(())
        })
    }

    /// A PipeWire that lets everybody in, and never says a word.
    pub fn silent_pipewire(&self) -> watch::Receiver<Guests> {
        let door = UnixListener::bind(self.home.join(PIPEWIRE)).unwrap();
        let (guests, count) = watch::channel(Guests::default());
        tokio::spawn(async move {
            while let Ok((mut guest, _)) = door.accept().await {
                let guests = guests.clone();
                guests.send_modify(|count| {
                    count.now += 1;
                    count.ever += 1;
                });
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut guest, &mut tokio::io::sink()).await;
                    guests.send_modify(|count| count.now -= 1);
                });
            }
        });
        count
    }

    pub async fn enters_pipewire(&self) -> UnixStream {
        let door = self.home.join(PIPEWIRE);
        UnixStream::connect(door).await.unwrap()
    }

    /// A property of the first adapter, as BlueZ has it.
    pub async fn setting(&self, name: &str) -> zbus::Variant<'static> {
        let (path, interface) = (bluez::STUDY, "org.bluez.Adapter1");
        let adapter = zbus::Proxy::new(&self.stranger, "org.bluez", path, interface);
        let adapter = adapter.await.unwrap();
        let value: zbus::OwnedVariant = adapter.get_property(name).await.unwrap();
        value.into()
    }

    /// What the daemon restores when it starts.
    pub fn remembered(&self) -> serde_json::Value {
        let file = self.home.join(".local/state/bt-daemon/runtime-state.json");
        let text = std::fs::read_to_string(file).unwrap_or("null".into());
        serde_json::from_str(&text).unwrap()
    }

    /// The files that came or are to come.
    pub fn downloads(&self) -> usize {
        std::fs::read_dir(self.home.join("Downloads")).map_or(0, Iterator::count)
    }
}

/// What the daemon takes for the session bus. Behind it is the bus, or nobody.
pub struct Door {
    visitors: watch::Receiver<usize>,
    open: JoinHandle<()>,
}

impl Door {
    pub fn new(world: &World, leads_to_the_bus: bool) -> Self {
        let listener = UnixListener::bind(world.home.join(DOOR)).unwrap();
        let (count, visitors) = watch::channel(0);
        let address = std::env::var(INSIDE).unwrap();
        let start = address.strip_prefix("unix:path=").unwrap();
        let bus = start.split(',').next().unwrap().to_owned();
        let open = tokio::spawn(async move {
            // They go with it.
            let mut inside = JoinSet::new();
            while let Ok((mut visitor, _)) = listener.accept().await {
                count.send_modify(|count| *count += 1);
                let bus = bus.clone();
                inside.spawn(async move {
                    if !leads_to_the_bus {
                        let _ = tokio::io::copy(&mut visitor, &mut tokio::io::sink()).await;
                        return;
                    }
                    let mut bus = UnixStream::connect(bus).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut visitor, &mut bus).await;
                });
            }
        });
        Self { visitors, open }
    }

    pub async fn is_knocked_at(&mut self) {
        self.visitors.wait_for(|count| *count > 0).await.unwrap();
    }

    /// Whoever went through it has lost the bus, and nobody gets there any more.
    pub async fn shut(self) {
        self.open.abort();
        let _ = self.open.await;
    }
}

/// How many there are, and were.
#[derive(Clone, Copy, Default)]
pub struct Guests {
    pub now: usize,
    pub ever: usize,
}

pub struct Baseline {
    threads: Vec<String>,
    files: BTreeSet<(String, PathBuf)>,
    connections: Vec<String>,
}

/// The files and sockets that this process has open: their numbers, and what they are.
fn files() -> BTreeSet<(String, PathBuf)> {
    let mut files = BTreeSet::new();
    for file in std::fs::read_dir("/proc/self/fd").unwrap() {
        let file = file.unwrap();
        // Closed since then, or what this reads from.
        if let Ok(what) = std::fs::read_link(file.path())
            && !what.ends_with("fd")
        {
            files.insert((file.file_name().into_string().unwrap(), what));
        }
    }
    files
}

/// The names of all threads of this process.
fn threads() -> Vec<String> {
    // Linux lists a thread for a moment after it was joined.
    const EXITING: u32 = 4;
    let mut names = Vec::new();
    for thread in std::fs::read_dir("/proc/self/task").unwrap() {
        let Ok(stat) = std::fs::read_to_string(thread.unwrap().path().join("stat")) else {
            continue;
        };
        let (name, rest) = stat.rsplit_once(") ").unwrap();
        let flags: u32 = rest.split(' ').nth(6).unwrap().parse().unwrap();
        if flags & EXITING == 0 {
            names.push(name.split_once('(').unwrap().1.to_owned());
        }
    }
    names.sort();
    names
}

/// Runs the daemon on a runtime that has nothing else to do, and looks at once at what is
/// left on it. The thread ends with all that belongs to the runtime.
pub fn run(
    config: Config,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::thread::JoinHandle<anyhow::Result<()>> {
    std::thread::spawn(move || {
        let caller = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = caller.block_on(bt_daemon::run(config, stop));
        assert_eq!(caller.metrics().num_alive_tasks(), 0, "left at the caller");
        result
    })
}

pub async fn end_of(run: std::thread::JoinHandle<anyhow::Result<()>>) -> anyhow::Result<()> {
    while !run.is_finished() {
        sleep(Duration::from_millis(1)).await;
    }
    run.join().unwrap()
}

#[derive(Clone, Default)]
pub struct Log(pub Arc<Mutex<Vec<u8>>>);

impl Log {
    pub fn take(&self) -> String {
        String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap()
    }
}

impl std::io::Write for Log {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(text);
        Ok(text.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A daemon that runs and has found BlueZ.
pub struct Daemon {
    pub stop: oneshot::Sender<()>,
    pub run: std::thread::JoinHandle<anyhow::Result<()>>,
    pub caller: BufReader<UnixStream>,
    pub snapshot: Arc<Snapshot>,
    before: Baseline,
}

impl Daemon {
    pub async fn start(world: &World) -> Self {
        let before = world.baseline().await;
        let (stop, stopped) = oneshot::channel();
        let run = run(world.config.clone(), async {
            let _ = stopped.await;
        });
        let stream = loop {
            match UnixStream::connect(world.home.join("bt-daemon.sock")).await {
                Ok(stream) => break stream,
                Err(_) if !run.is_finished() => sleep(Duration::from_millis(10)).await,
                Err(_) => panic!("the daemon ended: {:?}", run.join()),
            }
        };
        let mut caller = BufReader::new(stream);
        // Refused until the daemon has found BlueZ.
        let snapshot = loop {
            match ask::<GetSnapshot>(&mut caller, &json!({})).await {
                Some(reply) => break reply.snapshot,
                None => sleep(Duration::from_millis(10)).await,
            }
        };
        Self {
            stop,
            run,
            caller,
            snapshot,
            before,
        }
    }

    /// Somebody who gets the events of every stream, on the socket and on the bus.
    pub async fn subscriber(&self, world: &World) -> BufReader<UnixStream> {
        let socket = world.home.join("bt-daemon.sock");
        let mut subscriber = BufReader::new(UnixStream::connect(socket).await.unwrap());
        let request = json!({"op": "subscribe", "id": "all", "streams": bt_api::STREAMS});
        tell(&mut subscriber, &request).await;
        let mut reply = String::new();
        subscriber.read_line(&mut reply).await.unwrap();
        assert!(reply.contains(r#""ok":true"#), "{reply}");
        let reply = world.ask_the_bus("Subscribe", &(bt_api::STREAMS,));
        let reply = reply.await.unwrap().unwrap();
        assert!(reply.contains(r#""ok":true"#), "{reply}");
        subscriber
    }

    /// The key of the device that is paired, and near.
    pub fn lantern(&self) -> String {
        let devices = &mut self.snapshot.devices.iter();
        let lantern = devices.find(|it| it.identity.address == "02:00:00:00:00:01");
        lantern.unwrap().key.clone()
    }

    /// What makes the lantern connect.
    pub fn a_connection(&self) -> DeviceOperationParams {
        DeviceOperationParams {
            key: self.lantern(),
            operation: DeviceOperation::Connect {
                power_on: Param::default(),
                trust: Param::default(),
                wait_for_services: Param::default(),
            },
        }
    }

    /// Returns when it is connected, and the next operation would not wait for this one.
    pub async fn connects_the_lantern(&mut self, world: &World) {
        let (key, connection) = (self.lantern(), self.a_connection());
        let caller = &mut self.caller;
        ask::<OperateDevice>(caller, &connection).await.unwrap();
        until("the connection", async || {
            let now = ask::<GetRequests>(caller, &json!({})).await;
            now.unwrap().operations.active.is_empty()
                && world.remembered()["connected_device_keys"] == json!([key])
        })
        .await;
    }

    pub fn study(&self) -> String {
        let adapters = &mut self.snapshot.adapters.iter();
        let study = adapters.find(|it| it.address == "02:00:00:00:00:A0");
        study.unwrap().key.clone()
    }

    /// Returns when the file is on its way.
    pub async fn sends_a_file(&mut self, world: &World) {
        let file = self.a_file(world);
        ask::<SendFile>(&mut self.caller, &file).await.unwrap();
        until("the file", async || world.asked().contains(&"SendFile")).await;
    }

    pub fn a_file(&self, world: &World) -> ObexSend {
        ObexSend {
            device_key: self.lantern(),
            path: world.home.join("star.txt").to_str().unwrap().into(),
        }
    }

    /// Does `meanwhile` while the daemon stops, when it has refused all calls. It still
    /// waits for obexd to cancel the file that its caller on the socket has sent.
    pub async fn stop_while(self, world: &World, meanwhile: impl AsyncFnOnce()) {
        world.radio.held.hold("Cancel");
        self.stop.send(()).unwrap();
        world.is_held("Cancel").await;
        let refused = world.ask_on_the_bus::<GetRequests>(&json!({}));
        assert!(refused.await.unwrap().is_err());
        meanwhile().await;
        world.radio.held.answer("Cancel");
        end_of(self.run).await.unwrap();
        drop(self.caller);
        world.nothing_is_left(&self.before).await;
    }

    /// Returns when `run` has, and asserts that nothing is left. How long the stop takes is
    /// up to the disk too, for the last file.
    pub async fn stop(self, world: &World) {
        let before = self.ended().await;
        world.nothing_is_left(&before).await;
    }

    /// Returns when `run` has.
    pub async fn ended(self) -> Baseline {
        self.stop.send(()).unwrap();
        end_of(self.run).await.unwrap();
        self.before
    }
}

/// The reply, or nothing if the call was refused.
pub async fn ask<C: Call>(
    stream: &mut BufReader<UnixStream>,
    params: &C::Params,
) -> Option<C::Result>
where
    C::Params: Serialize,
    C::Result: DeserializeOwned,
{
    let request = ClientMessage::call::<C>("1", params, None).unwrap();
    tell(stream, &request).await;
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        match ServerMessage::parse(&line).unwrap() {
            ServerMessage::Response {
                result: Ok(reply), ..
            } => return read_result::<C>(API, reply.get()).ok(),
            ServerMessage::Event { .. } => {}
            other => panic!("{other:?}"),
        }
    }
}

/// The next line that the daemon writes.
pub async fn line(stream: &mut BufReader<UnixStream>) -> serde_json::Value {
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

pub async fn tell(stream: &mut BufReader<UnixStream>, message: &impl Serialize) {
    let line = serde_json::to_string(message).unwrap() + "\n";
    stream.get_mut().write_all(line.as_bytes()).await.unwrap();
}

pub async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let since = Instant::now();
    while !done().await {
        assert!(since.elapsed() < Duration::from_secs(10), "never: {what}");
        sleep(Duration::from_millis(5)).await;
    }
}
