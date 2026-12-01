use std::{
    fs::{self, File},
    os::unix::fs::FileExt,
    path::Path,
    time::Duration,
};

use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::mpsc,
    task::JoinSet,
};

use crate::{model::OsdHardwareState, state::StateStore};

const LED_ROOT: &str = "/sys/class/leds";
// Most LED drivers do not notify on `brightness` changes, so they are polled.
// Keyboard-lock LEDs created by the input subsystem (`inputN::capslock`) only
// return a cached kernel value, so they are read inline at an OSD-responsive
// rate. Other drivers may query firmware on every read (ThinkPad keyboard
// backlight is an ACPI call), so they are read on the blocking pool, slower,
// and immediately whenever the driver offers `brightness_hw_changed`.
const INPUT_INTERVAL: Duration = Duration::from_millis(100);
const FIRMWARE_INTERVAL: Duration = Duration::from_millis(250);
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) async fn monitor(state: StateStore) {
    let (changes, mut events) = mpsc::channel(1);
    let mut watchers = JoinSet::new();
    let mut reader = LedReader::default();
    let mut published: Option<OsdHardwareState> = None;
    let mut input = tokio::time::interval(INPUT_INTERVAL);
    let mut firmware = tokio::time::interval(FIRMWARE_INTERVAL);
    let mut discover = tokio::time::interval(DISCOVERY_INTERVAL);
    for timer in [&mut input, &mut firmware, &mut discover] {
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    }
    loop {
        let poll = tokio::select! {
            biased;
            _ = discover.tick() => Poll::Discover,
            _ = events.recv() => Poll::Firmware,
            _ = firmware.tick(), if reader.has(Tier::Firmware) => Poll::Firmware,
            _ = input.tick(), if reader.has(Tier::Input) => Poll::Input,
        };
        let value = if let Poll::Input = poll {
            reader.refresh(Tier::Input);
            reader.read_state()
        } else {
            // Firmware-backed sysfs reads must never run on a Tokio worker.
            let rescan = matches!(poll, Poll::Discover);
            let result = tokio::task::spawn_blocking(move || reader.sample(rescan)).await;
            let (next, notifications, value) = result.unwrap_or_else(|error| {
                (
                    LedReader::default(),
                    None,
                    OsdHardwareState {
                        error: Some(format!("LED reader failed: {error}")),
                        ..OsdHardwareState::default()
                    },
                )
            });
            reader = next;
            if let Some(files) = notifications {
                // Dropping the old set cancels readiness waits and closes old fds.
                watchers = hardware_watchers(files, &changes);
            }
            // Reap failed watches; periodic discovery retries them after hotplug.
            while watchers.try_join_next().is_some() {}
            value
        };
        // An unchanged sample needs no snapshot write lock.
        if published.as_ref() != Some(&value) {
            published = Some(value.clone());
            state.update_osd_hardware(value).await;
        }
    }
}

enum Poll {
    Discover,
    Firmware,
    Input,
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
}

struct Led {
    kind: LedKind,
    tier: Tier,
    brightness: File,
    maximum: u64,
    value: Option<u64>,
}

impl LedReader {
    fn sample(mut self, rescan: bool) -> (Self, Option<Vec<File>>, OsdHardwareState) {
        let notifications = rescan.then(|| {
            let (next, files) = Self::discover(Path::new(LED_ROOT));
            self = next;
            files
        });
        self.refresh(Tier::Input);
        self.refresh(Tier::Firmware);
        let value = self.read_state();
        (self, notifications, value)
    }

    fn has(&self, tier: Tier) -> bool {
        self.leds.iter().any(|led| led.tier == tier)
    }

    fn refresh(&mut self, tier: Tier) {
        for led in self.leds.iter_mut().filter(|led| led.tier == tier) {
            led.value = read_number(&led.brightness);
        }
    }

    fn discover(root: &Path) -> (Self, Vec<File>) {
        let Ok(entries) = fs::read_dir(root) else {
            return (Self::default(), Vec::new());
        };
        let mut reader = Self {
            available: true,
            leds: Vec::new(),
        };
        let mut notifications = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Some(kind) = led_kind(&name) else {
                continue;
            };
            let path = entry.path();
            let Ok(brightness) = File::open(path.join("brightness")) else {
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
            let percent = ((brightness.saturating_mul(100) / maximum).min(100)) as u8;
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
    fn missing_led_class_is_reported_unavailable() {
        let (reader, _) = LedReader::discover(Path::new("/nonexistent/leds"));
        assert!(!reader.has(Tier::Input) && !reader.has(Tier::Firmware));
        let state = reader.read_state();
        assert!(!state.available);
        assert!(state.error.is_some());
    }
}
