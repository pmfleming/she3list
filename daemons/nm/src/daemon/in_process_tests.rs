//! The daemon as a library call: no binary and no signal, with the made-up NetworkManager.
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use nm_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{NetworkConnectivity, WifiStatus},
    params::{EmptyParams, LogLevel},
    read_result,
    replies::StatusReading,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::oneshot,
    time::sleep,
};

use crate::{
    Config,
    cli::LogsOptions,
    log_store::{LogStore, Record},
    test_support::workflows::{FakeNm, Outcome, isolated_on_bus},
};

#[test]
fn the_library_runs_and_stops_without_the_binary() -> Result<()> {
    isolated_on_bus(
        concat!(
            module_path!(),
            "::the_library_runs_and_stops_without_the_binary"
        ),
        |bus| {
            let fake = FakeNm::on_bus(bus, [])?;
            fake.state.lock().unwrap().current = Some(Outcome::Connected);
            tokio::runtime::Handle::current().block_on(start_ask_stop(Config::from_environment()))
        },
    )
}

async fn start_ask_stop(config: Config) -> Result<()> {
    let folder = config.runtime_dir.as_ref().context("a runtime folder")?;
    let socket = folder.join("nm-daemon.sock");

    // Twice: the second one needs all that the first one held.
    for _ in 0..2 {
        let (stop, stopped) = oneshot::channel::<()>();
        let daemon = tokio::spawn(crate::run(config.clone(), async {
            let _ = stopped.await;
        }));
        let stream = loop {
            match UnixStream::connect(&socket).await {
                Ok(stream) => break stream,
                Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(5)).await,
                Err(_) => return daemon.await?.context("the daemon ended"),
            }
        };
        let mut stream = BufReader::new(stream);
        let status = ask::<WifiStatus>(&mut stream, &EmptyParams {}).await?;
        let StatusReading::Available { status, .. } = status else {
            anyhow::bail!("the daemon does not see the NetworkManager: {status:?}");
        };
        ensure!(status.active, "not connected: {status:?}");
        ask::<NetworkConnectivity>(&mut stream, &EmptyParams {}).await?;

        stop.send(()).ok().context("the daemon does not listen")?;
        daemon.await??;
        ensure!(!socket.exists(), "the socket is still there");
    }

    // A stop from before the start is not lost.
    crate::run(config, std::future::ready(())).await
}

async fn ask<C: Call>(stream: &mut BufReader<UnixStream>, params: &C::Params) -> Result<C::Result>
where
    C::Params: serde::Serialize,
    C::Result: serde::de::DeserializeOwned,
{
    let request = ClientMessage::call::<C>("1", params, None)?;
    let line = serde_json::to_string(&request)? + "\n";
    stream.get_mut().write_all(line.as_bytes()).await?;
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    match ServerMessage::parse(&line)? {
        ServerMessage::Response {
            result: Ok(reply), ..
        } => Ok(read_result::<C>(API, reply.get())?),
        other => anyhow::bail!("{other:?}"),
    }
}

/// `debug logs` asks for as many pages as it needs, and says that the daemon is gone.
#[test]
fn the_command_reads_the_log_of_the_daemon() -> Result<()> {
    isolated_on_bus(
        concat!(module_path!(), "::the_command_reads_the_log_of_the_daemon"),
        |bus| {
            let _fake = FakeNm::on_bus(bus, [])?;
            let mut config = Config::from_environment();
            let written: Vec<_> = (1..=1200).map(numbered).collect();
            let database = config.log_database();
            tokio::runtime::Handle::current().block_on(async {
                let mut store = LogStore::open(&database).await?;
                store.append(&written, 0).await
            })?;
            let (_, guard) = crate::logging::store_layer(database, config.default_log_file())?;
            config.logs = Some(guard.logs());
            tokio::runtime::Handle::current().block_on(read_the_log(config))
        },
    )
}

fn numbered(number: i64) -> Record {
    Record {
        timestamp_ms: number,
        run_ms: 1,
        level: 3,
        target: "nm_daemon::test".into(),
        message: format!("number {number}"),
        fields: r#"{"ssid":"Example"}"#.into(),
    }
}

async fn read_the_log(config: Config) -> Result<()> {
    let (stop, stopped) = oneshot::channel::<()>();
    let daemon = tokio::spawn(crate::run(config.clone(), async {
        let _ = stopped.await;
    }));
    let folder = config.runtime_dir.as_ref().context("a runtime folder")?;
    while UnixStream::connect(folder.join("nm-daemon.sock"))
        .await
        .is_err()
    {
        ensure!(!daemon.is_finished(), "the daemon ended");
        sleep(Duration::from_millis(5)).await;
    }

    let options = LogsOptions {
        since: None,
        level: LogLevel::Debug,
        grep: None,
        limit: 1150,
        follow: false,
        json: false,
    };
    let lines = printed(&config, options.clone()).await?;
    assert_eq!(lines.len(), 1150);
    for (line, number) in lines.iter().zip(51..) {
        assert!(
            line.ends_with(&format!(
                r#"  INFO nm_daemon::test: number {number} ssid="Example""#
            )),
            "{line}"
        );
    }
    let one = LogsOptions {
        grep: Some("NUMBER 1200".into()),
        json: true,
        ..options.clone()
    };
    assert_eq!(
        printed(&config, one).await?,
        [
            r#"{"fields":{"ssid":"Example"},"level":3,"message":"number 1200","run_ms":1,"target":"nm_daemon::test","timestamp_ms":1200}"#
        ]
    );

    stop.send(()).ok().context("the daemon does not listen")?;
    daemon.await??;
    let error = printed(&config, options).await.unwrap_err();
    ensure!(crate::output::is_reported_error(&error), "{error:#}");
    Ok(())
}

async fn printed(config: &Config, options: LogsOptions) -> Result<Vec<String>> {
    let config = config.clone();
    tokio::task::spawn_blocking(move || {
        let mut output = Vec::new();
        crate::logs_command::print(&config, &options, &mut output)?;
        let text = String::from_utf8(output)?;
        Ok(text.lines().map(str::to_owned).collect())
    })
    .await?
}
