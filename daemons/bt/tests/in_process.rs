//! The daemon as a library call: no binary, no signal. Each test runs itself again as a
//! child with nothing of the host in its environment, because the buses are found through
//! the environment, which belongs to the whole process. BlueZ and obexd are made up, on a
//! private bus; there is no PipeWire.
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bt_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{GetSnapshot, SendFile},
    model::Snapshot,
    params::ObexSend,
    read_result,
};
use bt_daemon::Config;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::oneshot,
    task::JoinHandle,
    time::{sleep, timeout},
};
use zbus::OwnedObjectPath;

#[allow(dead_code)]
#[path = "wire_text/bluez.rs"]
mod bluez;
#[allow(dead_code)]
#[path = "wire_text/obexd.rs"]
mod obexd;
#[allow(dead_code)]
#[path = "../src/test_bus.rs"]
mod test_bus;

const INSIDE: &str = "BT_DAEMON_TEST_IN_PROCESS";
/// Ends a hung test; nothing waits for this long.
const DEADLINE: Duration = Duration::from_secs(60);
/// More than the daemon needs to stop, less than it gives BlueZ.
const SOON: Duration = Duration::from_secs(2);

/// Runs `test` in a child. What is made up runs there too, on threads of its own.
fn alone<F: Future<Output = ()>>(name: &str, test: impl FnOnce(World) -> F) {
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
        let made_up = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let caller = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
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
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env_clear()
        .env(INSIDE, &bus.address)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("PIPEWIRE_REMOTE", "bt-daemon-test-no-server")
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
struct World {
    _bluez: zbus::Connection,
    obexd: zbus::Connection,
    desk: obexd::Desk,
    /// Somebody else on the bus.
    stranger: zbus::Connection,
    config: Config,
    home: PathBuf,
}

impl World {
    async fn start() -> Self {
        let address = std::env::var(INSIDE).unwrap();
        let connect = || zbus::connection::Builder::address(address.as_str());
        let radio = bluez::Radio {
            // So that an operation still runs when the daemon stops.
            connects: Arc::new(Mutex::new(bluez::Connects::Never)),
            agent: Arc::default(),
            held: Default::default(),
        };
        let desk = obexd::Desk::default();
        let bluez = bluez::serve(connect(), &radio).await;
        let obexd = obexd::serve(connect(), &desk).await;
        obexd.request_name("org.bluez.obex").await.unwrap();
        let config = Config::from_environment();
        let home = config.runtime_dir.clone().unwrap();
        assert_eq!(config.state_dir, Some(home.join(".local/state/bt-daemon")));
        assert_eq!(config.download_dir, Some(home.join("Downloads")));
        assert!(config.receives_files);
        std::fs::write(home.join("star.txt"), "twinkle").unwrap();
        Self {
            obexd,
            stranger: connect().build().await.unwrap(),
            _bluez: bluez,
            desk,
            config,
            home,
        }
    }

    fn asked(&self) -> Vec<&'static str> {
        self.desk.asked.lock().unwrap().clone()
    }

    /// Asserts, as soon as `run` has returned, that its socket is gone, and soon its threads.
    async fn nothing_is_left(&self) {
        assert!(!self.home.join("bt-daemon.sock").exists());
        let gone = || !threads().iter().any(|it| it.starts_with("bt-"));
        until("its threads have ended", async || gone()).await;
    }

    /// The same call on D-Bus.
    fn ask_on_the_bus<C: Call>(&self, params: &C::Params) -> JoinHandle<zbus::Result<String>>
    where
        C::Params: Serialize,
    {
        let bus = self.stranger.clone();
        let params = serde_json::to_string(params).unwrap();
        tokio::spawn(async move {
            let reply = bus
                .call_method(
                    Some(bt_api::BUS_NAME),
                    bt_api::OBJECT_PATH,
                    Some(bt_api::INTERFACE),
                    "Call",
                    &(C::NAME, params),
                )
                .await?;
            reply.body().deserialize()
        })
    }

    /// A device offers a file, and obexd asks the daemon whether it may come.
    fn offers_a_file(&self) -> JoinHandle<zbus::Result<()>> {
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

    /// The files that came or are to come.
    fn downloads(&self) -> usize {
        std::fs::read_dir(self.home.join("Downloads")).map_or(0, Iterator::count)
    }
}

/// The names of all threads of this process.
fn threads() -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|thread| std::fs::read_to_string(thread.unwrap().path().join("comm")).ok())
        .collect();
    names.sort();
    names
}

/// A daemon that runs and has found BlueZ.
struct Daemon {
    stop: oneshot::Sender<()>,
    run: JoinHandle<anyhow::Result<()>>,
    caller: BufReader<UnixStream>,
    snapshot: Arc<Snapshot>,
}

impl Daemon {
    async fn start(world: &World) -> Self {
        let (stop, stopped) = oneshot::channel();
        let run = tokio::spawn(bt_daemon::run(world.config.clone(), async {
            let _ = stopped.await;
        }));
        let stream = loop {
            match UnixStream::connect(world.home.join("bt-daemon.sock")).await {
                Ok(stream) => break stream,
                Err(_) if !run.is_finished() => sleep(Duration::from_millis(10)).await,
                Err(_) => panic!("the daemon ended: {:?}", run.await),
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
        }
    }

    /// The key of the device that is paired, and near.
    fn lantern(&self) -> String {
        let devices = &mut self.snapshot.devices.iter();
        let lantern = devices.find(|it| it.identity.address == "02:00:00:00:00:01");
        lantern.unwrap().key.clone()
    }

    fn a_file(&self, world: &World) -> ObexSend {
        ObexSend {
            device_key: self.lantern(),
            path: world.home.join("star.txt").to_str().unwrap().into(),
        }
    }

    /// Returns when `run` has.
    async fn stop(self) -> Duration {
        let since = Instant::now();
        self.stop.send(()).unwrap();
        self.run.await.unwrap().unwrap();
        since.elapsed()
    }
}

/// The reply, or nothing if the call was refused.
async fn ask<C: Call>(stream: &mut BufReader<UnixStream>, params: &C::Params) -> Option<C::Result>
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

async fn tell(stream: &mut BufReader<UnixStream>, message: &impl Serialize) {
    let line = serde_json::to_string(message).unwrap() + "\n";
    stream.get_mut().write_all(line.as_bytes()).await.unwrap();
}

async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let since = Instant::now();
    while !done().await {
        assert!(since.elapsed() < Duration::from_secs(10), "never: {what}");
        sleep(Duration::from_millis(5)).await;
    }
}

#[test]
fn the_library_runs_and_stops_without_the_binary() {
    alone(
        "the_library_runs_and_stops_without_the_binary",
        async |world| {
            // Twice: the second one needs all that the first one held.
            let mut known = None;
            for _ in 0..2 {
                let daemon = Daemon::start(&world).await;
                // The identity was kept in the files of the first one.
                let lantern = daemon.lantern();
                assert_eq!(*known.get_or_insert(lantern.clone()), lantern);
                daemon.stop().await;
                world.nothing_is_left().await;
            }
            // A stop from before the start is not lost.
            bt_daemon::run(world.config.clone(), std::future::ready(()))
                .await
                .unwrap();
            world.nothing_is_left().await;
        },
    );
}

/// A call is still being answered when the daemon stops: obexd has not yet made the
/// session that `obex.send` asked for. Nothing may go out later that nobody watches.
#[test]
fn a_file_is_not_sent_after_the_daemon_has_stopped() {
    alone(
        "a_file_is_not_sent_after_the_daemon_has_stopped",
        async |world| {
            let daemon = Daemon::start(&world).await;
            world.desk.held.hold("CreateSession");
            let reply = world.ask_on_the_bus::<SendFile>(&daemon.a_file(&world));
            until("CreateSession", async || !world.asked().is_empty()).await;
            daemon.stop().await;
            world.desk.held.release();
            let reply = timeout(SOON, reply).await.expect("no end of the call");
            assert!(reply.unwrap().is_err(), "it was answered");
            sleep(Duration::from_millis(300)).await;
            assert_eq!(world.asked(), ["CreateSession"]);
        },
    );
}

/// A file is on its way when the daemon stops. obexd is told, and its session removed.
#[test]
fn a_file_on_its_way_is_cancelled_at_a_stop() {
    alone("a_file_on_its_way_is_cancelled_at_a_stop", async |world| {
        let mut daemon = Daemon::start(&world).await;
        let file = daemon.a_file(&world);
        ask::<SendFile>(&mut daemon.caller, &file).await.unwrap();
        obexd::advance(&world.obexd, 1, "active", 500).await;
        assert!(daemon.stop().await < SOON);
        let asked = world.asked();
        assert_eq!(
            asked,
            ["CreateSession", "SendFile", "Cancel", "RemoveSession"]
        );
    });
}

/// A device offers a file, and nobody has answered when the daemon stops. The place that
/// was kept for the file is free again.
#[test]
fn an_offered_file_leaves_nothing_at_a_stop() {
    alone("an_offered_file_leaves_nothing_at_a_stop", async |world| {
        let daemon = Daemon::start(&world).await;
        let offer = world.offers_a_file();
        until("the place for the file", async || world.downloads() == 1).await;
        daemon.stop().await;
        assert_eq!(world.downloads(), 0);
        let answer = timeout(SOON, offer).await.expect("no end of the offer");
        assert!(answer.unwrap().is_err(), "it was accepted");
    });
}
