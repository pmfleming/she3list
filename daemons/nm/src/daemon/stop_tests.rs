//! Every way out of the service releases everything, on a private bus.
use super::*;
use crate::test_support::{
    bus::TestBus,
    workflows::{FakeNm, isolated},
};
use anyhow::{bail, ensure};
use std::os::unix::fs::PermissionsExt;
use tokio::runtime::Handle;

struct Service {
    bus: TestBus,
    runtime: Arc<DaemonRuntime>,
    lanes: [Arc<shelllist_daemon_tokio::BlockingLane>; 2],
    connection: zbus::Connection,
    _peer: crate::test_support::TestPeer,
}
impl Service {
    fn new() -> Result<Self> {
        let bus = TestBus::new()?;
        let FakeNm { nm, peer, .. } = FakeNm::new([], false)?;
        let runtime = DaemonRuntime::start(nm, Handle::current())?;
        let interface = NmDaemonInterface::new(Arc::clone(&runtime), &Handle::current());
        let lanes = [&interface.requests, &interface.controls].map(Arc::clone);
        let connection = crate::sync_dbus::connection::Builder::address(bus.address())
            .name(DBUS_BUS_NAME)
            .serve_at(DBUS_OBJECT_PATH, interface)
            .build()?;
        Ok(Self {
            bus,
            runtime,
            lanes,
            connection: connection.inner().clone(),
            _peer: peer,
        })
    }

    /// Runs the service as `run_daemon` does and returns its error, after
    /// checking that nothing was left running.
    fn stopped_with(
        self,
        export_agent: impl Future<Output = Result<()>>,
        stop: impl Future<Output = ()>,
    ) -> Result<anyhow::Error> {
        let [requests, controls] = self.lanes.each_ref().map(Arc::clone);
        let runtime = Arc::clone(&self.runtime);
        let result = Handle::current().block_on(async {
            serve(self.connection, &self.runtime, export_agent, stop)
                .await
                .and(release(self.runtime, self.lanes).await)
        });
        for lane in [requests, controls] {
            let refused = lane.try_submit(|| {});
            ensure!(
                refused == Err(shelllist_daemon_tokio::LaneError::Closed),
                "a request lane is still open: {refused:?}"
            );
        }
        ensure!(
            runtime
                .call_application(crate::protocol::Method::NetworkState, |_| Ok(()))
                .is_err(),
            "the runtime still takes work"
        );
        let client = self.bus.connect()?;
        let owned: bool = crate::sync_dbus::Proxy::new(
            &client,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )?
        .call("NameHasOwner", &(DBUS_BUS_NAME,))?;
        ensure!(!owned, "the session connection is still open");
        result.err().context("the failure was not reported")
    }
}

#[test]
fn failed_export() -> Result<()> {
    isolated(concat!(module_path!(), "::failed_export"), || {
        let error = Service::new()?
            .stopped_with(async { bail!("export refused") }, std::future::pending())?;
        assert_eq!(error.to_string(), "export refused");
        Ok(())
    })
}

#[test]
fn failed_disconnect() -> Result<()> {
    isolated(concat!(module_path!(), "::failed_disconnect"), || {
        let runtime = std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?);
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))?;
        let service = Service::new()?;
        let connection = service.connection.clone();
        // The object is gone before the daemon removes it, so that step fails. The
        // socket needs the object to start, so that has to be over first.
        let stop = async {
            answered(&runtime.join("nm-daemon.sock")).await;
            connection
                .object_server()
                .remove::<NmDaemonInterface, _>(DBUS_OBJECT_PATH)
                .await
                .unwrap();
        };
        let error = service.stopped_with(async { Ok(()) }, stop)?;
        assert_eq!(error.to_string(), "remove nm-daemon D-Bus object");
        Ok(())
    })
}

/// Returns once the socket listener answers a request.
async fn answered(socket: &std::path::Path) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut peer = loop {
        match tokio::net::UnixStream::connect(socket).await {
            Ok(peer) => break peer,
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(5)).await,
        }
    };
    peer.write_all(b"not a request\n").await.unwrap();
    // An error record or a hang-up: both come from the running listener.
    let _ = peer.read(&mut [0; 1]).await;
}
