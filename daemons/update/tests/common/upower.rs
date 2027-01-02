//! UPower as a test plays it, on a bus of its own. Nothing here reaches the computer that runs
//! the tests, and nothing of that computer's battery reaches a test.
use super::Fixture;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

/// The words of UPower for the level of a battery: it says "none" of one that is well, and also
/// where there is no battery.
pub const UNKNOWN: u32 = 0;
pub const NONE: u32 = 1;
pub const ENOUGH: u32 = NONE;
pub const LOW: u32 = 3;
const NAME: &str = "org.freedesktop.UPower";
const DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

pub struct UPower {
    _bus: tokio::process::Child,
    connection: zbus::Connection,
    device: Device,
}

#[derive(Clone)]
struct Device {
    level: Arc<AtomicU32>,
    silent: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl Device {
    #[zbus(property)]
    async fn warning_level(&self) -> u32 {
        while self.silent.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.level.load(Ordering::SeqCst)
    }
}

impl UPower {
    /// From now on the worker of `f` asks this one.
    pub async fn play(f: &mut Fixture, level: u32) -> Self {
        let upower = Self::not_there(f, level).await;
        upower.comes().await;
        upower
    }

    /// The bus is there, and nobody on it is UPower yet.
    pub async fn not_there(f: &mut Fixture, level: u32) -> Self {
        let root = f.root().join("bus");
        let patience = Duration::from_secs(20);
        let started = crate::private_bus::start("dbus-daemon", &root, patience);
        let (bus, address) = started.await.unwrap();
        let device = Device {
            level: Arc::new(level.into()),
            silent: Arc::default(),
        };
        let connection = zbus::connection::Builder::address(address.as_str())
            .serve_at(DEVICE, device.clone())
            .build()
            .await
            .unwrap();
        f.config.system_bus = Some(address);
        Self {
            _bus: bus,
            connection,
            device,
        }
    }

    pub async fn comes(&self) {
        self.connection.request_name(NAME).await.unwrap();
    }

    pub async fn goes(&self) {
        assert!(self.connection.release_name(NAME).await.unwrap());
    }

    /// It is there and answers nobody.
    pub fn is_silent(&self, silent: bool) {
        self.device.silent.store(silent, Ordering::SeqCst);
    }

    pub async fn becomes(&self, level: u32) {
        self.device.level.store(level, Ordering::SeqCst);
        let server = self.connection.object_server();
        let device = server.interface::<_, Device>(DEVICE).await.unwrap();
        let told = device.get().await;
        let told = told.warning_level_changed(device.signal_emitter());
        told.await.unwrap();
    }
}
