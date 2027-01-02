use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use bt_api::model::RadioState;

const RFKILL_TYPE_BLUETOOTH: u8 = 2;
const RFKILL_OP_CHANGE_ALL: u8 = 3;

/// The switch of the radios of a machine, by the files of Linux for it.
#[derive(Debug, Clone)]
pub struct RadioSwitch {
    /// Turns all radios of one kind off, or lets them go on.
    pub device: PathBuf,
    /// Says for each radio how its switch stands.
    pub radios: PathBuf,
}

impl RadioSwitch {
    /// The one of this machine.
    pub(crate) fn of_this_machine() -> Self {
        Self {
            device: "/dev/rfkill".into(),
            radios: "/sys/class/rfkill".into(),
        }
    }
}

/// Combine adapter availability/power with readable Bluetooth rfkill entries.
/// Missing or unreadable sysfs state is reported as unavailable rfkill evidence.
pub fn radio_state(
    switch: Option<&RadioSwitch>,
    adapter_count: usize,
    powered: bool,
) -> RadioState {
    let (rfkill_present, soft_blocked, hard_blocked) = switch
        .map_or(Ok((false, false, false)), |switch| {
            read_bluetooth_state(&switch.radios)
        })
        .unwrap_or_else(|error| {
            tracing::debug!(%error, "Bluetooth rfkill state is unavailable");
            (false, false, false)
        });
    RadioState {
        available: adapter_count > 0 || rfkill_present,
        adapter_count,
        powered,
        operational: adapter_count > 0 && powered && !soft_blocked && !hard_blocked,
        rfkill_present,
        soft_blocked,
        hard_blocked,
    }
}

/// Change the Bluetooth software radio block.
/// Requires write permission and never overrides a hardware radio block.
pub fn set_bluetooth_soft_blocked(switch: Option<&RadioSwitch>, blocked: bool) -> Result<()> {
    let path = &switch.context("there is no radio switch")?.device;
    let mut device = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .with_context(|| format!("open {} to update Bluetooth radio state", path.display()))?;
    // Linux struct rfkill_event: native u32 index followed by type, operation, soft and hard bytes.
    let event = [
        0,
        0,
        0,
        0,
        RFKILL_TYPE_BLUETOOTH,
        RFKILL_OP_CHANGE_ALL,
        u8::from(blocked),
        0,
    ];
    device
        .write_all(&event)
        .context("write Bluetooth rfkill state")
}

/// Whether there is a radio, whether one is switched off, and whether all are held off: each by
/// its own switch, or all by one that is of no adapter.
fn read_bluetooth_state(root: impl AsRef<Path>) -> io::Result<(bool, bool, bool)> {
    let mut present = false;
    let mut soft = false;
    let mut all = false;
    let mut each = None;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((false, false, false)),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        if fs::read_to_string(path.join("type"))?.trim() != "bluetooth" {
            continue;
        }
        present = true;
        soft |= read_flag(&path.join("soft"))?;
        let hard = read_flag(&path.join("hard"))?;
        if is_of_an_adapter(&path) {
            each = Some(each.unwrap_or(true) && hard);
        } else {
            all |= hard;
        }
    }
    Ok((present, soft, all || each == Some(true)))
}

/// Whether a switch on the machine holds this adapter off: its own, or one that is of no adapter
/// and so holds all of them. One that Linux has no switch for is not held off.
pub fn is_hard_blocked(switch: Option<&RadioSwitch>, adapter_name: &str) -> bool {
    let entries = switch.and_then(|switch| fs::read_dir(&switch.radios).ok());
    entries.into_iter().flatten().flatten().any(|entry| {
        let path = entry.path();
        let reads = |field| fs::read_to_string(path.join(field)).unwrap_or_default();
        reads("type").trim() == "bluetooth"
            && (reads("name").trim() == adapter_name || !is_of_an_adapter(&path))
            && reads("hard").trim() == "1"
    })
}

/// Linux names the switch of an adapter after it. Other drivers have one for the whole machine,
/// such as `tpacpi_bluetooth_sw`.
fn is_of_an_adapter(entry: &Path) -> bool {
    let name = fs::read_to_string(entry.join("name")).unwrap_or_default();
    let number = name.trim().strip_prefix("hci");
    number.is_some_and(|it| !it.is_empty() && it.bytes().all(|it| it.is_ascii_digit()))
}

fn read_flag(path: &Path) -> io::Result<bool> {
    Ok(fs::read_to_string(path)?.trim() == "1")
}

#[cfg(test)]
mod tests {
    use super::{RadioSwitch, is_hard_blocked, radio_state, read_bluetooth_state};
    use std::fs;

    #[test]
    fn sysfs_aggregates_bluetooth_only_and_distinguishes_missing_from_unreadable()
    -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        assert_eq!(read_bluetooth_state(root.path())?, (false, false, false));
        for (name, kind, soft, hard) in [
            ("hci0", "bluetooth\n", "1\n", "0\n"),
            ("hci1", "bluetooth", "0", "0"),
            ("phy0", "wlan", "1", "1"),
        ] {
            let path = root.path().join(name);
            fs::create_dir(&path)?;
            for (field, value) in [
                ("name", name),
                ("type", kind),
                ("soft", soft),
                ("hard", hard),
            ] {
                fs::write(path.join(field), value)?;
            }
        }
        fs::remove_file(root.path().join("phy0/soft"))?;
        assert_eq!(read_bluetooth_state(root.path())?, (true, true, false));
        // All are held off only when each of them is.
        fs::write(root.path().join("hci0/hard"), "1")?;
        assert_eq!(read_bluetooth_state(root.path())?, (true, true, false));
        fs::write(root.path().join("hci1/hard"), "1")?;
        assert_eq!(read_bluetooth_state(root.path())?, (true, true, true));
        fs::remove_file(root.path().join("hci1/hard"))?;
        assert!(read_bluetooth_state(root.path()).is_err());
        assert!(read_bluetooth_state(root.path().join("hci0/type")).is_err());
        assert_eq!(
            read_bluetooth_state(root.path().join("absent"))?,
            (false, false, false)
        );
        Ok(())
    }

    /// One radio that is held off says nothing about the other.
    #[test]
    fn each_radio_has_a_switch_of_its_own() {
        let root = tempfile::tempdir().unwrap();
        let switch = RadioSwitch {
            device: root.path().join("none"),
            radios: root.path().into(),
        };
        for (number, adapter, hard) in [(0, "hci0", "1"), (1, "hci1", "0")] {
            let path = root.path().join(format!("rfkill{number}"));
            fs::create_dir(&path).unwrap();
            for (field, value) in [
                ("type", "bluetooth"),
                ("name", adapter),
                ("soft", "0"),
                ("hard", hard),
            ] {
                fs::write(path.join(field), value).unwrap();
            }
        }
        let now = radio_state(Some(&switch), 2, true);
        assert!(!now.hard_blocked && now.operational, "{now:?}");
        assert!(is_hard_blocked(Some(&switch), "hci0"));
        assert!(!is_hard_blocked(Some(&switch), "hci1"));
        assert!(!is_hard_blocked(Some(&switch), "hci2") && !is_hard_blocked(None, "hci0"));
        fs::write(root.path().join("rfkill1/hard"), "1").unwrap();
        assert!(radio_state(Some(&switch), 2, false).hard_blocked);
    }

    /// Some machines have a switch of their own beside that of the adapter. It is not named
    /// after one, and holds all of them off.
    #[test]
    fn a_switch_that_is_of_no_adapter_is_that_of_all() {
        let root = tempfile::tempdir().unwrap();
        let switch = RadioSwitch {
            device: root.path().join("none"),
            radios: root.path().into(),
        };
        let sets = |number: u8, kind: &str, name: &str, hard: &str| {
            let path = root.path().join(format!("rfkill{number}"));
            fs::create_dir_all(&path).unwrap();
            for (field, value) in [
                ("type", kind),
                ("name", name),
                ("soft", "0"),
                ("hard", hard),
            ] {
                fs::write(path.join(field), format!("{value}\n")).unwrap();
            }
        };
        sets(0, "bluetooth", "hci0", "0");
        sets(1, "bluetooth", "tpacpi_bluetooth_sw", "1");
        for adapter in ["hci0", "hci1"] {
            assert!(is_hard_blocked(Some(&switch), adapter), "{adapter}");
        }
        let now = radio_state(Some(&switch), 1, true);
        assert!(now.hard_blocked && !now.operational, "{now:?}");
        // It lets them go, and holds nobody off any more. That of another radio never did.
        sets(1, "bluetooth", "tpacpi_bluetooth_sw", "0");
        sets(2, "wlan", "phy0", "1");
        assert!(!is_hard_blocked(Some(&switch), "hci0"));
        assert!(!radio_state(Some(&switch), 1, true).hard_blocked);
        sets(0, "bluetooth", "hci0", "1");
        assert!(radio_state(Some(&switch), 1, true).hard_blocked);
    }
}
