//! After its end the service takes nothing more, and a start that fails leaves nothing.
use shelllist_daemon_tokio::LaneError;

use super::*;
use crate::test_support::bus::TestBus;
use crate::test_support::peer::Peer;
use crate::test_support::workflows::{FakeNm, isolated_on_bus};

fn service(bus: &TestBus, stop: impl Future<Output = ()>) -> Result<(Arc<NmDaemon>, Result<()>)> {
    let fake = FakeNm::on_bus(bus, [])?;
    let config = Config::from_environment();
    let folder = config.runtime_dir.context("a runtime folder")?;
    let tokio = tokio::runtime::Handle::current();
    let runtime = DaemonRuntime::start(fake.nm, tokio.clone())?;
    let system = CloseOnDrop(runtime.network_manager_connection());
    let daemon = tokio.block_on(async { Arc::new(NmDaemon::new(runtime)) });
    let served = tokio.block_on(async {
        let listener = FrameListener::bind(&folder, nm_api::NmDaemon::SOCKET).await?;
        serve(listener, &daemon, &system, stop).await
    });
    tokio.block_on(daemon.shutdown());
    anyhow::ensure!(
        !folder
            .join(format!("{}.sock", nm_api::NmDaemon::SOCKET))
            .exists(),
        "the socket is still there"
    );
    Ok((daemon, served))
}

#[test]
fn what_has_ended_takes_no_more_work() -> Result<()> {
    isolated_on_bus(
        concat!(module_path!(), "::what_has_ended_takes_no_more_work"),
        |bus| {
            let folder = Config::from_environment().runtime_dir;
            let socket = folder.context("a runtime folder")?;
            let socket = socket.join(format!("{}.sock", nm_api::NmDaemon::SOCKET));
            // It stops as soon as somebody had an answer.
            let (daemon, served) = service(bus, async {
                let mut peer = Peer::open(nm_api::NmDaemon, &socket).await.unwrap();
                let status = peer.call::<nm_api::wifi::Status>(&()).await.unwrap();
                assert!(status.is_ok(), "{status:?}");
            })?;
            served?;
            for lane in [&daemon.requests, &daemon.controls] {
                let refused = lane.try_submit(|| {});
                assert_eq!(refused, Err(LaneError::Closed));
            }
            let called = daemon
                .runtime
                .call_read(ErrorOperation::Inventory, |_| Ok(()));
            assert!(called.is_err(), "the runtime still takes work");
            Ok(())
        },
    )
}
