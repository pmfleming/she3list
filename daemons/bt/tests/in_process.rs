//! The daemon as a library call: no binary, no signal. The test runs itself again as a
//! child with nothing of the host in its environment, because the buses are found through
//! the environment, which belongs to the whole process. BlueZ and obexd are made up, on a
//! private bus; there is no PipeWire.
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use bt_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{GetSnapshot, OperateDevice, Scan},
    params::{DeviceOperation, DeviceOperationParams, ScanParams},
    read_result,
};
use bt_daemon::Config;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::oneshot,
    time::{sleep, timeout},
};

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
/// The library `bluer` leaves tasks of its own waiting for each of its sessions, and with
/// them the session's connection to the system bus: ending a session stops the task that
/// reads the connection, which the others wait for. There are always two, and one more for
/// each adapter whose search it was just ending. The daemon has one session for each time
/// that BlueZ appears.
const LEFT_BY_BLUER: usize = 4;

#[test]
fn the_library_runs_and_stops_without_the_binary() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
        return runtime.block_on(async {
            timeout(DEADLINE, start_ask_stop()).await.expect("hung");
        });
    }
    let files = tempfile::tempdir().unwrap();
    std::fs::set_permissions(files.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let home = files.path().canonicalize().unwrap();
    let bus = test_bus::Bus::new();
    let radio = bluez::Radio {
        // So that an operation still runs when the daemon stops.
        connects: Arc::new(Mutex::new(bluez::Connects::Never)),
        agent: Arc::default(),
    };
    let _services =
        runtime.block_on(async { (bluez::start(&bus, &radio).await, obexd::start(&bus).await) });
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_library_runs_and_stops_without_the_binary",
            "--nocapture",
        ])
        .env_clear()
        .env(INSIDE, "1")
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

async fn start_ask_stop() {
    let config = Config::from_environment();
    let home = config.runtime_dir.clone().unwrap();
    assert_eq!(config.state_dir, Some(home.join(".local/state/bt-daemon")));
    assert_eq!(config.download_dir, Some(home.join("Downloads")));
    assert!(config.receives_files);
    let socket = home.join("bt-daemon.sock");

    // Twice: the second one needs all that the first one held.
    let mut known = None;
    for run in 1..=2 {
        let (stop, stopped) = oneshot::channel();
        let daemon = tokio::spawn(bt_daemon::run(config.clone(), async {
            let _ = stopped.await;
        }));
        let stream = loop {
            match UnixStream::connect(&socket).await {
                Ok(stream) => break stream,
                Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(10)).await,
                Err(_) => panic!("the daemon ended: {:?}", daemon.await),
            }
        };
        let mut stream = BufReader::new(stream);
        // Refused until the daemon has found BlueZ.
        let snapshot = loop {
            match ask::<GetSnapshot>(&mut stream, &json!({})).await {
                Some(reply) => break reply.snapshot,
                None => sleep(Duration::from_millis(10)).await,
            }
        };
        let device = snapshot.devices.iter().find(|it| it.state.paired).unwrap();
        // The identity was kept in the files of the first one.
        assert_eq!(*known.get_or_insert(device.key.clone()), device.key);

        // An operation and a search that are still on when the daemon stops.
        let connect = DeviceOperation::Connect {
            power_on: None.into(),
            trust: None.into(),
            wait_for_services: None.into(),
        };
        let connect = DeviceOperationParams {
            key: device.key.clone(),
            operation: connect,
        };
        let operation = ask::<OperateDevice>(&mut stream, &connect).await.unwrap();
        assert_eq!(operation.operation, "connect");
        let search = ScanParams::Start {
            adapter_key: None,
            timeout_ms: 60_000,
        };
        ask::<Scan>(&mut stream, &search).await.unwrap();

        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
        nothing_is_left(&socket, run).await;
    }

    // A stop from before the start is not lost.
    bt_daemon::run(config, std::future::ready(()))
        .await
        .unwrap();
    nothing_is_left(&socket, 3).await;
}

/// The socket is gone at once. What was told to end may need a moment more.
async fn nothing_is_left(socket: &Path, sessions: usize) {
    assert!(!socket.exists(), "the socket is still there");
    let tasks = tokio::runtime::Handle::current().metrics();
    let ended = async {
        while tasks.num_alive_tasks() > sessions * LEFT_BY_BLUER || !threads().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    if timeout(Duration::from_secs(5), ended).await.is_err() {
        let (tasks, threads) = (tasks.num_alive_tasks(), threads());
        panic!("still there: {tasks} tasks, threads {threads:?}");
    }
}

/// The names of the threads that the daemon started itself.
fn threads() -> Vec<String> {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|thread| std::fs::read_to_string(thread.unwrap().path().join("comm")).ok())
        .filter(|name| name.starts_with("bt-"))
        .collect()
}

/// The reply, or nothing if the call was refused.
async fn ask<C: Call>(stream: &mut BufReader<UnixStream>, params: &C::Params) -> Option<C::Result>
where
    C::Params: Serialize,
    C::Result: DeserializeOwned,
{
    let request = ClientMessage::call::<C>("1", params, None).unwrap();
    let line = serde_json::to_string(&request).unwrap() + "\n";
    stream.get_mut().write_all(line.as_bytes()).await.unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    match ServerMessage::parse(&line).unwrap() {
        ServerMessage::Response {
            result: Ok(reply), ..
        } => read_result::<C>(API, reply.get()).ok(),
        other => panic!("{other:?}"),
    }
}
