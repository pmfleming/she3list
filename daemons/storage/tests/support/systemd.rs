//! A session bus of its own, and on it somebody who says what systemd would say about the
//! session. Nothing of the bus of this machine is read, and nothing can be started by it.
use anyhow::{Context as _, Result};
use std::{
    io::{BufRead as _, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
use zbus::{OwnedObjectPath, fdo, interface};

const MANAGER: &str = "/org/freedesktop/systemd1";
const UNIT: &str = "/org/freedesktop/systemd1/unit/graphical_2dsession_2etarget";
const JOB: &str = "/org/freedesktop/systemd1/job/4711";

/// What is known about the session.
#[derive(Clone, Copy, Debug)]
pub enum Says {
    /// It has this job, or none.
    Job(Option<&'static str>),
    /// There is no such unit.
    Unknown,
    /// Nothing, for ever.
    Nothing,
}

pub struct Systemd {
    bus: Child,
    _connection: zbus::Connection,
}

impl Drop for Systemd {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

impl Systemd {
    /// Listens at this socket until it is dropped.
    pub async fn start(socket: &Path, says: Says) -> Result<Self> {
        let config = socket.with_extension("conf");
        std::fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:path={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\"><allow own=\"*\"/>\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/></policy></busconfig>",
                socket.display()
            ),
        )?;
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .context("the tests need dbus-daemon")?;
        let mut address = String::new();
        let said = bus.stdout.take().context("no output")?;
        BufReader::new(said).read_line(&mut address)?;
        let connection = zbus::connection::Builder::address(address.trim())
            .name("org.freedesktop.systemd1")
            .serve_at(MANAGER, Manager(says))
            .serve_at(UNIT, Unit(says))
            .serve_at(JOB, Job(says))
            .build()
            .await?;
        Ok(Self {
            bus,
            _connection: connection,
        })
    }
}

fn path(path: &'static str) -> OwnedObjectPath {
    path.try_into().unwrap()
}

struct Manager(Says);
#[interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    async fn get_unit(&self, name: &str) -> fdo::Result<OwnedObjectPath> {
        match self.0 {
            Says::Nothing => std::future::pending().await,
            Says::Job(_) if name == "graphical-session.target" => Ok(path(UNIT)),
            _ => Err(fdo::Error::Failed(format!("Unit {name} not loaded."))),
        }
    }
}

struct Unit(Says);
#[interface(name = "org.freedesktop.systemd1.Unit")]
impl Unit {
    #[zbus(property)]
    fn job(&self) -> (u32, OwnedObjectPath) {
        match self.0 {
            Says::Job(Some(_)) => (4711, path(JOB)),
            _ => (0, path("/")),
        }
    }
}

struct Job(Says);
#[interface(name = "org.freedesktop.systemd1.Job")]
impl Job {
    #[zbus(property)]
    fn job_type(&self) -> &str {
        match self.0 {
            Says::Job(Some(job)) => job,
            _ => "",
        }
    }
}
