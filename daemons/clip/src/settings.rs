use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use clip_api::{
    LEFT_AFTER_DELETING,
    replies::{RetentionLimits, UpdatedSettings},
};
pub use clip_api::{
    params::SettingsUpdate,
    replies::{CaptureState, ClipboardSettings, RetentionState},
};
use shelllist_daemon_core::AtomicFilePolicy;
use tokio::{sync::Mutex as AsyncMutex, task::spawn_blocking};

mod services;
use crate::{
    backend::{BackendError, BackendErrorKind, BackendResult, invalid_data, operation_error},
    capture::CaptureControl,
    history_store::{HistoryStore, StorePolicy},
};
use services::PolicyControl;

const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

fn retention_limits(policy: StorePolicy) -> RetentionLimits {
    RetentionLimits {
        max_entries: policy.max_entries,
        max_favorites: policy.max_favorites,
        max_entry_bytes: policy.max_entry_bytes,
        max_total_bytes: policy.max_total_bytes,
    }
}

fn apply_update(
    update: SettingsUpdate,
    value: &ClipboardSettings,
) -> BackendResult<ClipboardSettings> {
    Ok(ClipboardSettings {
        max_entries: validated_update(update.max_entries, value.max_entries, 1..=100_000)?,
        max_favorites: validated_update(update.max_favorites, value.max_favorites, 1..=10_000)?,
        max_entry_bytes: validated_update(
            update.max_entry_bytes,
            value.max_entry_bytes,
            64 * 1024..=64 * 1024 * 1024,
        )?,
        collapse_self_echoes: update
            .collapse_self_echoes
            .unwrap_or(value.collapse_self_echoes),
        ..*value
    })
}

pub struct SettingsManager {
    state: StdMutex<SettingsState>,
    path: Option<PathBuf>,
    transaction: AsyncMutex<()>,
    stopping: AtomicBool,
    policy: Arc<dyn PolicyControl>,
    capture: Arc<dyn CaptureControl>,
}

/// What the settings refuse for reasons of their own. What the store refuses keeps its kind, so
/// that a caller can tell what may be asked again.
fn failed(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorKind::OperationFailed, message)
}

struct SettingsState {
    value: ClipboardSettings,
    /// Why the saved file was not used. The manager then runs on a privacy-safe
    /// fallback (paused capture, store-adopted retention) until a save repairs it.
    load_error: Option<String>,
    /// There is no saved file, which is as it should be only for a new installation.
    missing: bool,
    capture_verified: bool,
    capture_error: Option<String>,
    /// Why recording does not run although it is switched on, from the last attempt.
    stopped: Option<String>,
}

impl SettingsManager {
    fn load(path: Option<PathBuf>) -> Self {
        let (value, load_error) = match load_settings(path.as_deref()) {
            Ok(value) => (value, None),
            Err(error) => (ClipboardSettings::default(), Some(error)),
        };
        let missing = path.as_deref().is_some_and(|path| {
            fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        });
        Self {
            state: StdMutex::new(SettingsState {
                value,
                load_error,
                missing,
                capture_verified: false,
                capture_error: Some("Capture state has not been verified".into()),
                stopped: None,
            }),
            path,
            transaction: AsyncMutex::new(()),
            stopping: AtomicBool::new(false),
            policy: Arc::new(services::Unavailable::default()),
            capture: Arc::new(crate::capture::Unavailable),
        }
    }
}

/// Dropping an incomplete transition leaves admission closed. Never resume from
/// Drop: cancelled/destructive operations must not replay queued clipboard data.
pub(crate) struct CaptureGuard<'a> {
    manager: &'a SettingsManager,
    _transaction: tokio::sync::MutexGuard<'a, ()>,
}

impl CaptureGuard<'_> {
    pub(crate) async fn resume(self) -> BackendResult<()> {
        self.manager
            .apply_capture(&self.manager.preferences()?)
            .await
    }
}

type SettingsWriter = fn(Option<&Path>, &ClipboardSettings) -> BackendResult<()>;
const SETTINGS_SAVED: &str = "Clipboard settings were saved";
const CAPTURE_SAVED: &str = "Capture preference was saved";

impl SettingsManager {
    /// API-only instances have no persistence path or implicit desktop intent.
    pub(crate) fn isolated() -> Self {
        Self {
            state: StdMutex::new(SettingsState {
                value: ClipboardSettings::default(),
                load_error: None,
                missing: false,
                capture_verified: false,
                capture_error: None,
                stopped: None,
            }),
            path: None,
            transaction: AsyncMutex::new(()),
            stopping: AtomicBool::new(false),
            policy: Arc::new(services::Unavailable::default()),
            capture: Arc::new(crate::capture::Unavailable),
        }
    }

    pub(crate) fn with_capture(path: Option<PathBuf>, capture: Arc<dyn CaptureControl>) -> Self {
        Self {
            capture,
            ..Self::load(path)
        }
    }

    pub(crate) fn with_store(
        path: Option<PathBuf>,
        capture: Arc<dyn CaptureControl>,
        store: HistoryStore,
    ) -> Self {
        Self {
            capture,
            policy: Arc::new(store),
            ..Self::load(path)
        }
    }

    /// For a daemon whose history is damaged. Nothing can be recorded, and `reason` says why.
    pub(crate) fn without_history(path: Option<PathBuf>, reason: BackendError) -> Self {
        Self {
            policy: Arc::new(services::Unavailable(Some(reason))),
            ..Self::load(path)
        }
    }

    /// Legacy booleans never assert privacy unless capture state is verified.
    pub fn get(&self) -> BackendResult<ClipboardSettings> {
        let state = self.validated_state()?;
        let mut settings = state.value;
        if !state.capture_verified {
            settings.capture_paused = false;
            settings.private_mode = false;
        }
        Ok(settings)
    }

    fn preferences(&self) -> BackendResult<ClipboardSettings> {
        Ok(self.validated_state()?.value)
    }

    fn lock_state(&self, error: &str) -> BackendResult<MutexGuard<'_, SettingsState>> {
        self.state.lock().map_err(|_| failed(error))
    }

    fn validated_state(&self) -> BackendResult<MutexGuard<'_, SettingsState>> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(BackendError::unavailable(
                "Clipboard service is shutting down",
            ));
        }
        self.lock_state("Clipboard settings are unavailable")
    }

    /// Why the saved settings file was not used, if it was not.
    pub(crate) fn load_error(&self) -> Option<String> {
        self.state.lock().ok()?.load_error.clone()
    }

    pub async fn update(&self, update: SettingsUpdate) -> BackendResult<UpdatedSettings> {
        let _transaction = self.transaction.lock().await;
        let current = self.preferences()?;
        let mut updated = apply_update(update, &current)?;
        // Without a history there is nothing they could be set for, so save nothing.
        self.policy.usable().await?;
        if retention_changed(&current, &updated) {
            self.quiesce_or_resume().await?;
        }
        if updated != current {
            updated = match self.save(updated, persist, SETTINGS_SAVED).await {
                Ok(updated) => updated,
                Err(error) => {
                    // Nothing has changed, so recording goes on as before.
                    let _ = self.apply_capture(&current).await;
                    return Err(error);
                }
            };
        }
        // A saved preference is not evidence of applied SQL policy. Retry even
        // when the requested value is unchanged after a previous failure.
        let removed = self
            .apply_retention(&updated)
            .await
            .map_err(|error| error.after(SETTINGS_SAVED))?;
        self.apply_capture(&updated)
            .await
            .map_err(|error| error.after(SETTINGS_SAVED))?;
        let entries = if removed == 1 { "entry" } else { "entries" };
        Ok(UpdatedSettings {
            settings: self.get()?,
            message: (removed > 0).then(|| {
                format!("The new limits removed {removed} {entries}. {LEFT_AFTER_DELETING}")
            }),
        })
    }

    pub(crate) async fn initialize_retention(&self) -> BackendResult<()> {
        let _transaction = self.transaction.lock().await;
        if let Some(error) = self.load_error() {
            // Never apply fallback retention from an unreadable file: default
            // limits could prune history the user kept under larger ones. Adopt
            // the limits the store last enforced instead; capture stays paused.
            let limits = self.policy.policy().await?;
            self.adopt(&limits, None)?;
            return Err(failed(format!(
                "{error}; capture stays paused until settings are saved again"
            )));
        }
        if self
            .lock_state("Clipboard settings are unavailable")?
            .missing
        {
            // The same for a file that is lost, as when a history is restored without it.
            let limits = self.policy.policy().await?;
            if let Some(notice) = without_file(&limits, self.policy.held().await?) {
                tracing::warn!(%notice, "Clipboard settings are missing");
                return self.adopt(&limits, Some(notice));
            }
        }
        // Store admission starts closed. Do not pause the untouched controller:
        // a valid active preference must retain its first-start bootstrap.
        let limits = store_policy(&self.preferences()?);
        self.policy.apply(limits).await.map(drop)
    }

    /// Go on with the limits of the history, so that none of it is removed.
    fn adopt(&self, limits: &StorePolicy, notice: Option<String>) -> BackendResult<()> {
        let mut state = self.lock_state("Clipboard settings are unavailable")?;
        let adopted = ClipboardSettings {
            max_entries: limits.max_entries,
            max_favorites: limits.max_favorites,
            max_entry_bytes: limits.max_entry_bytes,
            ..state.value
        };
        if validate_loaded_settings(adopted).is_ok() {
            state.value = adopted;
        }
        if notice.is_some() {
            state.load_error = notice;
        }
        Ok(())
    }

    pub(crate) async fn retention_state(&self) -> BackendResult<RetentionState> {
        let desired = self.preferences()?;
        let result = self.policy.policy().await;
        Ok(RetentionState {
            desired_max_entries: desired.max_entries,
            desired_max_favorites: desired.max_favorites,
            desired_max_entry_bytes: desired.max_entry_bytes,
            desired_max_total_bytes: MAX_TOTAL_BYTES,
            synchronized: result
                .as_ref()
                .is_ok_and(|limits| limits_match(limits, &desired)),
            error: result.as_ref().err().map(ToString::to_string),
            effective: result.ok().map(retention_limits),
        })
    }

    async fn retention_matches(&self, desired: &ClipboardSettings) -> bool {
        self.policy
            .policy()
            .await
            .is_ok_and(|limits| limits_match(&limits, desired))
    }

    async fn apply_retention(&self, desired: &ClipboardSettings) -> BackendResult<u64> {
        if self.retention_matches(desired).await {
            return Ok(0);
        }
        self.quiesce_locked().await?;
        self.policy.apply(store_policy(desired)).await
    }

    async fn quiesce_locked(&self) -> BackendResult<()> {
        let _ = self.record_capture(Err(failed("Capture is quiesced for a policy transition")));
        self.capture.set_paused(true, 0).await.map_err(failed)?;
        self.close_admission().await
    }

    /// What asked for the pause does not happen if this fails, so recording goes on. If it
    /// cannot, the capture state says why.
    async fn quiesce_or_resume(&self) -> BackendResult<()> {
        let Err(error) = self.quiesce_locked().await else {
            return Ok(());
        };
        Err(match self.apply_capture(&self.preferences()?).await {
            Ok(()) => error,
            Err(stopped) => error.and(&format!(". Capture remains stopped: {stopped}")),
        })
    }

    async fn close_admission(&self) -> BackendResult<()> {
        self.policy.close().await
    }

    pub(crate) async fn quiesce(&self) -> BackendResult<CaptureGuard<'_>> {
        let transaction = self.transaction.lock().await;
        self.quiesce_or_resume().await?;
        Ok(CaptureGuard {
            manager: self,
            _transaction: transaction,
        })
    }

    async fn save(
        &self,
        updated: ClipboardSettings,
        write: SettingsWriter,
        saved: &str,
    ) -> BackendResult<ClipboardSettings> {
        let path = self.path.clone();
        let updated = spawn_blocking(move || write(path.as_deref(), &updated).map(|()| updated))
            .await
            .map_err(operation_error)??;
        self.commit(updated).map_err(|error| error.after(saved))
    }

    fn commit(&self, value: ClipboardSettings) -> BackendResult<ClipboardSettings> {
        let mut state = self.lock_state("Clipboard settings are unavailable")?;
        if state.value.capture_paused != value.capture_paused
            || state.value.private_mode != value.private_mode
        {
            state.capture_verified = false;
        }
        state.value = value;
        state.load_error = None;
        state.missing = false;
        Ok(value)
    }

    pub async fn set_paused(
        &self,
        paused: bool,
        private: bool,
    ) -> BackendResult<ClipboardSettings> {
        let _transaction = self.transaction.lock().await;
        let mut updated = self.preferences()?;
        updated.capture_paused = paused;
        updated.private_mode = paused && private;
        if !paused {
            // Nothing can be recorded without a history. A pause is saved all the same.
            self.policy.usable().await?;
        }
        let updated = match self.save(updated, persist, CAPTURE_SAVED).await {
            Ok(updated) => updated,
            Err(error) => {
                // Stop locally even if intent cannot be persisted. Never claim
                // that this pause survives restart or matches saved settings.
                if paused {
                    let _ = self.capture.set_paused(true, 0).await;
                    let _ = self.close_admission().await;
                    let _ = self.record_capture(Err(error.clone()));
                }
                return Err(error);
            }
        };
        // Idempotent control is intentional: a prior failure or external restart
        // must never turn a repeated request into a false success.
        self.apply_capture(&updated).await?;
        self.get()
    }

    pub fn capture_state(&self) -> BackendResult<CaptureState> {
        let state = self.lock_state("Capture state is unavailable")?;
        Ok(CaptureState {
            desired_paused: state.value.capture_paused,
            desired_private_mode: state.value.private_mode,
            paused: state.capture_verified.then_some(state.value.capture_paused),
            private_mode: state.capture_verified && state.value.private_mode,
            verified: state.capture_verified,
            error: state.capture_error.clone(),
            last_dropped: self.capture.last_dropped(),
        })
    }

    fn record_capture(&self, result: BackendResult<()>) -> BackendResult<()> {
        let mut state = self.lock_state("Capture state is unavailable")?;
        state.capture_verified = result.is_ok();
        state.capture_error = result.as_ref().err().map(ToString::to_string);
        result
    }

    async fn verify_capture(&self, desired: bool) -> BackendResult<()> {
        let actual = self.capture.is_paused().await.map_err(failed)?;
        (actual == desired)
            .then_some(())
            .ok_or_else(|| failed("Capture service does not match the saved preference"))
    }

    async fn apply_capture(&self, updated: &ClipboardSettings) -> BackendResult<()> {
        let _ = self.record_capture(Err(failed("Capture transition is not yet verified")));
        let result = async {
            if !updated.capture_paused && !self.retention_matches(updated).await {
                self.quiesce_locked().await?;
                // Without a history that is the reason.
                self.policy.usable().await?;
                return Err(failed(
                    "Capture is disabled until store retention/limits are synchronized",
                ));
            }
            self.capture
                .set_paused(updated.capture_paused, updated.max_entry_bytes)
                .await
                .map_err(failed)?;
            if updated.capture_paused {
                self.close_admission().await?;
            }
            self.verify_capture(updated.capture_paused).await
        }
        .await;
        self.lock_state("Capture state is unavailable")?.stopped =
            result.as_ref().err().map(ToString::to_string);
        self.record_capture(result)
    }

    pub(crate) async fn stop_capture(&self) -> BackendResult<()> {
        // Serialize with policy/wipe/resume transitions and prevent a request
        // already accepted by a transport from reopening capture at shutdown.
        let _transaction = self.transaction.lock().await;
        self.stopping.store(true, Ordering::Release);
        self.quiesce_locked().await
    }

    pub async fn reconcile_capture(&self) -> BackendResult<()> {
        let _transaction = self.transaction.lock().await;
        self.apply_capture(&self.preferences()?).await
    }

    pub async fn refresh_capture(&self) -> BackendResult<()> {
        let _transaction = self.transaction.lock().await;
        let verified = self
            .verify_capture(self.preferences()?.capture_paused)
            .await;
        let stopped = self
            .lock_state("Capture state is unavailable")?
            .stopped
            .clone();
        self.record_capture(verified.map_err(|error| match stopped {
            Some(why) => failed(format!("{why}. Pause and resume recording to try again")),
            None => error,
        }))
    }
}

fn validated_update<T: Copy + PartialOrd>(
    update: Option<T>,
    current: T,
    range: std::ops::RangeInclusive<T>,
) -> BackendResult<T> {
    if update.is_some_and(|value| !range.contains(&value)) {
        return Err(invalid_data(
            "Clipboard setting is outside the supported range",
        ));
    }
    Ok(update.unwrap_or(current))
}

fn retention_changed(a: &ClipboardSettings, b: &ClipboardSettings) -> bool {
    (a.max_entries, a.max_favorites, a.max_entry_bytes)
        != (b.max_entries, b.max_favorites, b.max_entry_bytes)
}

fn limits_match(limits: &StorePolicy, desired: &ClipboardSettings) -> bool {
    limits.max_entries == desired.max_entries
        && limits.max_favorites == desired.max_favorites
        && limits.max_entry_bytes == desired.max_entry_bytes
        && limits.max_total_bytes == MAX_TOTAL_BYTES
}

fn store_policy(value: &ClipboardSettings) -> StorePolicy {
    StorePolicy {
        admission: false,
        max_entries: value.max_entries,
        max_favorites: value.max_favorites,
        max_entry_bytes: value.max_entry_bytes,
        max_total_bytes: MAX_TOTAL_BYTES,
    }
}

/// What to say of a history whose settings file is missing. Nothing for a new installation.
fn without_file(limits: &StorePolicy, (regular, favorites): (u64, u64)) -> Option<String> {
    let default = limits_match(limits, &ClipboardSettings::default());
    if default && regular + favorites == 0 {
        return None;
    }
    let hold = format!(
        "{} entries, {} favorites and {} bytes for each",
        limits.max_entries, limits.max_favorites, limits.max_entry_bytes
    );
    let over = regular.saturating_sub(limits.max_entries.into())
        + favorites.saturating_sub(limits.max_favorites.into());
    // More than its own limits allow is there only if it had lost them and got the default ones.
    Some(if over > 0 {
        format!(
            "The settings file is missing, and the history does not say its limits either. The \
             default ones hold: {hold}. What is recorded next removes the oldest {over} above \
             them, so set the limits before"
        )
    } else {
        format!(
            "The settings file is missing. Until settings are saved, the limits stored with the \
             history hold: {hold}"
        )
    })
}

fn load_settings(path: Option<&Path>) -> Result<ClipboardSettings, String> {
    let Some(path) = path else {
        return Ok(ClipboardSettings::default());
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ClipboardSettings::default());
        }
        Err(_) => return Err("Clipboard settings could not be read".into()),
    };
    let value = serde_json::from_slice(&bytes)
        .map_err(|_| "Clipboard settings file is invalid".to_owned())?;
    validate_loaded_settings(value)
}

fn validate_loaded_settings(value: ClipboardSettings) -> Result<ClipboardSettings, String> {
    let checked = SettingsUpdate {
        max_entries: Some(value.max_entries),
        max_favorites: Some(value.max_favorites),
        max_entry_bytes: Some(value.max_entry_bytes),
        collapse_self_echoes: None,
    };
    apply_update(checked, &value).map_err(|error| error.to_string())?;
    if value.private_mode && !value.capture_paused {
        return Err("Private mode requires a paused capture preference".into());
    }
    Ok(value)
}

fn persist(path: Option<&Path>, value: &ClipboardSettings) -> BackendResult<()> {
    let Some(path) = path else {
        return Ok(());
    };
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|_| failed("Clipboard settings could not be encoded"))?;
    shelllist_daemon_core::write_bytes_atomic(path, &bytes, AtomicFilePolicy::PRIVATE)
        .map_err(|error| failed(format!("Clipboard settings could not be written: {error}")))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{Arc, atomic::Ordering::SeqCst},
    };

    use tempfile::tempdir;

    use super::{ClipboardSettings, SettingsManager, SettingsState, load_settings};

    fn manager(path: Option<std::path::PathBuf>) -> (SettingsManager, Arc<MockServices>) {
        let services = Arc::new(MockServices::default());
        let manager = SettingsManager {
            state: std::sync::Mutex::new(SettingsState {
                value: ClipboardSettings {
                    capture_paused: false,
                    ..Default::default()
                },
                load_error: None,
                missing: false,
                capture_verified: false,
                capture_error: None,
                stopped: None,
            }),
            path,
            transaction: Default::default(),
            stopping: Default::default(),
            policy: services.clone(),
            capture: services.clone(),
        };
        (manager, services)
    }

    #[derive(Default)]
    struct MockServices {
        attempts: std::sync::atomic::AtomicUsize,
        fail: std::sync::atomic::AtomicBool,
        fail_resume: std::sync::atomic::AtomicBool,
        paused: std::sync::atomic::AtomicBool,
        policy: std::sync::Mutex<super::StorePolicy>,
        fail_policy: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl super::PolicyControl for MockServices {
        async fn policy(&self) -> crate::backend::BackendResult<super::StorePolicy> {
            Ok(self.policy.lock().unwrap().clone())
        }
        async fn apply(&self, policy: super::StorePolicy) -> crate::backend::BackendResult<u64> {
            if self.fail_policy.load(SeqCst) {
                return Err(super::failed("injected policy failure"));
            }
            *self.policy.lock().unwrap() = policy;
            Ok(0)
        }
    }

    #[async_trait::async_trait]
    impl crate::capture::CaptureControl for MockServices {
        async fn set_paused(&self, paused: bool, _: u64) -> Result<(), String> {
            self.attempts.fetch_add(1, SeqCst);
            if self.fail.load(SeqCst) || (!paused && self.fail_resume.load(SeqCst)) {
                return Err("injected failure".into());
            }
            self.paused.store(paused, SeqCst);
            self.policy.lock().unwrap().admission = !paused;
            Ok(())
        }
        async fn is_paused(&self) -> Result<bool, String> {
            Ok(self.paused.load(SeqCst))
        }
    }

    #[tokio::test]
    async fn failed_pause_retries_and_never_asserts_unverified_privacy() {
        let (manager, services) = manager(None);
        services.fail.store(true, SeqCst);
        assert!(manager.set_paused(true, true).await.is_err());
        assert!(!manager.get().unwrap().private_mode);
        assert!(manager.capture_state().unwrap().desired_private_mode);
        assert!(manager.preferences().unwrap().capture_paused);
        assert_eq!(manager.capture_state().unwrap().paused, None);
        services.fail.store(false, SeqCst);
        assert!(manager.set_paused(true, true).await.unwrap().private_mode);
        assert_eq!(services.attempts.load(SeqCst), 2);
        // Detect an external capture restart instead of retaining a privacy claim.
        services.paused.store(false, SeqCst);
        assert!(manager.refresh_capture().await.is_err());
        assert!(!manager.get().unwrap().private_mode);
        manager.reconcile_capture().await.unwrap();
        assert!(manager.get().unwrap().private_mode);
        manager.set_paused(false, false).await.unwrap();
        assert!(!manager.preferences().unwrap().capture_paused);
    }

    /// What refuses the first step of a wipe or of new limits may come after the pause.
    #[tokio::test]
    async fn recording_runs_again_when_nothing_came_of_what_it_was_stopped_for() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        services.fail_policy.store(true, SeqCst);
        let refused = manager.quiesce().await.err().unwrap();
        assert!(refused.to_string().contains("injected"), "{refused}");
        let limits = super::SettingsUpdate {
            max_entries: Some(7),
            ..Default::default()
        };
        manager.update(limits).await.unwrap_err();
        assert!(!services.paused.load(SeqCst));
        manager.refresh_capture().await.unwrap();
        assert!(manager.capture_state().unwrap().verified);

        // If it does not run again either, whoever asks reads why.
        services.fail_resume.store(true, SeqCst);
        let refused = manager.quiesce().await.err().unwrap();
        assert!(refused.to_string().contains("remains stopped"), "{refused}");
        assert!(manager.refresh_capture().await.is_err());
        let error = manager.capture_state().unwrap().error.unwrap();
        assert!(error.contains("injected failure"), "{error}");
    }

    #[tokio::test]
    async fn abandoned_quiesce_stays_closed_and_serializes_policy_changes() {
        let (manager, services) = manager(None);
        let guard = manager.quiesce().await.unwrap();
        assert!(services.paused.load(SeqCst));
        assert!(!manager.capture_state().unwrap().verified);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(10),
                manager.set_paused(false, false)
            )
            .await
            .is_err()
        );
        drop(guard);
        assert!(services.paused.load(SeqCst));
        manager.quiesce().await.unwrap().resume().await.unwrap();
        assert!(!services.paused.load(SeqCst));
        assert!(manager.capture_state().unwrap().verified);
    }

    #[tokio::test]
    async fn failed_persistence_stops_capture_without_claiming_durable_privacy() {
        let directory = tempdir().unwrap();
        // A directory cannot be replaced by the atomic settings file.
        let (manager, services) = manager(Some(directory.path().to_owned()));
        assert!(manager.set_paused(true, true).await.is_err());
        assert!(services.paused.load(SeqCst));
        let state = manager.capture_state().unwrap();
        assert!(!state.verified);
        assert!(!state.private_mode);
        assert!(!state.desired_paused);
    }

    #[tokio::test]
    async fn paused_settings_apply_to_the_real_sql_store() {
        let directory = tempdir().unwrap();
        let store = super::HistoryStore::open(&directory.path().join("history.db")).unwrap();
        let (mut manager, _) = manager(None);
        manager.state.lock().unwrap().value.capture_paused = true;
        manager.policy = Arc::new(store.clone());
        manager.initialize_retention().await.unwrap();
        manager
            .update(super::SettingsUpdate {
                max_entries: Some(25),
                max_favorites: Some(10),
                ..Default::default()
            })
            .await
            .unwrap();
        let effective = store.policy().unwrap();
        assert_eq!(effective.max_entries, 25);
        assert_eq!(effective.max_favorites, 10);
        assert!(!effective.admission);
        assert!(store.insert("text/plain", b"must not be captured").is_err());
        assert!(manager.retention_state().await.unwrap().synchronized);
        store.shutdown().unwrap();
    }

    #[tokio::test]
    async fn shutdown_fences_capture_and_rejects_late_resume() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        assert!(!services.paused.load(SeqCst));
        manager.stop_capture().await.unwrap();
        assert!(services.paused.load(SeqCst));
        assert!(!services.policy.lock().unwrap().admission);
        assert!(manager.set_paused(false, false).await.is_err());
        assert!(manager.reconcile_capture().await.is_err());
        assert!(services.paused.load(SeqCst));
    }

    #[tokio::test]
    async fn startup_policy_is_closed_without_consuming_capture_bootstrap() {
        let (manager, services) = manager(None);
        manager.initialize_retention().await.unwrap();
        assert!(!services.policy.lock().unwrap().admission);
        assert_eq!(services.attempts.load(SeqCst), 0);
        manager.reconcile_capture().await.unwrap();
        assert!(!services.paused.load(SeqCst));
        assert!(services.policy.lock().unwrap().admission);
    }

    #[tokio::test]
    async fn retention_is_applied_directly_and_failure_changes_nothing() {
        let (manager, services) = manager(None);
        manager
            .update(super::SettingsUpdate {
                max_entries: Some(42),
                max_entry_bytes: Some(64 * 1024 * 1024),
                ..Default::default()
            })
            .await
            .unwrap();
        let policy = services.policy.lock().unwrap().clone();
        assert_eq!(policy.max_entries, 42);
        assert_eq!(policy.max_entry_bytes, 64 * 1024 * 1024);
        assert_eq!(policy.max_total_bytes, super::MAX_TOTAL_BYTES);
        assert!(manager.retention_state().await.unwrap().synchronized);
        services.fail_policy.store(true, SeqCst);
        assert!(
            manager
                .update(super::SettingsUpdate {
                    max_entries: Some(43),
                    ..Default::default()
                })
                .await
                .is_err()
        );
        assert!(!services.paused.load(SeqCst));
        assert!(services.policy.lock().unwrap().admission);
        assert!(manager.capture_state().unwrap().verified);
        assert_eq!(manager.get().unwrap().max_entries, 42);
        services.fail_policy.store(false, SeqCst);
        manager
            .update(super::SettingsUpdate {
                max_entries: Some(43),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(!services.paused.load(SeqCst));
        assert_eq!(services.policy.lock().unwrap().max_entries, 43);
    }

    /// Recording that only opens and closes the store.
    struct Opens(super::HistoryStore, std::sync::atomic::AtomicBool);
    #[async_trait::async_trait]
    impl crate::capture::CaptureControl for Opens {
        async fn set_paused(&self, paused: bool, _: u64) -> Result<(), String> {
            let mut policy = self.0.policy().unwrap();
            policy.admission = !paused;
            self.0.apply_policy(policy).unwrap();
            self.1.store(paused, SeqCst);
            Ok(())
        }
        async fn is_paused(&self) -> Result<bool, String> {
            Ok(self.1.load(SeqCst))
        }
    }

    /// The file of the settings may be lost, or the history restored without it. What it holds
    /// was kept under the limits that it has itself.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_a_settings_file_the_limits_stored_with_the_history_hold() {
        let directory = tempdir().unwrap();
        let file = directory.path().join("settings.json");
        let path = directory.path().join("history.db");
        let start = async || {
            let store = super::HistoryStore::open(&path).unwrap();
            let capture = Arc::new(Opens(store.clone(), true.into()));
            let manager = SettingsManager::with_store(Some(file.clone()), capture, store.clone());
            manager.initialize_retention().await.unwrap();
            manager.reconcile_capture().await.unwrap();
            (store, manager)
        };
        let copy = |store: &super::HistoryStore, n: u32| {
            store.insert("text/plain", format!("made-up {n}").as_bytes())
        };
        let held = |store: &super::HistoryStore| store.held().unwrap().0;

        // A new installation has neither, and there is nothing to say.
        let (store, manager) = start().await;
        assert_eq!(manager.load_error(), None);
        assert_eq!(manager.get().unwrap().max_entries, 1000);
        store
            .apply_policy(super::StorePolicy {
                admission: true,
                max_entries: 5000,
                ..store.policy().unwrap()
            })
            .unwrap();
        for n in 0..1010 {
            copy(&store, n).unwrap();
        }
        store.shutdown().unwrap();

        let (store, manager) = start().await;
        assert_eq!(held(&store), 1010);
        assert_eq!(manager.get().unwrap().max_entries, 5000);
        let said = manager.load_error().unwrap();
        assert!(said.contains("file is missing"), "{said}");
        assert!(said.contains("stored with the history hold"), "{said}");
        assert!(said.contains("5000 entries"), "{said}");
        // Nor does the first copy remove any.
        assert!(copy(&store, 1010).is_err());
        manager.set_paused(false, false).await.unwrap();
        copy(&store, 1010).unwrap();
        assert_eq!(held(&store), 1011);
        // That request has saved the limits, so there is a file again.
        assert_eq!(manager.load_error(), None);
        assert_eq!(load_settings(Some(&file)).unwrap().max_entries, 5000);

        // From then on the file decides, whatever the history says.
        let limits = super::SettingsUpdate {
            max_entries: Some(1005),
            ..Default::default()
        };
        let updated = manager.update(limits).await.unwrap();
        assert_eq!(updated.settings.max_entries, 1005);
        // Whoever lowers a limit is told what that removed, and what it does not do.
        let message = updated.message.unwrap();
        assert!(message.contains("removed 6 entries. "), "{message}");
        assert!(message.ends_with(clip_api::LEFT_AFTER_DELETING));
        assert_eq!(held(&store), 1005);
        store
            .apply_policy(super::StorePolicy {
                max_entries: 5000,
                ..store.policy().unwrap()
            })
            .unwrap();
        store.shutdown().unwrap();
        let (store, manager) = start().await;
        assert_eq!(store.policy().unwrap().max_entries, 1005);
        assert_eq!(manager.load_error(), None);

        // Neither the file nor the history has them: the defaults, but not before something is
        // recorded, and whoever asks is told what that will remove.
        store.forget_limits().unwrap();
        store.shutdown().unwrap();
        fs::remove_file(&file).unwrap();
        for _ in 0..2 {
            let (store, manager) = start().await;
            assert_eq!(held(&store), 1005);
            assert_eq!(manager.get().unwrap().max_entries, 1000);
            let said = manager.load_error().unwrap();
            assert!(said.contains("file is missing"), "{said}");
            assert!(said.contains("default"), "{said}");
            assert!(said.contains("removes the oldest 5 "), "{said}");
            store.shutdown().unwrap();
        }
        let (store, manager) = start().await;
        manager.set_paused(false, false).await.unwrap();
        assert_eq!(held(&store), 1005);
        copy(&store, 2000).unwrap();
        assert_eq!(held(&store), 1000);

        // With a file, its limits are applied to such a history.
        store.forget_limits().unwrap();
        store.shutdown().unwrap();
        let (store, manager) = start().await;
        assert_eq!(manager.load_error(), None);
        assert!(manager.retention_state().await.unwrap().synchronized);
        assert_eq!(held(&store), 1000);
        store.shutdown().unwrap();
    }

    #[test]
    fn missing_capture_intent_and_missing_file_default_to_paused() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for value in [
            load_settings(None).unwrap(),
            load_settings(Some(&path)).unwrap(),
        ] {
            assert!(value.capture_paused);
            assert_eq!(value.max_entries, 1000);
            assert_eq!(value.max_favorites, 100);
            assert_eq!(value.max_entry_bytes, 16 * 1024 * 1024);
        }
        fs::write(&path, b"{}").unwrap();
        assert!(load_settings(Some(&path)).unwrap().capture_paused);
        fs::write(&path, br#"{"max_entries":2}"#).unwrap();
        assert!(load_settings(Some(&path)).unwrap().capture_paused);
        fs::write(&path, br#"{"capture_paused":false}"#).unwrap();
        assert!(!load_settings(Some(&path)).unwrap().capture_paused);
    }

    #[test]
    fn oversized_and_inconsistent_privacy_preferences_are_rejected() {
        let defaults = ClipboardSettings::default();
        assert!(
            super::apply_update(
                super::SettingsUpdate {
                    max_entry_bytes: Some(64 * 1024 * 1024 + 1),
                    ..Default::default()
                },
                &defaults
            )
            .is_err()
        );
        assert!(
            super::validate_loaded_settings(ClipboardSettings {
                private_mode: true,
                capture_paused: false,
                ..defaults
            })
            .is_err()
        );
    }

    #[test]
    fn malformed_settings_are_reported_instead_of_defaulted() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("settings.json");
        fs::write(&path, b"{broken").unwrap();
        let error = load_settings(Some(&path)).unwrap_err();
        assert!(error.contains("invalid"));
    }

    #[tokio::test]
    async fn corrupt_settings_degrade_to_paused_store_limits_and_save_repairs_them() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("settings.json");
        fs::write(&path, b"{broken").unwrap();
        let (mut manager, services) = manager(Some(path.clone()));
        let error = load_settings(Some(&path)).unwrap_err();
        *manager.state.get_mut().unwrap() = SettingsState {
            value: ClipboardSettings::default(),
            load_error: Some(error),
            missing: false,
            capture_verified: false,
            capture_error: None,
            stopped: None,
        };
        *services.policy.lock().unwrap() = super::StorePolicy {
            max_entries: 5000,
            ..super::store_policy(&ClipboardSettings::default())
        };
        // Startup reports the problem but never prunes to default limits.
        assert!(manager.initialize_retention().await.is_err());
        assert_eq!(services.policy.lock().unwrap().max_entries, 5000);
        manager.reconcile_capture().await.unwrap();
        assert!(services.paused.load(SeqCst));
        // Reads keep working on the fallback, which carries the store's limits.
        assert_eq!(manager.get().unwrap().max_entries, 5000);
        assert!(manager.load_error().is_some());
        manager.retention_state().await.unwrap();
        // An explicit save rewrites the file and clears the degraded state.
        manager.set_paused(false, false).await.unwrap();
        assert!(!services.paused.load(SeqCst));
        assert!(manager.load_error().is_none());
        let saved = load_settings(Some(&path)).unwrap();
        assert_eq!(saved.max_entries, 5000);
        assert!(!saved.capture_paused);
    }
}
