//! The daemon as a library call: no binary, no signal. The test runs itself again as a
//! child, because the bus and the compositor are found through the environment, which
//! belongs to the whole process.
use std::process::Stdio;

use anyhow::{Context, Result, bail, ensure};
use app_api::{
    API, ClientMessage, ServerMessage, methods, model::ApplicationPage, params::QueryParams,
    read_result,
};
use app_daemon::Config;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    process::Command,
    sync::oneshot,
    time::{Duration, sleep, timeout},
};

use crate::support::{self, DEADLINE, MockCompositor};

const INSIDE: &str = "APP_DAEMON_TEST_IN_PROCESS";

#[tokio::test]
async fn the_library_runs_and_stops_without_the_binary() -> Result<()> {
    if std::env::var_os(INSIDE).is_some() {
        ensure!(
            std::env::var("HYPRLAND_INSTANCE_SIGNATURE")? == "fixture",
            "not in a real session"
        );
        return timeout(DEADLINE, start_ask_stop()).await?;
    }
    let root = tempfile::Builder::new()
        .prefix("ad-test-")
        .tempdir_in("/tmp")?;
    support::directories(root.path())?;
    std::fs::write(
        root.path().join("data/applications/ok.desktop"),
        "[Desktop Entry]\nType=Application\nName=ok\nExec=true\n",
    )?;
    let _compositor = MockCompositor::start(root.path()).await?;
    let (_bus, address) =
        support::private_bus::start(support::tool("dbus-daemon")?, root.path(), DEADLINE).await?;
    let mut again = Command::new(std::env::current_exe()?);
    again.args([
        "--exact",
        "in_process::the_library_runs_and_stops_without_the_binary",
        "--nocapture",
    ]);
    support::environment(&mut again, root.path(), &address, 2);
    let output = again
        .env(INSIDE, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let output = timeout(DEADLINE * 2, output).await??;
    let text = String::from_utf8_lossy(&output.stdout);
    ensure!(
        output.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

async fn start_ask_stop() -> Result<()> {
    let config = Config::from_environment();
    let runtime_dir = config.runtime_dir.clone().context("runtime directory")?;
    let socket = runtime_dir.join("app-daemon.sock");
    let directory = config.store.clone().context("store")?.directory;
    let database = directory.join("she3list.app.db");
    ensure!(!database.exists(), "not a fresh folder: {database:?}");

    let (stop, stopped) = oneshot::channel();
    let daemon = tokio::spawn(app_daemon::run(config, async {
        let _ = stopped.await;
    }));
    let stream = loop {
        match UnixStream::connect(&socket).await {
            Ok(stream) => break stream,
            Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(10)).await,
            Err(_) => bail!("the daemon ended: {:?}", daemon.await),
        }
    };
    let page = refresh(stream).await?;
    ensure!(
        page.applications
            .iter()
            .any(|it| it.identity.id == "ok.desktop")
    );

    let _ = stop.send(());
    daemon.await??;
    ensure!(!socket.exists(), "the socket is still there");
    ensure!(database.is_file(), "nothing was saved");
    Ok(())
}

async fn refresh(stream: UnixStream) -> Result<ApplicationPage> {
    let params = QueryParams {
        query: String::new(),
        category: String::new(),
        generation: 1,
        limit: 10,
    };
    let request = ClientMessage::call::<methods::Refresh>("1", &params, None)?;
    let mut stream = BufReader::new(stream);
    let line = serde_json::to_string(&request)? + "\n";
    stream.get_mut().write_all(line.as_bytes()).await?;
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    match ServerMessage::parse(&line)? {
        ServerMessage::Response {
            result: Ok(reply), ..
        } => Ok(read_result::<methods::Refresh>(API, reply.get())?),
        other => bail!("{other:?}"),
    }
}
