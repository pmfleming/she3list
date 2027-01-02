//! UPower as a test plays it, on a bus of its own. Nothing here reaches the computer that runs
//! the tests, and nothing of that computer's battery reaches a test.
use super::Fixture;
use std::time::Duration;

pub const ENOUGH: u32 = 1;
pub const LOW: u32 = 3;
const DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

pub struct UPower {
    _bus: tokio::process::Child,
    connection: zbus::Connection,
}

struct Device(u32);

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl Device {
    #[zbus(property)]
    fn warning_level(&self) -> u32 {
        self.0
    }
}

impl UPower {
    /// From now on the worker of `f` asks this one.
    pub async fn play(f: &mut Fixture, level: u32) -> Self {
        let root = f.root().join("bus");
        let patience = Duration::from_secs(20);
        let started = crate::private_bus::start("dbus-daemon", &root, patience);
        let (bus, address) = started.await.unwrap();
        let connection = zbus::connection::Builder::address(address.as_str())
            .name("org.freedesktop.UPower")
            .serve_at(DEVICE, Device(level))
            .build()
            .await
            .unwrap();
        f.config.system_bus = Some(address);
        Self {
            _bus: bus,
            connection,
        }
    }

    pub async fn becomes(&self, level: u32) {
        let server = self.connection.object_server();
        let device = server.interface::<_, Device>(DEVICE).await.unwrap();
        let mut now = device.get_mut().await;
        now.0 = level;
        let told = now.warning_level_changed(device.signal_emitter());
        told.await.unwrap();
    }
}
