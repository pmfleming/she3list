use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use anyhow::{Result, bail};
use bt_api::{
    model::{AudioRoute, DevicePolicy, ManagementPolicy},
    params::{DevicePolicyChange, ManagementChange},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Config, state};

const RUNTIME_VERSION: u8 = 1;
const DEVICE_POLICY_VERSION: u8 = 1;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct DevicePolicyOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reconnect_on_resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    power_on_connect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait_for_services: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fast_pair_controls_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_route_on_connect: Option<AudioRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred_audio_profile_key: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DevicePolicyFile {
    #[serde(default = "default_device_policy_version")]
    version: u8,
    #[serde(default)]
    devices: HashMap<String, DevicePolicyOverrides>,
}

impl Default for DevicePolicyFile {
    fn default() -> Self {
        Self {
            version: DEVICE_POLICY_VERSION,
            devices: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// Minimal persisted observations used to restore adapter power and connections.
/// Kept independent of presentation snapshots to avoid a policy/model dependency cycle.
pub struct RuntimeState {
    #[serde(default = "default_runtime_version")]
    version: u8,
    #[serde(default)]
    adapter_power: HashMap<String, bool>,
    #[serde(default)]
    connected_device_keys: Vec<String>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            version: RUNTIME_VERSION,
            adapter_power: HashMap::new(),
            connected_device_keys: Vec::new(),
        }
    }
}

/// Validates and persists global/per-device policy plus remembered runtime state.
pub struct ManagementStore {
    policy_path: Option<PathBuf>,
    runtime_path: Option<PathBuf>,
    device_policy_path: Option<PathBuf>,
    policy: Mutex<ManagementPolicy>,
    runtime: Mutex<Runtime>,
    device_policies: Mutex<DevicePolicyFile>,
}

/// The saved observations, and which of them are still asked of BlueZ.
#[derive(Default)]
struct Runtime {
    saved: RuntimeState,
    asked: HashMap<Fact, Asked>,
    /// Goes up with every answer, so that an observation can be older than one.
    answers: u64,
    requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Fact {
    Powered(String),
    Connected(String),
}

/// Who asked for what and has no answer yet, in that order, and when the last answer came.
#[derive(Default)]
struct Asked {
    open: Vec<(u64, bool)>,
    /// What is saved again if BlueZ refuses all that is open: what was saved before, or what
    /// one of those was given who asked in the meantime.
    without: Option<bool>,
    answered: u64,
}

/// When somebody began to look. What was answered after that may not be in what they saw.
#[derive(Clone, Copy)]
pub struct Since(u64);

/// Something BlueZ is asked for. Until this is gone, no observation changes what is saved
/// of it. If it goes without an answer, BlueZ may still do it.
#[must_use = "what was asked is open only as long as this lives"]
pub struct Expected<'a> {
    store: &'a ManagementStore,
    request: u64,
    facts: Vec<Fact>,
}

impl Expected<'_> {
    /// With the answer of BlueZ. After a refusal it is again as somebody else has asked who
    /// still waits, perhaps for the opposite, or else as it was before.
    pub fn answered<T>(self, answer: Result<T>) -> Result<T> {
        if answer.is_err() {
            self.store.refused(self.request, &self.facts);
        }
        answer
    }
}

impl Drop for Expected<'_> {
    fn drop(&mut self) {
        self.store.ended(self.request, &self.facts);
    }
}

impl ManagementStore {
    pub fn configured(config: &Config) -> Result<Self> {
        Self::load(
            // The daemon before this one had `management-policy.json`, `runtime-state.json` and
            // `device-policy.json`. They stay as they are, unread.
            Some(config.state_file("settings.json")?),
            Some(config.state_file("last-seen-state.json")?),
            Some(config.state_file("known-device-policies.json")?),
        )
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self {
            policy_path: None,
            runtime_path: None,
            device_policy_path: None,
            policy: Mutex::new(ManagementPolicy::default()),
            runtime: Mutex::default(),
            device_policies: Mutex::new(DevicePolicyFile::default()),
        }
    }

    fn load(
        policy_path: Option<PathBuf>,
        runtime_path: Option<PathBuf>,
        device_policy_path: Option<PathBuf>,
    ) -> Result<Self> {
        let policy: ManagementPolicy =
            load_state(policy_path.as_deref(), "Bluetooth management policy")?;
        if policy.version != ManagementPolicy::VERSION {
            bail!(
                "unsupported Bluetooth management policy version {}",
                policy.version
            );
        }
        let runtime: RuntimeState = load_state(runtime_path.as_deref(), "Bluetooth runtime state")?;
        if runtime.version != RUNTIME_VERSION {
            bail!(
                "unsupported Bluetooth runtime state version {}",
                runtime.version
            );
        }
        let device_policies: DevicePolicyFile =
            load_state(device_policy_path.as_deref(), "Bluetooth per-device policy")?;
        if device_policies.version != DEVICE_POLICY_VERSION {
            bail!(
                "unsupported Bluetooth per-device policy version {}",
                device_policies.version
            );
        }
        Ok(Self {
            policy_path,
            runtime_path,
            device_policy_path,
            policy: Mutex::new(policy),
            runtime: Mutex::new(Runtime {
                saved: runtime,
                ..Runtime::default()
            }),
            device_policies: Mutex::new(device_policies),
        })
    }

    pub fn policy(&self) -> ManagementPolicy {
        self.policy_lock().clone()
    }

    /// # Errors
    /// The change could not be saved, and was not made.
    pub fn update(&self, change: &ManagementChange) -> Result<ManagementPolicy> {
        let mut policy = self.policy_lock();
        let mut updated = policy.clone();
        apply(&mut updated, change);
        self.persist_policy(&updated)?;
        *policy = updated.clone();
        Ok(updated)
    }

    pub fn device_policy(&self, device_key: &str) -> DevicePolicy {
        let global = self.policy_lock();
        self.device_policy_lock()
            .devices
            .get(device_key)
            .unwrap_or(&DevicePolicyOverrides::default())
            .effective(&global)
    }

    /// # Errors
    /// The change could not be saved, and was not made.
    pub fn update_device_policy(
        &self,
        device_key: &str,
        change: &DevicePolicyChange,
    ) -> Result<DevicePolicy> {
        let mut policies = self.device_policy_lock();
        let mut updated = policies
            .devices
            .get(device_key)
            .cloned()
            .unwrap_or_default();
        updated.apply(change);
        self.persist_device_change(
            &mut policies,
            device_key,
            (updated != DevicePolicyOverrides::default()).then_some(updated),
        )?;
        drop(policies);
        Ok(self.device_policy(device_key))
    }

    pub fn forget_device_policy(&self, device_key: &str) {
        let mut policies = self.device_policy_lock();
        if !policies.devices.contains_key(device_key) {
            return;
        }
        if let Err(error) = self.persist_device_change(&mut policies, device_key, None) {
            tracing::warn!(%error, %device_key, "could not remove Bluetooth device policy");
        }
    }

    /// To be called before one looks at BlueZ, for [`Self::remember_snapshot`].
    pub fn observe(&self) -> Since {
        Since(self.runtime_lock().answers)
    }

    /// Saves what was seen, but not of what was being asked at any time since then: it may
    /// have been seen before BlueZ did it.
    pub fn remember_snapshot(&self, since: Since, snapshot: impl Into<RuntimeState>) {
        let mut runtime = self.runtime_lock();
        let mut seen = snapshot.into();
        for (fact, asked) in &runtime.asked {
            if !asked.open.is_empty() || asked.answered > since.0 {
                seen.set(fact, runtime.saved.get(fact));
            }
        }
        self.remember(&mut runtime.saved, seen);
    }

    /// To be called before BlueZ is asked: nobody may be there any more to hear its answer,
    /// and the next start must not undo what was asked.
    pub fn expect_power(&self, adapter_keys: &[String], powered: bool) -> Expected<'_> {
        let facts = adapter_keys.iter().cloned().map(Fact::Powered).collect();
        self.expect(facts, powered)
    }

    /// The same for the end of a connection.
    pub fn expect_disconnected(&self, device_key: &str) -> Expected<'_> {
        self.expect(vec![Fact::Connected(device_key.to_owned())], false)
    }

    fn expect(&self, facts: Vec<Fact>, value: bool) -> Expected<'_> {
        let mut runtime = self.runtime_lock();
        runtime.requests += 1;
        let request = runtime.requests;
        let mut saved = runtime.saved.clone();
        for fact in &facts {
            let asked = runtime.asked.entry(fact.clone()).or_default();
            if asked.open.is_empty() {
                asked.without = saved.get(fact);
            }
            asked.open.push((request, value));
            saved.set(fact, Some(value));
        }
        self.remember(&mut runtime.saved, saved);
        drop(runtime);
        Expected {
            store: self,
            request,
            facts,
        }
    }

    fn refused(&self, request: u64, facts: &[Fact]) {
        let mut runtime = self.runtime_lock();
        let mut saved = runtime.saved.clone();
        for fact in facts {
            let asked = runtime.asked.entry(fact.clone()).or_default();
            asked.open.retain(|(open, _)| *open != request);
            let last = asked.open.last().map(|(_, value)| *value);
            saved.set(fact, last.or(asked.without));
        }
        self.remember(&mut runtime.saved, saved);
    }

    fn ended(&self, request: u64, facts: &[Fact]) {
        let mut runtime = self.runtime_lock();
        runtime.answers += 1;
        let answered = runtime.answers;
        for fact in facts {
            let asked = runtime.asked.entry(fact.clone()).or_default();
            asked.answered = answered;
            // It is not there any more if it was refused.
            if let Some(at) = asked.open.iter().position(|(open, _)| *open == request) {
                asked.without = Some(asked.open.remove(at).1);
            }
        }
    }

    fn remember(&self, current: &mut RuntimeState, runtime: RuntimeState) {
        if *current == runtime {
            return;
        }
        if let Some(path) = &self.runtime_path
            && let Err(error) = state::write_json(path, &runtime, "Bluetooth runtime state")
        {
            tracing::warn!(%error, "could not persist Bluetooth runtime state");
            return;
        }
        *current = runtime;
    }

    pub fn runtime(&self) -> RuntimeState {
        self.runtime_lock().saved.clone()
    }

    fn persist_device_change(
        &self,
        policies: &mut DevicePolicyFile,
        key: &str,
        updated: Option<DevicePolicyOverrides>,
    ) -> Result<()> {
        let previous = policies.devices.remove_entry(key);
        if let Some(updated) = updated {
            policies.devices.insert(key.into(), updated);
        }
        let result = self.device_policy_path.as_ref().map_or(Ok(()), |path| {
            state::write_json(path, policies, "Bluetooth per-device policy")
        });
        if result.is_err() {
            // Roll back only the changed entry, not a clone of the entire registry.
            policies.devices.remove(key);
            policies.devices.extend(previous);
        }
        result
    }

    fn persist_policy(&self, policy: &ManagementPolicy) -> Result<()> {
        if let Some(path) = &self.policy_path {
            state::write_json(path, policy, "Bluetooth management policy")?;
        }
        Ok(())
    }

    fn policy_lock(&self) -> MutexGuard<'_, ManagementPolicy> {
        self.policy
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn runtime_lock(&self) -> MutexGuard<'_, Runtime> {
        self.runtime
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn device_policy_lock(&self) -> MutexGuard<'_, DevicePolicyFile> {
        self.device_policies
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

fn apply(policy: &mut ManagementPolicy, change: &ManagementChange) {
    fn set<T: Clone>(target: &mut T, value: Option<&T>) {
        if let Some(value) = value {
            target.clone_from(value);
        }
    }
    set(&mut policy.launch_state, change.launch_state.as_ref());
    set(
        &mut policy.preferred_adapter_key,
        change.preferred_adapter_key.as_ref(),
    );
    set(
        &mut policy.reconnect_on_resume,
        change.reconnect_on_resume.as_ref(),
    );
    set(
        &mut policy.trust_after_pair,
        change.trust_after_pair.as_ref(),
    );
    set(
        &mut policy.show_blocked_devices,
        change.show_blocked_devices.as_ref(),
    );
    set(
        &mut policy.show_recent_devices,
        change.show_recent_devices.as_ref(),
    );
}

impl DevicePolicyOverrides {
    fn effective(&self, global: &ManagementPolicy) -> DevicePolicy {
        DevicePolicy {
            reconnect_on_resume: self
                .reconnect_on_resume
                .unwrap_or(global.reconnect_on_resume),
            power_on_connect: self.power_on_connect.unwrap_or(true),
            wait_for_services: self.wait_for_services.unwrap_or(true),
            fast_pair_controls_enabled: self.fast_pair_controls_enabled.unwrap_or(true),
            audio_route_on_connect: self.audio_route_on_connect.unwrap_or_default(),
            preferred_audio_profile_key: self.preferred_audio_profile_key.clone(),
        }
    }

    fn apply(&mut self, change: &DevicePolicyChange) {
        fn set<T: Clone>(target: &mut Option<T>, value: Option<&Option<T>>) {
            if let Some(value) = value {
                target.clone_from(value);
            }
        }
        set(
            &mut self.audio_route_on_connect,
            change.audio_route_on_connect.as_ref(),
        );
        set(
            &mut self.preferred_audio_profile_key,
            change.preferred_audio_profile_key.as_ref(),
        );
        for (target, value) in [
            (&mut self.reconnect_on_resume, change.reconnect_on_resume),
            (&mut self.power_on_connect, change.power_on_connect),
            (&mut self.wait_for_services, change.wait_for_services),
            (
                &mut self.fast_pair_controls_enabled,
                change.fast_pair_controls_enabled,
            ),
        ] {
            set(target, value.as_ref());
        }
    }
}

impl RuntimeState {
    pub(crate) fn observed(
        adapter_power: HashMap<String, bool>,
        connected_device_keys: Vec<String>,
    ) -> Self {
        Self {
            version: RUNTIME_VERSION,
            adapter_power,
            connected_device_keys,
        }
    }

    fn get(&self, fact: &Fact) -> Option<bool> {
        match fact {
            Fact::Powered(key) => self.adapter_power.get(key).copied(),
            Fact::Connected(key) => Some(self.connected_device_keys.contains(key)),
        }
    }

    fn set(&mut self, fact: &Fact, value: Option<bool>) {
        if self.get(fact) == value {
            return;
        }
        match (fact, value) {
            (Fact::Powered(key), Some(powered)) => {
                self.adapter_power.insert(key.clone(), powered);
            }
            (Fact::Powered(key), None) => {
                self.adapter_power.remove(key);
            }
            (Fact::Connected(key), Some(true)) => self.connected_device_keys.push(key.clone()),
            (Fact::Connected(key), _) => self.connected_device_keys.retain(|it| it != key),
        }
    }

    pub fn adapter_power(&self) -> &HashMap<String, bool> {
        &self.adapter_power
    }
    pub fn connected_device_keys(&self) -> &[String] {
        &self.connected_device_keys
    }
}

fn load_state<T: DeserializeOwned + Default>(
    path: Option<&std::path::Path>,
    description: &str,
) -> Result<T> {
    path.map(|path| state::read_json(path, description))
        .transpose()
        .map(|value| value.flatten().unwrap_or_default())
}

const fn default_runtime_version() -> u8 {
    RUNTIME_VERSION
}
const fn default_device_policy_version() -> u8 {
    DEVICE_POLICY_VERSION
}

#[cfg(test)]
mod tests {
    use bt_api::model::LaunchState;

    use super::*;

    /// One adapter and one device.
    fn seen(powered: bool, connected: bool) -> RuntimeState {
        let connected = connected.then(|| "peer".to_owned());
        RuntimeState::observed(
            [("adapter".to_owned(), powered)].into(),
            connected.into_iter().collect(),
        )
    }

    #[test]
    fn what_is_seen_does_not_change_what_is_still_asked() {
        let store = ManagementStore::in_memory();
        store.remember_snapshot(store.observe(), seen(true, true));
        let adapter = ["adapter".to_owned()];

        let (off, apart) = (
            store.expect_power(&adapter, false),
            store.expect_disconnected("peer"),
        );
        let early = store.observe();
        store.remember_snapshot(store.observe(), seen(true, true));
        assert_eq!(store.runtime(), seen(false, false));

        // Two who ask for opposite things: the last one counts, unless it is refused.
        let on = store.expect_power(&adapter, true);
        assert_eq!(store.runtime(), seen(true, false));
        assert!(on.answered::<()>(Err(anyhow::anyhow!("no"))).is_err());
        assert_eq!(store.runtime(), seen(false, false));
        // Nobody waits for the last one any more, as at a stop. BlueZ may still do it.
        drop(store.expect_power(&adapter, true));
        assert_eq!(store.runtime(), seen(true, false));
        drop(store.expect_power(&adapter, false));

        // Who began to look before the answer came has nothing to say about it.
        drop((off, apart));
        store.remember_snapshot(early, seen(true, true));
        assert_eq!(store.runtime(), seen(false, false));
        store.remember_snapshot(store.observe(), seen(true, true));
        assert_eq!(store.runtime(), seen(true, true));
    }

    /// What BlueZ has refused is not for the next start to do.
    #[test]
    fn a_refusal_puts_back_what_was_there_before() {
        fn refuse(asked: super::Expected<'_>) {
            let refused = asked.answered::<()>(Err(anyhow::anyhow!("no")));
            assert!(refused.is_err());
        }
        let store = ManagementStore::in_memory();
        let adapter = ["adapter".to_owned()];
        // Nothing was known of it.
        refuse(store.expect_power(&adapter, false));
        assert_eq!(store.runtime(), RuntimeState::default());

        store.remember_snapshot(store.observe(), seen(true, true));
        refuse(store.expect_power(&adapter, false));
        refuse(store.expect_disconnected("peer"));
        assert_eq!(store.runtime(), seen(true, true));

        // Two who ask for opposite things, and both are refused.
        let (off, on) = (
            store.expect_power(&adapter, false),
            store.expect_power(&adapter, true),
        );
        refuse(off);
        refuse(on);
        assert_eq!(store.runtime(), seen(true, true));

        // BlueZ has done the first thing, or may still do it: that is there now.
        for first in [Some(()), None] {
            store.remember_snapshot(store.observe(), seen(true, true));
            let (off, on) = (
                store.expect_power(&adapter, false),
                store.expect_power(&adapter, true),
            );
            match first {
                Some(done) => off.answered(Ok(done)).unwrap(),
                None => drop(off),
            }
            assert_eq!(store.runtime(), seen(true, true));
            refuse(on);
            assert_eq!(store.runtime(), seen(false, true));
        }
    }

    /// Every setting of a device by itself: how it is set, and how it is taken back.
    fn settings() -> Vec<(DevicePolicyChange, DevicePolicyChange, DevicePolicy)> {
        let same = DevicePolicyChange::default;
        let defaults = ManagementStore::in_memory().device_policy("peer");
        macro_rules! setting {
            ($name:ident, $value:expr, $seen:expr) => {
                (
                    DevicePolicyChange {
                        $name: Some(Some($value)),
                        ..same()
                    },
                    DevicePolicyChange {
                        $name: Some(None),
                        ..same()
                    },
                    DevicePolicy {
                        $name: $seen,
                        ..defaults.clone()
                    },
                )
            };
        }
        vec![
            setting!(reconnect_on_resume, false, false),
            setting!(power_on_connect, false, false),
            setting!(wait_for_services, false, false),
            setting!(fast_pair_controls_enabled, false, false),
            setting!(
                audio_route_on_connect,
                AudioRoute::Switch,
                AudioRoute::Switch
            ),
            setting!(
                preferred_audio_profile_key,
                "profile".into(),
                Some("profile".into())
            ),
        ]
    }

    #[test]
    fn each_setting_of_a_device_is_saved_and_can_be_taken_back() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("known-device-policies.json");
        let load = || ManagementStore::load(None, None, Some(path.clone())).unwrap();
        let mut store = load();
        let defaults = store.device_policy("peer");
        for (set, reset, expected) in settings() {
            let policy = store.update_device_policy("peer", &set).unwrap();
            assert_eq!(policy, expected);
            assert_ne!(policy, defaults);
            store = load();
            assert_eq!(store.device_policy("peer"), policy);
            assert_eq!(store.device_policy("other"), defaults);
            // What is not said stays as it is.
            let unchanged = DevicePolicyChange::default();
            assert_eq!(
                store.update_device_policy("peer", &unchanged).unwrap(),
                policy
            );
            assert_eq!(
                store.update_device_policy("peer", &reset).unwrap(),
                defaults
            );
        }
    }

    #[test]
    fn a_setting_that_is_not_saved_is_not_made() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("known-device-policies.json");
        let mut store = ManagementStore::load(None, None, Some(path.clone())).unwrap();
        let defaults = store.device_policy("peer");
        let power = |on| DevicePolicyChange {
            power_on_connect: Some(on),
            ..Default::default()
        };
        let policy = store
            .update_device_policy("peer", &power(Some(false)))
            .unwrap();
        store
            .update_device_policy("other", &power(Some(false)))
            .unwrap();
        // Failed updates and Forget must both leave the saved and live policy retryable.
        store.device_policy_path = Some(path.join("blocked.json"));
        for key in ["peer", "new"] {
            let controls = DevicePolicyChange {
                fast_pair_controls_enabled: Some(Some(false)),
                ..Default::default()
            };
            assert!(store.update_device_policy(key, &controls).is_err());
        }
        assert!(store.update_device_policy("peer", &power(None)).is_err());
        store.forget_device_policy("peer");
        store.forget_device_policy("missing");
        assert_eq!(store.device_policy("peer"), policy);
        assert_eq!(store.device_policy("other"), policy);
        assert_eq!(store.device_policy("new"), defaults);
        let saved = ManagementStore::load(None, None, Some(path.clone())).unwrap();
        assert_eq!(saved.device_policy("peer"), policy);
        assert_eq!(saved.device_policy("new"), defaults);
        store.device_policy_path = Some(path.clone());
        store.forget_device_policy("peer");
        store.forget_device_policy("peer");
        assert_eq!(store.device_policy("peer"), defaults);
        let saved = ManagementStore::load(None, None, Some(path)).unwrap();
        assert_eq!(saved.device_policy("peer"), defaults);
        assert_eq!(saved.device_policy("other"), policy);
    }

    #[test]
    fn the_settings_for_every_device_are_saved_one_by_one() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let load = || ManagementStore::load(Some(path.clone()), None, None);
        let store = load().unwrap();
        let mut expected = ManagementPolicy::default();
        let mut set = |change: ManagementChange, made: fn(&mut ManagementPolicy)| {
            made(&mut expected);
            assert_eq!(store.update(&change).unwrap(), expected);
            assert_eq!(store.policy(), expected);
            assert_eq!(load().unwrap().policy(), expected);
        };
        let same = ManagementChange::default;
        set(same(), |_| ());
        set(
            ManagementChange {
                launch_state: Some(LaunchState::Disable),
                preferred_adapter_key: Some("adapter-opaque".into()),
                ..same()
            },
            |policy| {
                policy.launch_state = LaunchState::Disable;
                policy.preferred_adapter_key = "adapter-opaque".into();
            },
        );
        set(
            ManagementChange {
                reconnect_on_resume: Some(false),
                trust_after_pair: Some(false),
                ..same()
            },
            |policy| {
                policy.reconnect_on_resume = false;
                policy.trust_after_pair = false;
            },
        );
        set(
            ManagementChange {
                preferred_adapter_key: Some(String::new()),
                show_blocked_devices: Some(true),
                show_recent_devices: Some(true),
                ..same()
            },
            |policy| {
                policy.preferred_adapter_key = String::new();
                policy.show_blocked_devices = true;
                policy.show_recent_devices = true;
            },
        );
    }

    /// The files have been on disks for a while, and the daemon reads what it wrote.
    #[test]
    fn what_was_written_before_is_still_read() {
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = directory.path().join(name);
            std::fs::write(&path, text).unwrap();
            Some(path)
        };
        let policy = file(
            "settings.json",
            r#"{"version":1,"launch_state":"disable","trust_after_pair":false}"#,
        );
        let devices = file(
            "known-device-policies.json",
            r#"{"version":1,"devices":{"peer":{"trust_after_pair":false,"audio_route_on_connect":"switch"}}}"#,
        );
        let store = ManagementStore::load(policy, None, devices).unwrap();
        assert_eq!(store.policy().launch_state, LaunchState::Disable);
        assert!(!store.policy().trust_after_pair);
        // Trust was once a setting of each device. It is passed over, and goes when its file is
        // written again.
        let peer = store.device_policy("peer");
        assert_eq!(peer.audio_route_on_connect, AudioRoute::Switch);
        let off = DevicePolicyChange {
            power_on_connect: Some(Some(false)),
            ..Default::default()
        };
        store.update_device_policy("other", &off).unwrap();
        let left = std::fs::read_to_string(directory.path().join("known-device-policies.json"));
        assert!(!left.unwrap().contains("trust"));
        let unknown = file("other.json", r#"{"version":1,"launch_state":"sometimes"}"#);
        assert!(ManagementStore::load(unknown, None, None).is_err());
    }
}
