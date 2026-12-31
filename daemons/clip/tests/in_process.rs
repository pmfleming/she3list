//! The daemon as a library call: no binary, no signal. The test runs itself again as a
//! child with nothing of the host in its environment, because the bus is found through
//! the environment, which belongs to the whole process. The folders and the bus are its
//! own; there is no compositor, and capture is paused.
use std::{
    io::{BufRead, BufReader},
    os::unix::fs::DirBuilderExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

use clip_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{GetSettings, HistoryQuery, SetPaused, UpdateSettings, WipeCommit, WipePrepare},
    params::{PauseParams, QueryParams, SettingsUpdate, WipeParams},
    read_result,
};
use clip_daemon::{
    Config,
    history_store::{HistoryStore, StorePolicy},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::oneshot,
    time::{sleep, timeout},
};

const INSIDE: &str = "CLIP_DAEMON_TEST_IN_PROCESS";
/// Ends a hung test; nothing waits for this long.
const DEADLINE: Duration = Duration::from_secs(60);

struct Bus(Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn private_bus(root: &Path) -> (Bus, String) {
    let mut bus = Bus(Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/test_support/owner-session.conf"
        ))
        .args(["--nofork", "--nopidfile", "--print-address=1"])
        .arg(format!("--address=unix:path={}/bus", root.display()))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap());
    let mut address = String::new();
    let mut said = BufReader::new(bus.0.stdout.take().unwrap());
    said.read_line(&mut address).unwrap();
    assert!(!address.is_empty(), "the private bus did not start");
    (bus, address.trim().into())
}

#[test]
fn the_library_runs_and_stops_without_the_binary() {
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        return runtime.block_on(async {
            timeout(DEADLINE, start_ask_stop()).await.expect("hung");
        });
    }
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().canonicalize().unwrap().join("run");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&runtime)
        .unwrap();
    let (_bus, address) = private_bus(root.path());
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_library_runs_and_stops_without_the_binary",
            "--nocapture",
        ])
        .env_clear()
        .env(INSIDE, "1")
        .env("HOME", root.path())
        .env("XDG_RUNTIME_DIR", runtime)
        .env("DBUS_SESSION_BUS_ADDRESS", address)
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
    let socket = config
        .runtime_dir
        .as_deref()
        .unwrap()
        .join("clip-daemon.sock");
    let database = config.history.clone().unwrap();
    assert!(!database.exists(), "not a fresh folder: {database:?}");
    remember(&database, "Something from before");

    // Twice: the second one needs all that the first one held.
    for _ in 0..2 {
        let (stop, stopped) = oneshot::channel();
        let daemon = tokio::spawn(clip_daemon::run(config.clone(), async {
            let _ = stopped.await;
        }));
        let stream = loop {
            match UnixStream::connect(&socket).await {
                Ok(stream) => break stream,
                Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(10)).await,
                Err(_) => panic!("the daemon ended: {:?}", daemon.await),
            }
        };
        let mut stream = tokio::io::BufReader::new(stream);
        let settings = ask::<GetSettings>(&mut stream, &json!({})).await;
        assert_eq!(settings.capture.paused, Some(true));
        assert!(settings.retention.synchronized);
        let page = ask::<HistoryQuery>(&mut stream, &QueryParams::default()).await;
        assert_eq!(page.history.total, 1);
        assert_eq!(page.history.entries[0].preview, "Something from before");

        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
        assert!(!socket.exists(), "the socket is still there");
    }

    // A stop from before the start is not lost.
    clip_daemon::run(config.clone(), std::future::ready(()))
        .await
        .unwrap();
    HistoryStore::open(&database).unwrap().shutdown().unwrap();

    // A damaged history is the person's to decide about: the daemon runs without, says so,
    // and touches nothing, however often it starts.
    let whole = std::fs::read(&database).unwrap();
    let folder = database.parent().unwrap();
    let content = folder.join("history.db-contents");
    std::fs::write(content.join("0".repeat(32)), "made-up content").unwrap();
    for damaged in [
        Some(b"no history at all".as_slice()),
        Some(&whole[..9000]),
        None,
    ] {
        match damaged {
            Some(bytes) => std::fs::write(&database, bytes).unwrap(),
            None => std::fs::remove_file(&database).unwrap(),
        }
        let before = files(folder);
        for _ in 0..2 {
            let (stop, stopped) = oneshot::channel();
            let daemon = tokio::spawn(clip_daemon::run(config.clone(), async {
                let _ = stopped.await;
            }));
            let mut stream = tokio::io::BufReader::new(loop {
                match UnixStream::connect(&socket).await {
                    Ok(stream) => break stream,
                    Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(10)).await,
                    Err(_) => panic!("the daemon ended: {:?}", daemon.await),
                }
            });
            let health = ask::<GetSettings>(&mut stream, &json!({})).await;
            let error = health.retention.error.unwrap();
            assert!(error.contains("history is damaged"), "{error}");
            assert!(health.retention.effective.is_none());
            let refused = refusal::<HistoryQuery>(&mut stream, &QueryParams::default()).await;
            assert!(refused.contains("history-unavailable"), "{refused}");
            assert!(refused.contains("history is damaged"), "{refused}");
            // Not even if the person wants to record, or to wipe.
            let paused = PauseParams {
                paused: false,
                private_mode: false,
            };
            let limits = SettingsUpdate {
                max_entries: Some(7),
                ..SettingsUpdate::default()
            };
            let saved = || std::fs::read(config.settings.as_ref().unwrap()).ok();
            let settings = saved();
            for refused in [
                refusal::<SetPaused>(&mut stream, &paused).await,
                refusal::<UpdateSettings>(&mut stream, &limits).await,
            ] {
                assert!(refused.contains("history is damaged"), "{refused}");
            }
            // A call that is refused has saved nothing.
            assert_eq!(saved(), settings);
            let challenge = ask::<WipePrepare>(&mut stream, &json!({})).await;
            let wipe = WipeParams {
                challenge_id: challenge.id,
                response: clip_api::WIPE.into(),
            };
            let refused = refusal::<WipeCommit>(&mut stream, &wipe).await;
            assert!(refused.contains("history is damaged"), "{refused}");
            stop.send(()).unwrap();
            daemon.await.unwrap().unwrap();
            assert_eq!(files(folder), before);
        }
    }
}

/// Every file of the history, with its content.
fn files(folder: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        if path.is_dir() {
            all.extend(files(&path));
        } else {
            all.insert(path.clone(), std::fs::read(path).unwrap());
        }
    }
    all
}

fn remember(database: &Path, text: &str) {
    let store = HistoryStore::open(database).unwrap();
    store
        .apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
    store.insert("text/plain", text.as_bytes()).unwrap();
    store.shutdown().unwrap();
}

async fn ask<C: Call>(
    stream: &mut tokio::io::BufReader<UnixStream>,
    params: &C::Params,
) -> C::Result
where
    C::Params: Serialize,
    C::Result: DeserializeOwned,
{
    match answer::<C>(stream, params).await {
        Ok(result) => result,
        Err(refused) => panic!("{refused}"),
    }
}

async fn refusal<C: Call>(
    stream: &mut tokio::io::BufReader<UnixStream>,
    params: &C::Params,
) -> String
where
    C::Params: Serialize,
    C::Result: DeserializeOwned,
{
    let refused = answer::<C>(stream, params).await.err();
    refused.expect(C::NAME)
}

async fn answer<C: Call>(
    stream: &mut tokio::io::BufReader<UnixStream>,
    params: &C::Params,
) -> Result<C::Result, String>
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
        } => read_result::<C>(API, reply.get()).map_err(|error| format!("{error:?}")),
        other => panic!("{other:?}"),
    }
}
