use std::{
    collections::BTreeSet,
    fs::{self, File},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::{mpsc, watch},
    task::JoinSet,
    time::{Instant, sleep_until},
};

use crate::{model::OsdHardwareState, state::StateStore};

const LED_ROOT: &str = "/sys/class/leds";
// Most LED drivers do not notify on `brightness` changes, so they are polled,
// and only while some subscriber is watching the OSD hardware stream.
// Keyboard-lock LEDs created by the input subsystem (`inputN::capslock`) only
// return a cached kernel value, so they are read inline at an OSD-responsive
// rate. Other drivers may query firmware on every read (ThinkPad keyboard
// backlight is an ACPI call), so they are read on the blocking pool as a slow
// safety net, and immediately whenever the driver offers `brightness_hw_changed`.
// A firmware change (the user cycling the backlight) briefly speeds that tier up.
const INPUT_INTERVAL: Duration = Duration::from_millis(100);
// 500 ms bounds the keyboard-backlight OSD delay after Fn+Space on drivers
// without `brightness_hw_changed` (thinkpad_acpi): two ACPI reads a second,
// and only while the OSD stream is subscribed.
const FIRMWARE_INTERVAL: Duration = Duration::from_millis(500);
const FIRMWARE_ACTIVE_INTERVAL: Duration = Duration::from_millis(250);
const FIRMWARE_ACTIVE_WINDOW: Duration = Duration::from_secs(5);
// udev `leds` add/remove events drive discovery. The fallback only catches a
// missed event, and is shorter when no udev monitor is available.
const DISCOVERY_FALLBACK: Duration = Duration::from_secs(600);
const DISCOVERY_FALLBACK_WITHOUT_UDEV: Duration = Duration::from_secs(30);

pub(crate) async fn monitor(state: StateStore) {
    // A test says where its own are.
    let root = std::env::var_os("BAR_DAEMON_LED_ROOT").unwrap_or_else(|| LED_ROOT.into());
    monitor_with(state, PathBuf::from(root), led_uevents()).await;
}

/// LED class hotplug from kernel uevents (netlink group 1, readable without
/// privilege), the source udev itself consumes. Read directly so the bar owner
/// links no libudev. The channel closes if the socket is unavailable or fails,
/// and discovery then falls back to polling.
fn led_uevents() -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel(1);
    match uevent_socket() {
        Ok(socket) => {
            tokio::spawn(forward_led_uevents(socket, sender));
        }
        Err(error) => {
            tracing::warn!(%error, "LED hotplug events unavailable; LED discovery polls");
        }
    }
    receiver
}

fn uevent_socket() -> std::io::Result<AsyncFd<std::os::fd::OwnedFd>> {
    use rustix::net::{AddressFamily, SocketFlags, SocketType, bind, netlink, socket_with};
    let socket = socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        Some(netlink::KOBJECT_UEVENT),
    )?;
    bind(&socket, &netlink::SocketAddrNetlink::new(0, 1))?;
    // SAFETY: the AsyncFd owns the socket, whose descriptor stays open and
    // unchanged until the AsyncFd drops.
    unsafe { AsyncFd::register_with_interest(socket, Interest::READABLE) }
        .map_err(std::io::Error::from)
}

async fn forward_led_uevents(socket: AsyncFd<std::os::fd::OwnedFd>, sender: mpsc::Sender<()>) {
    use rustix::{
        io::Errno,
        net::{RecvFlags, recv},
    };
    let mut buffer = vec![0_u8; 8192];
    loop {
        let Ok(mut ready) = socket.readable().await else {
            return;
        };
        // Drain a burst; one rediscovery covers it.
        let mut leds = false;
        loop {
            match recv(socket.get_ref(), &mut buffer[..], RecvFlags::empty()) {
                Ok((size, _)) => leds |= is_led_uevent(&buffer[..size.min(buffer.len())]),
                Err(Errno::AGAIN) => {
                    ready.clear_ready();
                    break;
                }
                // The kernel dropped messages: an LED event may be among them.
                Err(Errno::NOBUFS) => leds = true,
                Err(Errno::INTR) => {}
                Err(error) => {
                    tracing::warn!(%error, "LED hotplug events stopped; LED discovery polls");
                    return;
                }
            }
        }
        if leds && let Err(mpsc::error::TrySendError::Closed(())) = sender.try_send(()) {
            return;
        }
    }
}

/// A kernel uevent is `ACTION@DEVPATH` followed by NUL-separated `KEY=VALUE`s.
fn is_led_uevent(message: &[u8]) -> bool {
    message
        .split(|byte| *byte == 0)
        .any(|field| field == b"SUBSYSTEM=leds")
}

async fn monitor_with(state: StateStore, root: PathBuf, hotplug: mpsc::Receiver<()>) {
    let mut demand = state.osd_hardware_demand();
    let mut monitor = HardwareMonitor::new(state, root.into(), hotplug);
    // Nobody is watching: no timers and no sysfs or firmware reads.
    while wait_for_demand(&mut demand).await {
        if !monitor.watch(&mut demand).await {
            return;
        }
    }
}

/// Returns false once the demand channel has closed.
async fn wait_for_demand(demand: &mut watch::Receiver<usize>) -> bool {
    while *demand.borrow_and_update() == 0 {
        if demand.changed().await.is_err() {
            return false;
        }
    }
    true
}

struct HardwareMonitor {
    state: StateStore,
    root: Arc<Path>,
    changes: mpsc::Sender<()>,
    hardware: mpsc::Receiver<()>,
    hotplug: mpsc::Receiver<()>,
    hotplug_open: bool,
    watchers: JoinSet<()>,
    reader: LedReader,
    discovered: bool,
    published: Option<OsdHardwareState>,
    schedule: Schedule,
}

impl HardwareMonitor {
    fn new(state: StateStore, root: Arc<Path>, hotplug: mpsc::Receiver<()>) -> Self {
        let (changes, hardware) = mpsc::channel(1);
        Self {
            state,
            root,
            changes,
            hardware,
            hotplug,
            hotplug_open: true,
            watchers: JoinSet::new(),
            reader: LedReader::default(),
            discovered: false,
            published: None,
            schedule: Schedule::new(Instant::now()),
        }
    }

    /// Polls while subscribed. Returns false once the demand channel has closed.
    async fn watch(&mut self, demand: &mut watch::Receiver<usize>) -> bool {
        // Resume with a fresh read of every tier. Hotplug seen while paused
        // forces a rebuild; otherwise only a changed LED set does.
        let mut rescan = if self.discovered {
            Rescan::IfChanged
        } else {
            Rescan::Always
        };
        while self.hotplug.try_recv().is_ok() {
            rescan = Rescan::Always;
        }
        while self.hardware.try_recv().is_ok() {}
        self.schedule = Schedule::new(Instant::now());
        let mut next = Some(Poll::Discover(rescan));
        loop {
            if let Some(poll) = next.take() {
                let value = self.poll(poll).await;
                self.publish(value).await;
            }
            next = tokio::select! {
                biased;
                changed = demand.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                    if *demand.borrow_and_update() == 0 {
                        return true;
                    }
                    None
                }
                event = self.hotplug.recv(), if self.hotplug_open => self.hotplug_event(event),
                () = sleep_until(self.schedule.discover) => Some(Poll::Discover(Rescan::IfChanged)),
                Some(()) = self.hardware.recv() => Some(Poll::Firmware),
                () = sleep_until(self.schedule.firmware), if self.reader.has(Tier::Firmware) => Some(Poll::Firmware),
                () = sleep_until(self.schedule.input), if self.reader.has(Tier::Input) => Some(Poll::Input),
            };
        }
    }

    fn hotplug_event(&mut self, event: Option<()>) -> Option<Poll> {
        if event.is_some() {
            return Some(Poll::Discover(Rescan::Always));
        }
        self.hotplug_open = false;
        self.schedule.discover = self
            .schedule
            .discover
            .min(Instant::now() + DISCOVERY_FALLBACK_WITHOUT_UDEV);
        None
    }

    async fn poll(&mut self, poll: Poll) -> OsdHardwareState {
        let now = Instant::now();
        match poll {
            Poll::Input => {
                self.reader.refresh(Tier::Input);
                self.schedule.input = now + INPUT_INTERVAL;
                self.reader.read_state()
            }
            Poll::Firmware => self.sample(now, None).await,
            Poll::Discover(rescan) => self.sample(now, Some(rescan)).await,
        }
    }

    /// Firmware-backed sysfs reads must never run on a Tokio worker.
    async fn sample(&mut self, now: Instant, rescan: Option<Rescan>) -> OsdHardwareState {
        let reader = std::mem::take(&mut self.reader);
        let directory = Arc::clone(&self.root);
        let result = tokio::task::spawn_blocking(move || reader.sample(&directory, rescan)).await;
        let failed = result.is_err();
        let sample = result.unwrap_or_else(Sample::lost);
        self.reader = sample.reader;
        if let Some(files) = sample.notifications {
            // Dropping the old set cancels readiness waits and closes old fds.
            self.watchers = hardware_watchers(files, &self.changes);
            self.discovered = true;
        }
        // Reap failed watches; hotplug rediscovery retries them.
        while self.watchers.try_join_next().is_some() {}
        self.schedule.firmware_sampled(now, sample.firmware_changed);
        if rescan.is_some() {
            self.schedule.input = now + INPUT_INTERVAL;
            self.schedule.discover = now
                + if self.hotplug_open {
                    DISCOVERY_FALLBACK
                } else {
                    DISCOVERY_FALLBACK_WITHOUT_UDEV
                };
        }
        if failed {
            // The reader was lost with the worker; rediscover soon.
            self.schedule.discover = now + DISCOVERY_FALLBACK_WITHOUT_UDEV;
        }
        sample.value
    }

    /// An unchanged sample needs no snapshot write lock.
    async fn publish(&mut self, value: OsdHardwareState) {
        if self.published.as_ref() != Some(&value) {
            self.published = Some(value.clone());
            self.state.update_osd_hardware(value).await;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rescan {
    /// A udev event or a resume after unobserved hotplug: rebuild everything.
    Always,
    /// Fallback: reopen files and rebuild watchers only if the LED set changed
    /// or a read failed since the last discovery.
    IfChanged,
}

enum Poll {
    Discover(Rescan),
    Firmware,
    Input,
}

struct Schedule {
    input: Instant,
    firmware: Instant,
    discover: Instant,
    firmware_active_until: Option<Instant>,
}

impl Schedule {
    fn new(now: Instant) -> Self {
        Self {
            input: now,
            firmware: now,
            discover: now,
            firmware_active_until: None,
        }
    }

    fn firmware_sampled(&mut self, now: Instant, changed: bool) {
        if changed {
            self.firmware_active_until = Some(now + FIRMWARE_ACTIVE_WINDOW);
        }
        let active = self.firmware_active_until.is_some_and(|until| now < until);
        self.firmware = now
            + if active {
                FIRMWARE_ACTIVE_INTERVAL
            } else {
                FIRMWARE_INTERVAL
            };
    }
}

struct Sample {
    reader: LedReader,
    /// New `brightness_hw_changed` files whenever the reader was rebuilt.
    notifications: Option<Vec<File>>,
    /// A firmware LED changed from one known value to another.
    firmware_changed: bool,
    value: OsdHardwareState,
}

impl Sample {
    /// The blocking reader worker failed; its reader is lost with it.
    fn lost(error: tokio::task::JoinError) -> Self {
        Self {
            reader: LedReader::default(),
            notifications: None,
            firmware_changed: false,
            value: OsdHardwareState {
                error: Some(format!("LED reader failed: {error}")),
                ..OsdHardwareState::default()
            },
        }
    }
}

fn hardware_watchers(files: Vec<File>, changes: &mpsc::Sender<()>) -> JoinSet<()> {
    files
        .into_iter()
        // SAFETY: each AsyncFd takes ownership of its File, whose descriptor stays
        // open and unchanged until the AsyncFd drops.
        .filter_map(|file| {
            unsafe { AsyncFd::register_with_interest(file, Interest::PRIORITY) }.ok()
        })
        .map(|file| watch_hardware_changes(file, changes.clone()))
        .collect()
}

async fn watch_hardware_changes(file: AsyncFd<File>, changes: mpsc::Sender<()>) {
    loop {
        let Ok(mut ready) = file.ready(Interest::PRIORITY).await else {
            return;
        };
        // sysfs_notify is acknowledged by rereading from offset zero, not by
        // inotify or ordinary readable readiness (sysfs is always readable).
        if file.get_ref().read_at(&mut [0; 32], 0).is_err() {
            return;
        }
        ready.clear_ready();
        let _ = changes.try_send(());
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tier {
    /// Cached by the input subsystem; cheap to read on the runtime.
    Input,
    /// Driver-defined; may enter firmware.
    Firmware,
}

#[derive(Default)]
struct LedReader {
    available: bool,
    leds: Vec<Led>,
    /// Relevant class-device names at discovery; `None` if the class was unreadable.
    listing: Option<BTreeSet<String>>,
    /// A read failed since discovery (e.g. the device was replaced under the same name).
    stale: bool,
}

struct Led {
    kind: LedKind,
    tier: Tier,
    brightness: File,
    maximum: u64,
    value: Option<u64>,
}

impl LedReader {
    fn sample(mut self, root: &Path, rescan: Option<Rescan>) -> Sample {
        let rebuild = match rescan {
            None => false,
            Some(Rescan::Always) => true,
            Some(Rescan::IfChanged) => self.needs_rebuild(root),
        };
        let notifications = rebuild.then(|| {
            let (next, files) = Self::discover(root);
            self = next;
            files
        });
        self.refresh(Tier::Input);
        let firmware_changed = self.refresh(Tier::Firmware);
        let value = self.read_state();
        Sample {
            reader: self,
            notifications,
            firmware_changed,
            value,
        }
    }

    /// Cheap check (one directory listing) used by the discovery fallback.
    fn needs_rebuild(&self, root: &Path) -> bool {
        self.stale || led_names(root) != self.listing
    }

    fn has(&self, tier: Tier) -> bool {
        self.leds.iter().any(|led| led.tier == tier)
    }

    /// Returns whether a previously known value changed.
    fn refresh(&mut self, tier: Tier) -> bool {
        let mut changed = false;
        for led in self.leds.iter_mut().filter(|led| led.tier == tier) {
            let value = read_number(&led.brightness);
            self.stale |= value.is_none();
            changed |= led.value.is_some() && value != led.value;
            led.value = value;
        }
        changed
    }

    fn discover(root: &Path) -> (Self, Vec<File>) {
        let Ok(entries) = fs::read_dir(root) else {
            return (Self::default(), Vec::new());
        };
        let mut reader = Self {
            available: true,
            listing: Some(BTreeSet::new()),
            ..Self::default()
        };
        let mut notifications = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Some(kind) = led_kind(&name) else {
                continue;
            };
            if let Some(listing) = &mut reader.listing {
                listing.insert(name.clone());
            }
            let path = entry.path();
            let Ok(brightness) = File::open(path.join("brightness")) else {
                reader.stale = true; // Retried by the next fallback discovery.
                continue;
            };
            let maximum = File::open(path.join("max_brightness"))
                .ok()
                .as_ref()
                .and_then(read_number)
                .unwrap_or(1)
                .max(1);
            reader.leds.push(Led {
                kind,
                tier: led_tier(&name),
                brightness,
                maximum,
                value: None,
            });
            // Optional Linux LED-class hardware notification. Keep polling too:
            // software writes need not emit hardware events.
            if let Ok(file) = File::open(path.join("brightness_hw_changed"))
                && file.read_at(&mut [0; 32], 0).is_ok()
            {
                notifications.push(file);
            }
        }
        (reader, notifications)
    }

    fn read_state(&self) -> OsdHardwareState {
        if !self.available {
            return OsdHardwareState {
                error: Some("LED class is unavailable".into()),
                ..OsdHardwareState::default()
            };
        }
        let mut state = OsdHardwareState {
            available: true,
            ..OsdHardwareState::default()
        };
        for led in &self.leds {
            if let Some(brightness) = led.value {
                update_led(&mut state, led.kind, brightness, led.maximum);
            }
        }
        state
    }
}

#[derive(Clone, Copy)]
enum LedKind {
    CapsLock,
    NumLock,
    Keyboard,
    Microphone,
    Camera,
}

fn update_led(state: &mut OsdHardwareState, kind: LedKind, brightness: u64, maximum: u64) {
    let active = brightness > 0;
    match kind {
        LedKind::CapsLock => state.caps_lock |= active,
        LedKind::NumLock => state.num_lock |= active,
        LedKind::Keyboard => {
            let percent =
                u8::try_from(brightness.saturating_mul(100) / maximum).map_or(100, |p| p.min(100));
            state.keyboard_backlight_percent = Some(
                state
                    .keyboard_backlight_percent
                    .map_or(percent, |current| current.max(percent)),
            );
        }
        LedKind::Microphone => state.microphone_privacy |= active,
        LedKind::Camera => state.camera_privacy |= active,
    }
}

fn led_names(root: &Path) -> Option<BTreeSet<String>> {
    Some(
        fs::read_dir(root)
            .ok()?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
            .filter(|name| led_kind(name).is_some())
            .collect(),
    )
}

fn led_kind(name: &str) -> Option<LedKind> {
    [
        ("capslock", LedKind::CapsLock),
        ("numlock", LedKind::NumLock),
        ("kbd_backlight", LedKind::Keyboard),
        ("keyboard-backlight", LedKind::Keyboard),
        ("micmute", LedKind::Microphone),
        ("microphone-mute", LedKind::Microphone),
        ("cameramute", LedKind::Camera),
        ("camera-mute", LedKind::Camera),
    ]
    .into_iter()
    .find_map(|(pattern, kind)| name.contains(pattern).then_some(kind))
}

/// The input-leds driver names its class devices `input<N>::<function>` and
/// implements no `brightness_get`, so reads return the cached kernel value.
fn led_tier(name: &str) -> Tier {
    let input = name
        .strip_prefix("input")
        .and_then(|rest| rest.split_once("::"))
        .is_some_and(|(index, _)| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()));
    if input { Tier::Input } else { Tier::Firmware }
}

fn read_number(file: &File) -> Option<u64> {
    let mut bytes = [0; 32];
    let size = file.read_at(&mut bytes, 0).ok()?;
    std::str::from_utf8(&bytes[..size])
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led(root: &Path, name: &str, brightness: u64, maximum: u64) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("brightness"), format!("{brightness}\n")).unwrap();
        fs::write(dir.join("max_brightness"), format!("{maximum}\n")).unwrap();
    }

    #[test]
    fn input_leds_are_cheap_and_driver_leds_are_firmware() {
        assert_eq!(led_tier("input1::capslock"), Tier::Input);
        assert_eq!(led_tier("input12::numlock"), Tier::Input);
        assert_eq!(led_tier("tpacpi::kbd_backlight"), Tier::Firmware);
        assert_eq!(led_tier("platform::micmute"), Tier::Firmware);
        assert_eq!(led_tier("input::capslock"), Tier::Firmware);
        assert_eq!(led_tier("inputx::capslock"), Tier::Firmware);
    }

    #[test]
    fn tiers_refresh_independently_and_compose_one_state() {
        let root = tempfile::tempdir().unwrap();
        led(root.path(), "input1::capslock", 0, 1);
        led(root.path(), "tpacpi::kbd_backlight", 1, 2);
        let (mut reader, notifications) = LedReader::discover(root.path());
        assert!(notifications.is_empty());
        assert!(reader.has(Tier::Input) && reader.has(Tier::Firmware));
        reader.refresh(Tier::Input);
        reader.refresh(Tier::Firmware);
        let state = reader.read_state();
        assert!(state.available && !state.caps_lock);
        assert_eq!(state.keyboard_backlight_percent, Some(50));

        fs::write(root.path().join("input1::capslock/brightness"), "1\n").unwrap();
        fs::write(root.path().join("tpacpi::kbd_backlight/brightness"), "2\n").unwrap();
        reader.refresh(Tier::Input);
        let state = reader.read_state();
        assert!(state.caps_lock, "input tier sees its change");
        assert_eq!(
            state.keyboard_backlight_percent,
            Some(50),
            "the firmware LED keeps its last reading until its own tier refreshes"
        );
        reader.refresh(Tier::Firmware);
        assert_eq!(reader.read_state().keyboard_backlight_percent, Some(100));
    }

    #[test]
    fn only_led_class_uevents_trigger_rediscovery() {
        assert!(is_led_uevent(
            b"add@/devices/platform/i8042/serio0/input/input9/input9::capslock\0ACTION=add\0DEVPATH=/devices/platform/i8042/serio0/input/input9/input9::capslock\0SUBSYSTEM=leds\0SEQNUM=4242\0"
        ));
        assert!(!is_led_uevent(
            b"change@/devices/LNXSYSTM:00/PNP0C0A:00/power_supply/BAT0\0ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_NAME=leds\0"
        ));
        assert!(!is_led_uevent(b"SUBSYSTEM=ledsx\0"));
    }

    #[tokio::test]
    async fn kernel_uevents_are_subscribable_without_privilege() {
        uevent_socket().expect("an unprivileged uevent socket");
    }

    #[test]
    fn fallback_discovery_rebuilds_only_when_the_led_set_changes() {
        let root = tempfile::tempdir().unwrap();
        led(root.path(), "input1::capslock", 0, 1);
        led(root.path(), "platform::power", 0, 1); // Not an OSD LED.
        let (reader, _) = LedReader::discover(root.path());
        let sample = reader.sample(root.path(), Some(Rescan::IfChanged));
        assert!(sample.notifications.is_none(), "unchanged set keeps files");
        led(root.path(), "platform::other", 0, 1);
        let sample = sample.reader.sample(root.path(), Some(Rescan::IfChanged));
        assert!(
            sample.notifications.is_none(),
            "irrelevant LEDs are ignored"
        );
        led(root.path(), "input2::numlock", 1, 1);
        let sample = sample.reader.sample(root.path(), Some(Rescan::IfChanged));
        assert!(sample.notifications.is_some(), "a new LED is discovered");
        assert!(sample.value.num_lock);
        let sample = sample.reader.sample(root.path(), Some(Rescan::Always));
        assert!(sample.notifications.is_some(), "udev events always rebuild");
    }

    async fn observed_within(
        state: &StateStore,
        limit: Duration,
        predicate: impl Fn(&OsdHardwareState) -> bool,
    ) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if state.read(|s| predicate(&s.osd_hardware)).await {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn polling_pauses_without_subscribers_and_resumes_with_a_fresh_read() {
        let root = tempfile::tempdir().unwrap();
        led(root.path(), "input1::capslock", 0, 1);
        led(root.path(), "tpacpi::kbd_backlight", 1, 2);
        let state = StateStore::default();
        let (_hotplug, events) = mpsc::channel(1);
        let monitor = tokio::spawn(monitor_with(state.clone(), root.path().into(), events));
        assert!(
            !observed_within(&state, Duration::from_secs(30), |s| s.available).await,
            "nothing is read before anyone subscribes"
        );

        let interest = state.osd_hardware_interest();
        assert!(
            observed_within(&state, Duration::from_millis(50), |s| {
                s.available && s.keyboard_backlight_percent == Some(50)
            })
            .await
        );
        fs::write(root.path().join("input1::capslock/brightness"), "1\n").unwrap();
        assert!(
            observed_within(&state, Duration::from_millis(150), |s| s.caps_lock).await,
            "caps lock stays OSD-responsive while subscribed"
        );

        drop(interest);
        tokio::time::sleep(Duration::from_millis(10)).await;
        fs::write(root.path().join("input1::capslock/brightness"), "0\n").unwrap();
        fs::write(root.path().join("tpacpi::kbd_backlight/brightness"), "2\n").unwrap();
        assert!(
            !observed_within(&state, Duration::from_secs(30), |s| !s.caps_lock).await,
            "no polling while unsubscribed"
        );

        let _interest = state.osd_hardware_interest();
        assert!(
            observed_within(&state, Duration::from_millis(50), |s| {
                !s.caps_lock && s.keyboard_backlight_percent == Some(100)
            })
            .await,
            "a new subscriber gets a fresh read of every tier"
        );
        monitor.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn firmware_tier_is_a_safety_net_that_speeds_up_after_a_change() {
        let root = tempfile::tempdir().unwrap();
        led(root.path(), "tpacpi::kbd_backlight", 0, 2);
        let state = StateStore::default();
        let (_hotplug, events) = mpsc::channel(1);
        let monitor = tokio::spawn(monitor_with(state.clone(), root.path().into(), events));
        let _interest = state.osd_hardware_interest();
        assert!(
            observed_within(&state, Duration::from_millis(50), |s| {
                s.keyboard_backlight_percent == Some(0)
            })
            .await
        );
        let brightness = root.path().join("tpacpi::kbd_backlight/brightness");
        fs::write(&brightness, "1\n").unwrap();
        // The first idle tick lands at most FIRMWARE_INTERVAL after the change,
        // never on the 250 ms burst cadence.
        assert!(
            !observed_within(&state, Duration::from_millis(200), |s| {
                s.keyboard_backlight_percent == Some(50)
            })
            .await,
            "firmware reads are not repeated every 250 ms when idle"
        );
        assert!(
            observed_within(&state, FIRMWARE_INTERVAL, |s| {
                s.keyboard_backlight_percent == Some(50)
            })
            .await
        );
        fs::write(&brightness, "2\n").unwrap();
        assert!(
            observed_within(&state, Duration::from_millis(300), |s| {
                s.keyboard_backlight_percent == Some(100)
            })
            .await,
            "a recent change keeps the next presses responsive"
        );
        monitor.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn udev_hotplug_discovers_new_leds_without_waiting_for_the_fallback() {
        let root = tempfile::tempdir().unwrap();
        led(root.path(), "input1::capslock", 0, 1);
        let state = StateStore::default();
        let (hotplug, events) = mpsc::channel(1);
        let monitor = tokio::spawn(monitor_with(state.clone(), root.path().into(), events));
        let _interest = state.osd_hardware_interest();
        assert!(observed_within(&state, Duration::from_millis(50), |s| s.available).await);
        led(root.path(), "input7::numlock", 1, 1);
        assert!(
            !observed_within(&state, Duration::from_secs(60), |s| s.num_lock).await,
            "no periodic rediscovery while udev is available"
        );
        hotplug.send(()).await.unwrap();
        assert!(observed_within(&state, Duration::from_millis(50), |s| s.num_lock).await);

        drop(hotplug);
        led(root.path(), "platform::micmute", 1, 1);
        assert!(
            observed_within(&state, DISCOVERY_FALLBACK_WITHOUT_UDEV * 2, |s| {
                s.microphone_privacy
            })
            .await,
            "without udev the fallback discovers hotplug"
        );
        monitor.abort();
    }

    #[test]
    fn missing_led_class_is_reported_unavailable() {
        let (reader, _) = LedReader::discover(Path::new("/nonexistent/leds"));
        assert!(!reader.has(Tier::Input) && !reader.has(Tier::Firmware));
        let state = reader.read_state();
        assert!(!state.available);
        assert!(state.error.is_some());
    }
}
