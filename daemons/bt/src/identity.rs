use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use bluer::Address;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use bt_api::model::{Battery, LeftOver};

use crate::{
    Config,
    bluez::opaque_key,
    presentation::{presentation_component_order, presentation_components, presentation_type},
    state,
};

mod persistence;
const REGISTRY_VERSION: u8 = 1;
const EPHEMERAL_LIMIT: usize = 4096;

/// What the daemon knows of a device and the keyring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyNote {
    /// The keyring has an account key of it, or may have one that it took without a word. Also
    /// if nothing was noted.
    HasOne,
    /// It has none: the keyring was open and had none, or the device is new and had no time to
    /// get one.
    HasNone,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct RememberedPresentation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    components: Vec<String>,
    // Immutable readings are shared by registry views and queued disk snapshots.
    #[serde(default, skip_serializing_if = "<[Battery]>::is_empty")]
    battery: Arc<[Battery]>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RememberedPresentationValues {
    pub icon: Option<String>,
    pub device_type: String,
    pub model_id: Option<String>,
    pub components: Vec<String>,
    pub battery: Arc<[Battery]>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct RegistryFile {
    version: u8,
    #[serde(default)]
    adapters: HashMap<String, String>,
    devices: HashMap<String, String>,
    #[serde(skip)]
    ephemeral: HashMap<String, (String, Instant)>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    presentations: HashMap<String, RememberedPresentation>,
    /// The opaque keys of the devices that have an account key in the keyring. Of the account
    /// key itself nothing is here.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    with_account_key: BTreeSet<String>,
    /// Those that have none.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    without_account_key: BTreeSet<String>,
    /// Those that BlueZ said are removed, and that are still remembered because of their key. Not
    /// on the disk: the next daemon has not heard it.
    #[serde(skip)]
    removed: BTreeSet<String>,
}

/// Stable opaque device identities and remembered presentation metadata.
/// Discovery-only identities remain ephemeral until promoted after pairing.
pub struct DeviceIdentityRegistry {
    writer: Option<persistence::Writer>,
    state: Mutex<RegistryFile>,
}

impl DeviceIdentityRegistry {
    pub fn configured(config: &Config) -> Result<Arc<Self>> {
        // The daemon before this one had `device-identities.json`. That stays as it is, unread.
        Self::load(config.state_file("known-devices.json")?)
    }

    #[cfg(test)]
    pub fn in_memory() -> Arc<Self> {
        Arc::new(Self {
            writer: None,
            state: Mutex::new(RegistryFile {
                version: REGISTRY_VERSION,
                ..RegistryFile::default()
            }),
        })
    }

    pub(crate) fn load(path: PathBuf) -> Result<Arc<Self>> {
        let stored: Option<RegistryFile> = state::read_json(&path, "identity registry")?;
        let state = match stored {
            Some(state) if state.version != REGISTRY_VERSION => bail!(
                "unsupported Bluetooth identity registry version {}",
                state.version
            ),
            Some(state) => state,
            None => RegistryFile {
                version: REGISTRY_VERSION,
                ..RegistryFile::default()
            },
        };
        Ok(Arc::new(Self {
            writer: Some(persistence::Writer::new(path)?),
            state: Mutex::new(state),
        }))
    }

    /// Flush before associating durable credentials with an opaque device ID.
    pub async fn flush(self: &Arc<Self>) -> Result<()> {
        let registry = Arc::clone(self);
        tokio::task::spawn_blocking(move || registry.save()).await?
    }

    /// As [`Self::flush`], for a thread that may wait.
    fn save(&self) -> Result<()> {
        self.writer.as_ref().map_or(Ok(()), |it| it.flush())
    }

    /// Returns when the next daemon will know this device by the same key. For a thread that
    /// may wait.
    ///
    /// # Errors
    /// Only devices that were paired are remembered.
    pub(crate) fn keep(&self, device_key: &str) -> Result<()> {
        let paired = self.state().devices.values().any(|key| key == device_key);
        ensure!(paired, "the device is not paired, and so not remembered");
        self.save()
    }

    pub fn register_adapter(&self, adapter: &str, stable_identity: &str) {
        let mut state = self.state();
        if state
            .adapters
            .get(adapter)
            .is_some_and(|identity| identity == stable_identity)
        {
            return;
        }
        let first_registration = !state.adapters.contains_key(adapter);
        state
            .adapters
            .insert(adapter.into(), stable_identity.into());
        if first_registration {
            migrate_legacy_devices(&mut state, adapter, stable_identity);
        }
        self.persist(&state);
    }

    pub fn device_key(&self, adapter: &str, address: Address) -> String {
        let mut state = self.state();
        let identity = state.device_identity(adapter, address);
        state.device_key(&identity)
    }

    /// Promote the same opaque ID only once BlueZ confirms pairing. Merely
    /// observing an advertising/private address must not leave a disk history.
    pub fn promote_device(&self, adapter: &str, address: Address) -> String {
        // Resolve and promote under one lock: discovery eviction or another
        // promotion must not replace the key between these two operations.
        let mut state = self.state();
        let identity = state.device_identity(adapter, address);
        let key = state.device_key(&identity);
        // Whatever was said of it before.
        state.removed.remove(&key);
        if state.ephemeral.remove(&identity).is_some() {
            state.devices.insert(identity, key.clone());
            // The key was made a moment ago, so the keyring has nothing under it.
            state.note(&key, KeyNote::HasNone);
            self.persist(&state);
        }
        key
    }

    pub(crate) fn remember_presentation(
        &self,
        device_key: &str,
        icon: Option<&str>,
        model_id: Option<&str>,
        battery: &[Battery],
    ) -> RememberedPresentationValues {
        let mut state = self.state();
        let presentation = state
            .presentations
            .entry(device_key.to_string())
            .or_default();
        let changed = presentation.update(icon, model_id, battery);
        let remembered = presentation.values();
        self.persist_if(changed, &state);
        remembered
    }

    pub fn forget_presentation(&self, device_key: &str) {
        let mut state = self.state();
        let changed = state.presentations.remove(device_key).is_some();
        self.persist_if(changed, &state);
    }

    /// The remembered devices that are not `there`: for the address of each adapter, its devices.
    pub(crate) fn missing(&self, there: &HashMap<String, HashSet<Address>>) -> Missing {
        let mut missing = Missing::default();
        for it in self.state().missing(there) {
            if it.adapter_is_there {
                missing.devices.insert(it.key.into());
            } else {
                missing.with_their_adapter.insert(it.key.into());
            }
        }
        missing
    }

    /// The same, with what is known of them.
    pub(crate) fn left_over(&self, there: &HashMap<String, HashSet<Address>>) -> Vec<LeftOver> {
        let state = self.state();
        let mut all = state
            .missing(there)
            .map(|it| {
                let looks = state.presentations.get(it.key);
                LeftOver {
                    key: it.key.into(),
                    adapter_key: opaque_key("adapter", it.adapter),
                    address: it.address.to_string(),
                    icon: looks.and_then(|it| it.icon.clone()),
                    device_type: looks
                        .map_or("Bluetooth device", |it| it.device_type())
                        .into(),
                    has_key: state.key_note(it.key) != KeyNote::HasNone,
                }
            })
            .collect::<Vec<_>>();
        all.sort_by(|left, right| left.key.cmp(&right.key));
        all
    }

    /// BlueZ has said so. It stays remembered until [`Self::forget_device`], or until it is
    /// paired again.
    pub(crate) fn note_removed(&self, device_key: &str) {
        let mut state = self.state();
        if state.devices.values().any(|it| it == device_key) {
            state.removed.insert(device_key.into());
        }
    }

    /// Whatever BlueZ has said of it, it is there again.
    pub(crate) fn is_not_removed(&self, device_key: &str) {
        self.state().removed.remove(device_key);
    }

    pub(crate) fn removed(&self) -> BTreeSet<String> {
        self.state().removed.clone()
    }

    /// Nothing is left of a device that was removed. If it comes again, it is another one.
    pub(crate) fn forget_device(&self, device_key: &str) {
        let mut state = self.state();
        let known = state.devices.len();
        state.devices.retain(|_, key| key != device_key);
        state.ephemeral.retain(|_, (key, _)| key != device_key);
        state.removed.remove(device_key);
        let changed = state.presentations.remove(device_key).is_some()
            | state.with_account_key.remove(device_key)
            | state.without_account_key.remove(device_key);
        self.persist_if(changed || state.devices.len() != known, &state);
    }

    /// Whether the keyring has an account key of this device, as far as the daemon knows: also
    /// while the keyring cannot be asked, and also after a restart.
    pub(crate) fn key_note(&self, device_key: &str) -> KeyNote {
        self.state().key_note(device_key)
    }

    /// After [`Self::flush`] the next daemon knows it too.
    pub(crate) fn note_key(&self, device_key: &str, note: KeyNote) {
        let mut state = self.state();
        let changed = state.note(device_key, note);
        self.persist_if(changed, &state);
    }

    /// The same for all at once, as an open keyring has them. It may have more: what the daemon
    /// of the old shell kept there. That is not known here, and so nothing is noted of it.
    pub(crate) fn note_keys(&self, keys: &BTreeSet<String>) {
        let mut state = self.state();
        let known = state.devices.values().cloned();
        let (with, without) = known.partition(|it| keys.contains(it));
        let changed = state.with_account_key != with || state.without_account_key != without;
        state.with_account_key = with;
        state.without_account_key = without;
        self.persist_if(changed, &state);
    }

    fn state(&self) -> MutexGuard<'_, RegistryFile> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn persist_if(&self, changed: bool, state: &RegistryFile) {
        if changed {
            self.persist(state);
        }
    }

    fn persist(&self, state: &RegistryFile) {
        if let Some(writer) = &self.writer {
            writer.schedule(RegistryFile {
                version: state.version,
                adapters: state.adapters.clone(),
                devices: state.devices.clone(),
                presentations: state.presentations.clone(),
                with_account_key: state.with_account_key.clone(),
                without_account_key: state.without_account_key.clone(),
                ephemeral: HashMap::new(),
                removed: BTreeSet::new(),
            });
        }
    }
}

/// What BlueZ does not have.
#[derive(Default)]
pub(crate) struct Missing {
    /// It has their adapter.
    pub devices: BTreeSet<String>,
    /// It does not have their adapter either, and that may have taken them along.
    pub with_their_adapter: BTreeSet<String>,
}

struct MissingDevice<'a> {
    /// The address of its adapter.
    adapter: &'a str,
    adapter_is_there: bool,
    address: Address,
    key: &'a str,
}

impl RegistryFile {
    fn key_note(&self, device_key: &str) -> KeyNote {
        // One that is not remembered got its opaque key from this daemon.
        let remembered = self.devices.values().any(|it| it == device_key);
        let without = !remembered || self.without_account_key.contains(device_key);
        if without && !self.with_account_key.contains(device_key) {
            KeyNote::HasNone
        } else {
            KeyNote::HasOne
        }
    }

    /// The remembered devices that are not `there`.
    fn missing<'a>(
        &'a self,
        there: &HashMap<String, HashSet<Address>>,
    ) -> impl Iterator<Item = MissingDevice<'a>> {
        self.devices.iter().filter_map(|(identity, key)| {
            const ADDRESS: usize = ":00:00:00:00:00:00".len();
            let (adapter, address) =
                identity.split_at_checked(identity.len().checked_sub(ADDRESS)?)?;
            let address = address.strip_prefix(':')?.parse().ok()?;
            let devices = there.get(adapter);
            let is_there = devices.is_some_and(|it| it.contains(&address));
            (!is_there).then_some(MissingDevice {
                adapter,
                adapter_is_there: devices.is_some(),
                address,
                key,
            })
        })
    }

    /// Whether something is different then.
    fn note(&mut self, device_key: &str, note: KeyNote) -> bool {
        let (with, without) = (&mut self.with_account_key, &mut self.without_account_key);
        let set = |set: &mut BTreeSet<String>, there: bool| {
            if there {
                set.insert(device_key.to_owned())
            } else {
                set.remove(device_key)
            }
        };
        // Only of a remembered device is it remembered that it has none.
        let remembered = self.devices.values().any(|it| it == device_key);
        set(with, note == KeyNote::HasOne) | set(without, note == KeyNote::HasNone && remembered)
    }

    fn device_identity(&self, adapter: &str, address: Address) -> String {
        let stable = self.adapters.get(adapter).map_or(adapter, String::as_str);
        format!("{stable}:{address}")
    }

    fn device_key(&mut self, identity: &str) -> String {
        if let Some(key) = self.devices.get(identity) {
            return key.clone();
        }
        if let Some((key, seen)) = self.ephemeral.get_mut(identity) {
            *seen = Instant::now();
            return key.clone();
        }
        self.ephemeral
            .retain(|_, (_, seen)| seen.elapsed() < Duration::from_secs(300));
        if self.ephemeral.len() >= EPHEMERAL_LIMIT
            && let Some(oldest) = self
                .ephemeral
                .iter()
                .min_by_key(|(_, (_, seen))| *seen)
                .map(|(identity, _)| identity.clone())
        {
            self.ephemeral.remove(&oldest);
        }
        let key = format!("device-{}", Uuid::new_v4().simple());
        self.ephemeral
            .insert(identity.into(), (key.clone(), Instant::now()));
        key
    }
}

impl RememberedPresentation {
    fn update(&mut self, icon: Option<&str>, model_id: Option<&str>, battery: &[Battery]) -> bool {
        let icon = icon.filter(|value| !value.trim().is_empty());
        let observed_type = presentation_type(icon, battery);
        let resolved_type = self.resolved_type(observed_type);
        let type_changed = resolved_type != "Bluetooth device"
            && self.device_type.as_deref() != Some(resolved_type);
        if type_changed {
            self.device_type = Some(resolved_type.into());
        }
        let icon_changed = update_text(&mut self.icon, icon);
        let model_changed = update_text(&mut self.model_id, model_id);
        let components_changed = self.update_components(battery);
        let battery_changed = self.update_battery(battery);
        type_changed || icon_changed || model_changed || components_changed || battery_changed
    }

    fn resolved_type<'a>(&'a self, observed: &'a str) -> &'a str {
        let remembered = self.device_type();
        if type_confidence(observed) > type_confidence(remembered) {
            observed
        } else {
            remembered
        }
    }

    fn device_type(&self) -> &str {
        self.device_type
            .as_deref()
            .unwrap_or_else(|| presentation_type(self.icon.as_deref(), &self.battery))
    }

    fn update_components(&mut self, battery: &[Battery]) -> bool {
        let observed = presentation_components(battery);
        if observed.is_empty() {
            return false;
        }
        let mut components = self.components.iter().chain(&observed).collect::<Vec<_>>();
        components.sort_by_key(|component| presentation_component_order(component));
        components.dedup();
        if components.iter().copied().eq(&self.components) {
            return false;
        }
        self.components = components.into_iter().cloned().collect();
        true
    }

    fn update_battery(&mut self, battery: &[Battery]) -> bool {
        if battery.is_empty() || self.battery.as_ref() == battery {
            return false;
        }
        self.battery = battery.into();
        true
    }

    fn values(&self) -> RememberedPresentationValues {
        RememberedPresentationValues {
            icon: self.icon.clone(),
            device_type: self.device_type().into(),
            model_id: self.model_id.clone(),
            components: self.components.clone(),
            battery: Arc::clone(&self.battery),
        }
    }
}

fn update_text(target: &mut Option<String>, value: Option<&str>) -> bool {
    let value = value.filter(|value| !value.trim().is_empty());
    if value.is_none_or(|value| target.as_deref() == Some(value)) {
        return false;
    }
    *target = value.map(Into::into);
    true
}

fn type_confidence(device_type: &str) -> u8 {
    match device_type {
        "Earbuds" => 3,
        "Bluetooth device" => 0,
        "Audio device" => 1,
        _ => 2,
    }
}

fn migrate_legacy_devices(state: &mut RegistryFile, adapter: &str, stable_identity: &str) {
    let legacy_prefix = format!("{adapter}:");
    let legacy = state
        .devices
        .extract_if(|identity, _| identity.starts_with(&legacy_prefix))
        .collect::<Vec<_>>();
    for (identity, key) in legacy {
        let address = &identity[legacy_prefix.len()..];
        state
            .devices
            .entry(format!("{stable_identity}:{address}"))
            .or_insert(key);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bt_api::model::Battery;

    use super::{DeviceIdentityRegistry, KeyNote};

    fn component_battery(component: &str, percentage: u8) -> Vec<Battery> {
        vec![Battery {
            id: component.into(),
            label: component.into(),
            component: component.into(),
            percentage,
            charging: None,
            source: "test".into(),
            confidence: "standard".into(),
        }]
    }

    #[test]
    fn component_updates_reuse_unchanged_strings_and_normalize_loaded_order() {
        let mut remembered = super::RememberedPresentation::default();
        let left = component_battery("left", 80);
        assert!(remembered.update_components(&left));
        let allocation = remembered.components[0].as_ptr();
        assert!(!remembered.update_components(&left));
        assert_eq!(remembered.components[0].as_ptr(), allocation);
        remembered.components = vec!["right".into(), "left".into(), "left".into()];
        assert!(remembered.update_components(&left));
        assert_eq!(remembered.components, ["left", "right"]);
        assert!(!remembered.update_components(&[]));
    }

    #[tokio::test]
    async fn discovery_stays_private_until_pairing_and_paired_history_survives_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("identities.json");
        let address = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        for invalid in [r#"{"version":2,"devices":{}}"#, "invalid JSON"] {
            fs::write(&path, invalid).unwrap();
            assert!(DeviceIdentityRegistry::load(path.clone()).is_err());
        }
        fs::remove_file(&path).unwrap();
        let registry = DeviceIdentityRegistry::load(path.clone()).unwrap();
        registry.register_adapter("hci0", "00:11:22:33:44:55");
        let key = registry.device_key("hci0", address);
        registry.flush().await.unwrap();
        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("AA:BB:CC:DD:EE:FF")
        );
        assert_eq!(registry.promote_device("hci0", address), key);
        let mut components = component_battery("right", 75);
        components.extend(component_battery("left", 80));
        components.extend(component_battery("LEFT", 80));
        components.extend(component_battery("main", 79));
        registry.remember_presentation(&key, Some("audio-headset"), Some("02fc97"), &components);
        let expected_battery = vec![crate::presentation::bluez_battery(79)];
        registry.remember_presentation(&key, Some("audio-headphones"), None, &expected_battery);
        drop(registry);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("AA:BB:CC:DD:EE:FF")
        );
        let registry = DeviceIdentityRegistry::load(path.clone()).unwrap();
        assert_eq!(key, registry.device_key("hci0", address));
        registry.register_adapter("hci1", "00:11:22:33:44:55");
        assert_eq!(key, registry.device_key("hci1", address));
        let presentation = registry.remember_presentation(&key, None, None, &[]);
        assert_eq!(presentation.icon.as_deref(), Some("audio-headphones"));
        assert_eq!(presentation.battery.as_ref(), expected_battery);
        assert_eq!(presentation.device_type, "Earbuds");
        assert_eq!(presentation.model_id.as_deref(), Some("02fc97"));
        assert_eq!(presentation.components, ["left", "right"]);
        assert_eq!(
            registry.remember_presentation(&key, Some("  "), Some("\t"), &[]),
            presentation
        );
        assert_eq!(
            registry.remember_presentation(
                &key,
                Some("audio-headphones"),
                Some("02fc97"),
                &expected_battery
            ),
            presentation
        );

        // Once it is removed, nothing is left. If it comes again, it is another one.
        registry.forget_device(&key);
        registry.flush().await.unwrap();
        let left = fs::read_to_string(&path).unwrap();
        assert!(!left.contains("AA:BB:CC:DD:EE:FF") && !left.contains(&key));
        assert_ne!(registry.device_key("hci0", address), key);
    }

    /// Whatever else is in the file is passed over, and goes when it is written again.
    #[test]
    fn the_notes_about_keys_are_known_to_the_next_daemon() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("identities.json");
        let before = r#"{"version":1,"adapters":{"hci0":"00:11:22:33:44:55"},
            "devices":{"00:11:22:33:44:55:AA:BB:CC:DD:EE:FF":"device-lantern"},
            "owed":["device-gone"]}"#;
        fs::write(&path, before).unwrap();
        let registry = DeviceIdentityRegistry::load(path.clone()).unwrap();
        let address = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        assert_eq!(registry.device_key("hci0", address), "device-lantern");
        // Without a note it may have one.
        assert_eq!(registry.key_note("device-lantern"), KeyNote::HasOne);
        registry.note_key("device-lantern", KeyNote::HasOne);
        registry.keep("device-lantern").unwrap();
        let now = fs::read_to_string(&path).unwrap();
        assert!(!now.contains("owed") && !now.contains("device-gone"));
        // That a device has a key is known to the next daemon, until the device goes.
        drop(registry);
        let registry = DeviceIdentityRegistry::load(path).unwrap();
        assert_eq!(registry.key_note("device-lantern"), KeyNote::HasOne);
        registry.forget_device("device-lantern");
        assert_eq!(registry.key_note("device-lantern"), KeyNote::HasNone);
    }

    /// Whoever saves something under a key has it on the disk first.
    #[test]
    fn a_key_is_kept_only_of_a_paired_device() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("identities.json");
        let address = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        let registry = DeviceIdentityRegistry::load(path.clone()).unwrap();
        let key = registry.device_key("hci0", address);
        assert!(registry.keep(&key).is_err());
        registry.promote_device("hci0", address);
        registry.keep(&key).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(&key));
    }
}
