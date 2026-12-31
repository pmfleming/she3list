//! D-Bus in the shell: zbus on GPUI's executor, without tokio, also in a build
//! where a daemon in the same workspace has turned on zbus's `tokio` feature.
//!
//! ```text
//! cargo test -p platform --test bus
//!     zbus with its own runtime only
//! cargo test -p platform -p shelllist-daemon-tokio --test bus
//!     zbus with the features of every daemon merged in
//! ```

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};

use futures::{SinkExt as _, StreamExt as _};
use gpui::TestAppContext;

/// A private bus, so that the test never touches the real one.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .arg(concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/tests/bus.conf"
            ))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon, which the development shell has");
        let mut address = String::new();
        let output = daemon.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut address).unwrap();
        Self {
            daemon,
            address: address.trim().into(),
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

async fn connect(address: &str) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::address(address).build().await
}

#[gpui::test]
async fn calls_and_signals_reach_gpui(cx: &mut TestAppContext) {
    // Waiting for real sockets is allowed.
    cx.executor().allow_parking();
    let bus = Bus::start();
    let address = bus.address.clone();
    let watch = async move |mut names: futures::channel::mpsc::Sender<String>| {
        let connection = connect(&address).await.unwrap();
        let bus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
        let mut changes = bus.receive_name_owner_changed().await.unwrap();
        assert!(!bus.list_names().await.unwrap().is_empty());
        // Somebody else comes onto the bus.
        let other = connect(&address).await.unwrap();
        other.request_name("org.example.She3list").await.unwrap();
        while let Some(change) = changes.next().await {
            let name = change.args().unwrap().name().to_string();
            if names.send(name).await.is_err() {
                return;
            }
        }
    };
    let (found, wait) = futures::channel::oneshot::channel();
    let mut found = Some(found);
    let _task = cx.update(|cx| {
        platform::events::listen(cx, 4, watch, move |name: String, _| {
            if name == "org.example.She3list"
                && let Some(found) = found.take()
            {
                let _ = found.send(());
            }
        })
    });
    wait.await.expect("the signal");

    // zbus takes tokio only on a thread that is inside a tokio runtime. The shell
    // has none, whatever features the build was given.
    let threads = std::fs::read_dir("/proc/self/task").unwrap();
    let names = threads.filter_map(|it| std::fs::read_to_string(it.ok()?.path().join("comm")).ok());
    let names: Vec<_> = names.collect();
    assert!(!names.iter().any(|it| it.starts_with("tokio")), "{names:?}");
}
