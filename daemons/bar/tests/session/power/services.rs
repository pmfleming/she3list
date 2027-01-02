//! What `power-daemon` finds on the system bus and in the folders of the kernel, made up.
use std::{
    collections::HashMap,
    fs,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use anyhow::Result;
use tokio::sync::Notify;
use zbus::OwnedVariant;

use crate::support::Session;

/// What the tests set, and what they look at afterwards.
#[derive(Default)]
pub struct Desktop {
    pub preparing: AtomicBool,
    pub locks: AtomicUsize,
    pub sleeps: AtomicUsize,
    /// The inhibitor that keeps the computer awake, and its other end.
    awake: Mutex<Option<(Inhibitor, UnixStream)>>,
    /// Those of other programs.
    pub inhibitors: Mutex<Vec<Inhibitor>>,
    /// The helper waits with its next writes until it hears this.
    pub hold: AtomicBool,
    pub released: Notify,
    pub writes: AtomicUsize,
    pub denies: AtomicBool,
    profile: Mutex<String>,
    battery_aware: AtomicBool,
    pub capability: Mutex<&'static str>,
}

fn supply(session: &Session) -> PathBuf {
    session.root.path().join("power-supply")
}

fn battery(session: &Session) -> PathBuf {
    supply(session).join("BAT0")
}

/// The battery of the computer, and whether it is plugged in.
pub fn write_power(session: &Session, percentage: u8, plugged: bool) -> Result<()> {
    fs::create_dir_all(supply(session).join("AC"))?;
    fs::create_dir_all(battery(session))?;
    let status = if plugged { "Charging" } else { "Discharging" };
    let energy = u32::from(percentage) * 500_000;
    for (file, text) in [
        ("type", "Battery"),
        ("present", "1"),
        ("status", status),
        ("capacity", &percentage.to_string()),
        ("energy_now", &energy.to_string()),
        ("energy_full", "50000000"),
        ("energy_full_design", "60000000"),
        ("power_now", "9000000"),
        ("charge_behaviour", "[auto] inhibit-charge force-discharge"),
    ] {
        fs::write(battery(session).join(file), format!("{text}\n"))?;
    }
    fs::write(supply(session).join("AC/type"), "Mains\n")?;
    fs::write(
        supply(session).join("AC/online"),
        if plugged { "1\n" } else { "0\n" },
    )?;
    Ok(())
}

fn write_thresholds(battery: &Path, start: u8, end: u8) {
    fs::write(
        battery.join("charge_control_start_threshold"),
        start.to_string(),
    )
    .unwrap();
    fs::write(
        battery.join("charge_control_end_threshold"),
        end.to_string(),
    )
    .unwrap();
}

struct Helper {
    desktop: Arc<Desktop>,
    battery: PathBuf,
}

impl Helper {
    async fn write(&self) -> zbus::fdo::Result<()> {
        if self.desktop.denies.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::AccessDenied("not authorized".into()));
        }
        self.desktop.writes.fetch_add(1, Ordering::SeqCst);
        if self.desktop.hold.load(Ordering::SeqCst) {
            self.desktop.released.notified().await;
        }
        Ok(())
    }
}

#[zbus::interface(name = "org.laufan.BarBatteryHelper1")]
impl Helper {
    async fn set_thresholds(
        &self,
        _battery: &str,
        start: u8,
        end: u8,
    ) -> zbus::fdo::Result<(u8, u8, bool)> {
        self.write().await?;
        write_thresholds(&self.battery, start, end);
        Ok((start, end, true))
    }

    async fn set_thresholds_non_interactive(
        &self,
        battery: &str,
        start: u8,
        end: u8,
    ) -> zbus::fdo::Result<(u8, u8, bool)> {
        self.set_thresholds(battery, start, end).await
    }

    async fn set_charge_behaviour(
        &self,
        _battery: &str,
        behaviour: &str,
    ) -> zbus::fdo::Result<String> {
        self.write().await?;
        let all = ["auto", "inhibit-charge", "force-discharge"];
        let all = all.map(|it| {
            if it == behaviour {
                format!("[{it}]")
            } else {
                it.into()
            }
        });
        fs::write(self.battery.join("charge_behaviour"), all.join(" ")).unwrap();
        Ok(behaviour.into())
    }

    async fn set_charge_behaviour_non_interactive(
        &self,
        battery: &str,
        behaviour: &str,
    ) -> zbus::fdo::Result<String> {
        self.set_charge_behaviour(battery, behaviour).await
    }
}

struct Manager(Arc<Desktop>);

/// What for, who, why, how, and the numbers of the user and of the process.
pub type Inhibitor = (String, String, String, String, u32, u32);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    fn get_session(&self, _id: &str) -> zbus::OwnedObjectPath {
        zbus::OwnedObjectPath::try_from("/org/freedesktop/login1/session/auto").unwrap()
    }

    fn can_suspend(&self) -> String {
        let capability = *self.0.capability.lock().unwrap();
        if capability.is_empty() {
            "yes".into()
        } else {
            capability.into()
        }
    }

    fn can_hibernate(&self) -> &str {
        "na"
    }

    fn can_suspend_then_hibernate(&self) -> &str {
        "na"
    }

    async fn inhibit(
        &self,
        what: String,
        who: String,
        why: String,
        mode: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<zbus::OwnedFd> {
        let bus = zbus::fdo::DBusProxy::new(connection).await?;
        let caller = header.sender().unwrap().to_owned().into();
        let pid = bus.get_connection_unix_process_id(caller).await?;
        let uid = rustix::process::getuid().as_raw();
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        *self.0.awake.lock().unwrap() = Some(((what, who, why, mode, uid, pid), ours));
        Ok(std::os::fd::OwnedFd::from(theirs).into())
    }

    /// An inhibitor is there for as long as somebody holds its other end.
    fn list_inhibitors(&self) -> Vec<Inhibitor> {
        let mut all = self.0.inhibitors.lock().unwrap().clone();
        if self.0.is_kept_awake() {
            let awake = self.0.awake.lock().unwrap();
            all.extend(awake.iter().map(|(inhibitor, _)| inhibitor.clone()));
        }
        all
    }

    fn suspend(&self, _interactive: bool) {
        self.0.sleeps.fetch_add(1, Ordering::SeqCst);
    }

    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        self.0.preparing.load(Ordering::SeqCst)
    }
}

impl Desktop {
    /// Somebody holds the other end of the inhibitor.
    pub fn is_kept_awake(&self) -> bool {
        let awake = self.awake.lock().unwrap();
        awake.as_ref().is_some_and(|(_, ours)| {
            let read = std::io::Read::read(&mut &*ours, &mut [0]);
            read.is_err()
        })
    }
}

struct Login(Arc<Desktop>);

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Login {
    #[zbus(property)]
    fn id(&self) -> &str {
        "test"
    }

    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.0.locks.load(Ordering::SeqCst) > 0
    }

    fn lock(&self) {
        self.0.locks.fetch_add(1, Ordering::SeqCst);
    }
}

struct Profiles(Arc<Desktop>);

fn string(value: &str) -> OwnedVariant {
    OwnedVariant::from(zbus::Str::from(value.to_string()))
}

#[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl Profiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.0.profile.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn set_active_profile(&self, profile: &str) {
        *self.0.profile.lock().unwrap() = profile.into();
    }

    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, OwnedVariant>> {
        let names = ["power-saver", "balanced", "performance"];
        let named = |name: &&str| HashMap::from([("Profile".into(), string(name))]);
        names.iter().map(named).collect()
    }

    #[zbus(property)]
    fn actions_info(&self) -> Vec<HashMap<String, OwnedVariant>> {
        vec![HashMap::from([
            ("Name".into(), string("trickle_charge")),
            ("Enabled".into(), OwnedVariant::from(false)),
        ])]
    }

    fn set_action_enabled(&self, _action: &str, _enabled: bool) {}

    #[zbus(property)]
    fn battery_aware(&self) -> bool {
        self.0.battery_aware.load(Ordering::SeqCst)
    }

    #[zbus(property)]
    async fn set_battery_aware(&self, enabled: bool) {
        self.0.battery_aware.store(enabled, Ordering::SeqCst);
    }
}

/// All of them on the bus of the session, before a daemon is started there.
pub async fn serve(session: &Session) -> Result<Arc<Desktop>> {
    write_power(session, 50, true)?;
    write_thresholds(&battery(session), 75, 80);
    let desktop = Arc::new(Desktop {
        profile: Mutex::new("balanced".into()),
        ..Default::default()
    });
    let helper = Helper {
        desktop: desktop.clone(),
        battery: battery(session),
    };
    let server = session.connection.object_server();
    server.at("/org/laufan/BarBatteryHelper", helper).await?;
    server
        .at("/org/freedesktop/login1", Manager(desktop.clone()))
        .await?;
    let login = Login(desktop.clone());
    server
        .at("/org/freedesktop/login1/session/auto", login)
        .await?;
    server
        .at(
            "/org/freedesktop/UPower/PowerProfiles",
            Profiles(desktop.clone()),
        )
        .await?;
    for name in [
        "org.laufan.BarBatteryHelper",
        "org.freedesktop.login1",
        "org.freedesktop.UPower.PowerProfiles",
    ] {
        session.connection.request_name(name).await?;
    }
    Ok(desktop)
}
