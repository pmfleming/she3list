//! Private bus for owner replacement tests; never reads host bus configuration.
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::sync_dbus::{Connection, connection::Builder};
use anyhow::{Context, Result};

pub(crate) struct TestBus {
    daemon: Option<Child>,
    directory: PathBuf,
    address: String,
}

impl TestBus {
    pub(crate) fn new() -> Result<Self> {
        Self::listening(None)
    }

    /// At an address of the caller's, so that one bus can come after another.
    pub(crate) fn at(address: &str) -> Result<Self> {
        Self::listening(Some(address))
    }

    fn listening(address: Option<&str>) -> Result<Self> {
        let directory = std::env::temp_dir().join(format!(
            "nm-test-bus-{}-{}",
            std::process::id(),
            crate::daemon_runtime::next_request_id("bus"),
        ));
        std::fs::create_dir(&directory)?;
        let mut bus = Self {
            daemon: None,
            directory,
            address: String::new(),
        };
        std::fs::set_permissions(&bus.directory, std::fs::Permissions::from_mode(0o700))?;
        // Nix sandboxes lack /etc/dbus-1/session.conf and /etc/machine-id.
        // No service directories: this bus cannot activate any host services.
        let listen = address
            .map_or_else(
                || format!("unix:tmpdir={}", bus.directory.display()),
                str::to_owned,
            )
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let config = bus.directory.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<busconfig>
          <type>session</type><listen>{listen}</listen><auth>EXTERNAL</auth>
          <policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy>
        </busconfig>"#
            ),
        )?;
        let mut daemon = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(config)
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("start private test bus (requires dbus-daemon)")?;
        let stdout = daemon.stdout.take().context("test bus address pipe")?;
        bus.daemon = Some(daemon);
        BufReader::new(stdout).read_line(&mut bus.address)?;
        anyhow::ensure!(
            !bus.address.trim().is_empty(),
            "private test bus did not start"
        );
        Ok(bus)
    }

    /// The one that the parent of an isolated test runs for it.
    pub(crate) fn of_the_environment() -> Result<Self> {
        Ok(Self {
            daemon: None,
            directory: PathBuf::new(),
            address: std::env::var("DBUS_SESSION_BUS_ADDRESS")?,
        })
    }

    pub(crate) fn address(&self) -> &str {
        self.address.trim()
    }

    pub(crate) fn connect(&self) -> Result<Connection> {
        let connection = Builder::address(self.address());
        // A test can call what it serves here at once, see [`super::TestPeer::new`].
        Ok(connection.serve_at("/", super::TestEndpoint).build()?)
    }

    /// As the daemon connects, with the agent that NetworkManager calls.
    pub(crate) fn connect_daemon(&self) -> Result<Connection> {
        let connection = Builder::address(self.address());
        Ok(crate::daemon_secret::with_agent(connection).build()?)
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        if let Some(daemon) = self.daemon.as_mut() {
            let _ = daemon.kill();
            let _ = daemon.wait();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}
