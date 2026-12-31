//! The daemon as a library call: no binary and no signal, with the made-up NetworkManager.
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use nm_api::{
    API, Call, ClientMessage, ServerMessage,
    methods::{NetworkConnectivity, WifiStatus},
    params::EmptyParams,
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
