//! What the person has set. How much is kept is a matter of the history and is stored in it;
//! whether anything is recorded is their choice, which has a file of its own.
use std::{
    fs, io,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use clip_api::{
    LEFT_AFTER_DELETING,
    model::{Capture, HistorySettings, UpdatedSettings},
};
pub use clip_api::{model::CaptureState, params::SettingsUpdate};
use shelllist_daemon_core::AtomicFilePolicy;
use tokio::{
    sync::{Mutex as AsyncMutex, watch},
    task::spawn_blocking,
};

mod services;
use crate::{
    backend::{BackendError, BackendErrorKind, BackendResult, operation_error},
    capture::CaptureControl,
    history_store::{HistoryStore, StorePolicy},
};
use services::PolicyControl;

impl From<&StorePolicy> for HistorySettings {
    fn from(policy: &StorePolicy) -> Self {
        Self {
            max_entries: policy.max_entries,
            max_favorites: policy.max_favorites,
            max_entry_bytes: policy.max_entry_bytes,
            max_total_bytes: policy.max_total_bytes,
            collapse_self_echoes: policy.collapse_self_echoes,
        }
    }
}

/// What can be set, from the least to the most.
pub(crate) const MAX_ENTRIES: RangeInclusive<u32> = 1..=100_000;
pub(crate) const MAX_FAVORITES: RangeInclusive<u32> = 1..=10_000;
pub(crate) const MAX_ENTRY_BYTES: RangeInclusive<u64> = 64 * 1024..=64 * 1024 * 1024;

/// Whoever asks has looked at the ranges already.
fn apply_update(update: SettingsUpdate, value: &StorePolicy) -> StorePolicy {
    StorePolicy {
        max_entries: update.max_entries.unwrap_or(value.max_entries),
        max_favorites: update.max_favorites.unwrap_or(value.max_favorites),
        max_entry_bytes: update.max_entry_bytes.unwrap_or(value.max_entry_bytes),
        collapse_self_echoes: update
            .collapse_self_echoes
            .unwrap_or(value.collapse_self_echoes),
        ..*value
    }
}

/// What the person chose, apart from what the recording really does. It is stored as one word
/// in a file, and not with the history: it has to be known too when the history cannot be read,
/// and to outlive one that was wiped, moved aside or restored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Recording {
    On,
    /// Also when nobody has ever chosen.
    #[default]
    Paused,
    /// Paused, and shown as private.
    Private,
}

impl Recording {
    const ALL: [Self; 3] = [Self::On, Self::Paused, Self::Private];

    const fn word(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Paused => "paused",
            Self::Private => "private",
        }
    }
    const fn paused(self) -> bool {
        !matches!(self, Self::On)
    }
    const fn private(self) -> bool {
        matches!(self, Self::Private)
    }
}

pub struct SettingsManager {
    state: StdMutex<SettingsState>,
    path: Option<PathBuf>,
    transaction: AsyncMutex<()>,
    /// Whoever asks is told that the daemon ends. What has its turn already is finished.
    ending: watch::Sender<bool>,
    /// Nobody has their turn any more.
    stopping: AtomicBool,
    policy: Arc<dyn PolicyControl>,
    capture: Arc<dyn CaptureControl>,
    /// The state of the recording as it was told last.
    told: watch::Sender<CaptureState>,
}

/// What the settings refuse for reasons of their own. What the store refuses keeps its kind, so
/// that a caller can tell what may be asked again.
fn failed(message: impl Into<String>) -> BackendError {
    BackendError::new(BackendErrorKind::OperationFailed, message)
}

struct SettingsState {
    recording: Recording,
    /// Why the saved choice was not used. Recording is paused then, until another is saved.
    load_error: Option<String>,
    /// What the history has, as last read or set here. The default while there is none.
    limits: StorePolicy,
    capture_verified: bool,
    capture_error: Option<String>,
    /// Why recording does not run although it is switched on, from the last attempt.
    stopped: Option<String>,
}

impl SettingsState {
    fn capture(&self, capture: &Arc<dyn CaptureControl>) -> CaptureState {
        let paused = self.recording.paused();
        CaptureState {
            desired_paused: paused,
            desired_private_mode: self.recording.private(),
            paused: self.capture_verified.then_some(paused),
            private_mode: self.capture_verified && self.recording.private(),
            verified: self.capture_verified,
            error: self.capture_error.clone(),
            last_dropped: capture.dropped().borrow().clone(),
        }
    }
}

fn stopping() -> BackendError {
    BackendError::stopping("Clipboard service is shutting down")
}

/// What was asked is stored already, so this is no refusal to do it.
fn not_followed(error: BackendError) -> BackendError {
    error.of_kind(BackendErrorKind::NotFollowed)
}

/// What a caller can know of the settings of the history.
pub(crate) struct Limits {
    pub settings: Option<HistorySettings>,
    /// How many entries the next recorded one removes.
    pub excess: u64,
    pub error: Option<String>,
}

/// Dropping an incomplete transition leaves admission closed. Never resume from
/// Drop: cancelled/destructive operations must not replay queued clipboard data.
pub(crate) struct CaptureGuard<'a> {
    manager: &'a SettingsManager,
    _transaction: tokio::sync::MutexGuard<'a, ()>,
}

impl CaptureGuard<'_> {
    pub(crate) async fn resume(self) -> BackendResult<()> {
        self.manager.apply_capture(self.manager.recording()?).await
    }
}

const SETTINGS_SAVED: &str = "Clipboard settings were saved";
const CAPTURE_SAVED: &str = "Capture preference was saved";

impl SettingsManager {
    fn new(
        path: Option<PathBuf>,
        policy: Arc<dyn PolicyControl>,
        capture: Arc<dyn CaptureControl>,
    ) -> Self {
        let (recording, load_error) = match load_recording(path.as_deref()) {
            Ok(recording) => (recording, None),
            Err(error) => {
                tracing::warn!(%error, "Recording is paused until it is switched on again");
                (Recording::Paused, Some(error))
            }
        };
        let state = SettingsState {
            recording,
            load_error,
            limits: StorePolicy::default(),
            capture_verified: false,
            capture_error: Some("Capture state has not been verified".into()),
            stopped: None,
        };
        let told = watch::Sender::new(state.capture(&capture));
        Self {
            state: StdMutex::new(state),
            path,
            transaction: AsyncMutex::new(()),
            ending: watch::Sender::new(false),
            stopping: AtomicBool::new(false),
            policy,
            capture,
            told,
        }
    }

    /// API-only instances have no persistence path or implicit desktop intent.
    pub(crate) fn isolated() -> Self {
        Self::with_capture(None, Arc::new(crate::capture::Unavailable))
    }

    /// Limits that hold for a history of somebody else, and only as long as this runs.
    pub(crate) fn with_capture(path: Option<PathBuf>, capture: Arc<dyn CaptureControl>) -> Self {
        Self::new(path, Arc::new(services::InMemory::default()), capture)
    }

    pub(crate) fn with_store(
        path: Option<PathBuf>,
        capture: Arc<dyn CaptureControl>,
        store: HistoryStore,
    ) -> Self {
        Self::new(path, Arc::new(store), capture)
    }

    /// For a daemon whose history is damaged. Nothing can be recorded, and `reason` says why.
    pub(crate) fn without_history(path: Option<PathBuf>, reason: BackendError) -> Self {
        Self::new(
            path,
            Arc::new(services::Unavailable(reason)),
            Arc::new(crate::capture::Unavailable),
        )
    }

    fn recording(&self) -> BackendResult<Recording> {
        Ok(self.validated_state()?.recording)
    }

    fn goes_on(&self) -> BackendResult<()> {
        match *self.ending.borrow() {
            true => Err(stopping()),
            false => Ok(()),
        }
    }

    /// One after the other. Whoever still waits when the daemon ends has changed nothing, and
    /// is told so at once.
    async fn turn(&self) -> BackendResult<tokio::sync::MutexGuard<'_, ()>> {
        let mut ending = self.ending.subscribe();
        tokio::select! {
            biased;
            _ = ending.wait_for(|it| *it) => Err(stopping()),
            turn = self.transaction.lock() => Ok(turn),
        }
    }

    /// The largest entry that is taken.
    pub(crate) fn max_entry_bytes(&self) -> BackendResult<u64> {
        self.goes_on()?;
        Ok(self.validated_state()?.limits.max_entry_bytes)
    }

    pub(crate) fn collapse_self_echoes(&self) -> BackendResult<bool> {
        self.goes_on()?;
        Ok(self.validated_state()?.limits.collapse_self_echoes)
    }

    fn lock_state(&self, error: &str) -> BackendResult<MutexGuard<'_, SettingsState>> {
        self.state.lock().map_err(|_| failed(error))
    }

    fn validated_state(&self) -> BackendResult<MutexGuard<'_, SettingsState>> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(stopping());
        }
        self.lock_state("Clipboard settings are unavailable")
    }

    /// Why the saved choice was not used, if it was not.
    pub(crate) fn load_error(&self) -> Option<String> {
        self.state.lock().ok()?.load_error.clone()
    }

    pub async fn update(&self, update: SettingsUpdate) -> BackendResult<UpdatedSettings> {
        let _transaction = self.turn().await?;
        let recording = self.recording()?;
        // Without a history there is nothing they could be set for.
        let before = self.policy.policy().await?;
        let after = apply_update(update, &before);
        let mut removed = 0;
        if after != before {
            // Nothing is recorded while entries may be removed.
            let limited = !after.same_limits(&before);
            if limited {
                self.quiesce_or_resume().await?;
            }
            let admission = before.admission && !limited;
            let after = StorePolicy { admission, ..after };
            removed = match self.policy.apply(after.clone()).await {
                Ok(removed) => removed,
                // Nothing has changed, so recording goes on as before.
                Err(error) => return Err(self.resume_after(error).await),
            };
            self.validated_state()?.limits = after;
        }
        // Also without a change: recording may have failed to start before.
        self.apply_capture(recording)
            .await
            .map_err(|error| not_followed(error.after(SETTINGS_SAVED)))?;
        let entries = if removed == 1 { "entry" } else { "entries" };
        Ok(UpdatedSettings {
            settings: HistorySettings::from(&self.validated_state()?.limits),
            message: (removed > 0).then(|| {
                format!("The new limits removed {removed} {entries}. {LEFT_AFTER_DELETING}")
            }),
        })
    }

    /// Read what the history has. Recording is not touched: it opens the store when it starts.
    pub(crate) async fn initialize(&self) -> BackendResult<()> {
        let _transaction = self.turn().await?;
        let limits = self.policy.policy().await?;
        let excess = limits.excess(self.policy.held().await?);
        if excess > 0 {
            tracing::warn!(
                excess,
                "The clipboard history holds more than its limits allow; the next recorded entry removes the oldest"
            );
        }
        self.validated_state()?.limits = limits;
        Ok(())
    }

    pub(crate) async fn limits(&self) -> BackendResult<Limits> {
        self.goes_on()?;
        self.recording()?;
        let read = async {
            let limits = self.policy.policy().await?;
            let held = self.policy.held().await?;
            Ok::<_, BackendError>((HistorySettings::from(&limits), limits.excess(held)))
        };
        Ok(match read.await {
            Ok((settings, excess)) => Limits {
                settings: Some(settings),
                excess,
                error: None,
            },
            Err(error) => Limits {
                settings: None,
                excess: 0,
                error: Some(error.to_string()),
            },
        })
    }

    async fn quiesce_locked(&self) -> BackendResult<()> {
        let _ = self.record_capture(Err(failed("Capture is quiesced for a policy transition")));
        self.capture.set_paused(true, 0).await.map_err(failed)?;
        self.close_admission().await
    }

    /// What asked for the pause does not happen if this fails, so recording goes on.
    async fn quiesce_or_resume(&self) -> BackendResult<()> {
        match self.quiesce_locked().await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.resume_after(error).await),
        }
    }

    /// If recording cannot go on, the error says so, and the capture state why.
    async fn resume_after(&self, error: BackendError) -> BackendError {
        let resumed = match self.recording() {
            Ok(recording) => self.apply_capture(recording).await,
            Err(error) => Err(error),
        };
        match resumed {
            Ok(()) => error,
            Err(stopped) => error.and(&format!(". Capture remains stopped: {stopped}")),
        }
    }

    async fn close_admission(&self) -> BackendResult<()> {
        self.policy.close().await
    }

    pub(crate) async fn quiesce(&self) -> BackendResult<CaptureGuard<'_>> {
        let transaction = self.turn().await?;
        self.quiesce_or_resume().await?;
        Ok(CaptureGuard {
            manager: self,
            _transaction: transaction,
        })
    }

    async fn save(&self, recording: Recording) -> BackendResult<()> {
        let path = self.path.clone();
        spawn_blocking(move || persist(path.as_deref(), recording))
            .await
            .map_err(operation_error)??;
        let mut state = self
            .lock_state("Clipboard settings are unavailable")
            .map_err(|error| error.after(CAPTURE_SAVED))?;
        if state.recording != recording {
            state.capture_verified = false;
        }
        state.recording = recording;
        state.load_error = None;
        Ok(())
    }

    pub async fn set_paused(&self, paused: bool, private: bool) -> BackendResult<Capture> {
        let _transaction = self.turn().await.inspect_err(|_| {
            // The choice is not saved any more, but what the person wants kept out stays out.
            if paused {
                self.capture.cut();
            }
        })?;
        self.recording()?;
        let recording = match (paused, private) {
            (false, _) => Recording::On,
            (true, false) => Recording::Paused,
            (true, true) => Recording::Private,
        };
        if !paused {
            // Nothing can be recorded without a history. A pause is saved all the same.
            self.policy.usable().await?;
        }
        if let Err(error) = self.save(recording).await {
            // Stop locally even if intent cannot be persisted. Never claim
            // that this pause survives restart or matches saved settings.
            if paused {
                let _ = self.capture.set_paused(true, 0).await;
                let _ = self.close_admission().await;
                let _ = self.record_capture(Err(error.clone()));
            }
            self.tell();
            return Err(error.of_kind(BackendErrorKind::NotStored));
        }
        // Idempotent control is intentional: a prior failure or external restart
        // must never turn a repeated request into a false success.
        self.apply_capture(recording).await.map_err(not_followed)?;
        Ok(Capture {
            paused: recording.paused(),
            private_mode: recording.private(),
        })
    }

    pub fn capture_state(&self) -> BackendResult<CaptureState> {
        Ok(self
            .lock_state("Capture state is unavailable")?
            .capture(&self.capture))
    }

    pub(crate) fn watch_capture(&self) -> watch::Receiver<CaptureState> {
        self.told.subscribe()
    }

    /// Tell whoever watches how it is now, unless they know.
    fn tell(&self) {
        self.told.send_if_modified(|told| {
            let now = self.capture_state().unwrap_or_else(|_| told.clone());
            let other = *told != now;
            *told = now;
            other
        });
    }

    /// Runs as long as the daemon: a capture that was not stored is part of the state, and
    /// nobody asked for it.
    pub(crate) async fn observe_drops(&self) {
        let mut dropped = self.capture.dropped();
        // What was lost before this, since recording began.
        self.tell();
        while dropped.changed().await.is_ok() {
            self.tell();
        }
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

    async fn apply_capture(&self, recording: Recording) -> BackendResult<()> {
        let _ = self.record_capture(Err(failed("Capture transition is not yet verified")));
        let paused = recording.paused();
        let result = async {
            if !paused && let Err(reason) = self.policy.usable().await {
                let _ = self.quiesce_locked().await;
                return Err(reason);
            }
            let limit = self.validated_state()?.limits.max_entry_bytes;
            let switched = self.capture.set_paused(paused, limit).await;
            switched.map_err(failed)?;
            if paused {
                self.close_admission().await?;
            }
            self.verify_capture(paused).await
        }
        .await;
        self.lock_state("Capture state is unavailable")?.stopped =
            result.as_ref().err().map(ToString::to_string);
        let result = self.record_capture(result);
        self.tell();
        result
    }

    /// What is being copied has until `last`.
    pub(crate) async fn stop_capture(&self, last: Instant) -> BackendResult<()> {
        self.ending.send_replace(true);
        // Serialize with policy/wipe/resume transitions and prevent a request
        // already accepted by a transport from reopening capture at shutdown.
        let _transaction = self.transaction.lock().await;
        self.stopping.store(true, Ordering::Release);
        let _ = self.record_capture(Err(failed("Capture ends with the daemon")));
        let stopped = self.capture.shutdown(last).await.map_err(failed);
        let closed = self.close_admission().await;
        let stopped = stopped.and(closed);
        self.tell();
        stopped
    }

    pub async fn reconcile_capture(&self) -> BackendResult<()> {
        let _transaction = self.turn().await?;
        self.apply_capture(self.recording()?).await
    }

    pub async fn refresh_capture(&self) -> BackendResult<()> {
        let _transaction = self.turn().await?;
        let verified = self.verify_capture(self.recording()?.paused()).await;
        let stopped = self
            .lock_state("Capture state is unavailable")?
            .stopped
            .clone();
        let verified = self.record_capture(verified.map_err(|error| match stopped {
            Some(why) => failed(format!("{why}. Pause and resume recording to try again")),
            None => error,
        }));
        self.tell();
        verified
    }
}

fn load_recording(path: Option<&Path>) -> Result<Recording, String> {
    let Some(path) = path else {
        return Ok(Recording::default());
    };
    let stored = match fs::read(path) {
        Ok(stored) => stored,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Recording::default()),
        Err(error) => {
            return Err(format!(
                "The file that says whether to record could not be read: {error}"
            ));
        }
    };
    let is = |choice: &Recording| stored.trim_ascii() == choice.word().as_bytes();
    let known = Recording::ALL.into_iter().find(is);
    known.ok_or_else(|| {
        "The file that says whether to record has none of the words on, paused and private".into()
    })
}

fn persist(path: Option<&Path>, recording: Recording) -> BackendResult<()> {
    let Some(path) = path else {
        return Ok(());
    };
    let line = format!("{}\n", recording.word());
    shelllist_daemon_core::write_bytes_atomic(path, line.as_bytes(), AtomicFilePolicy::PRIVATE)
        .map_err(|error| failed(format!("Whether to record could not be saved: {error}")))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::{Arc, atomic::Ordering::SeqCst},
        time::Instant,
    };

    use tempfile::tempdir;

    use super::{Recording, SettingsManager, SettingsUpdate, StorePolicy, load_recording};

    fn manager(path: Option<std::path::PathBuf>) -> (SettingsManager, Arc<MockServices>) {
        let services = Arc::new(MockServices::default());
        let manager = SettingsManager::new(path, services.clone(), services.clone());
        manager.state.lock().unwrap().recording = Recording::On;
        (manager, services)
    }

    /// Only the number of entries.
    fn entries(max_entries: u32) -> SettingsUpdate {
        SettingsUpdate {
            max_entries: Some(max_entries),
            ..Default::default()
        }
    }

    #[derive(Default)]
    struct MockServices {
        attempts: std::sync::atomic::AtomicUsize,
        fail: std::sync::atomic::AtomicBool,
        fail_resume: std::sync::atomic::AtomicBool,
        paused: std::sync::atomic::AtomicBool,
        policy: std::sync::Mutex<StorePolicy>,
        fail_policy: std::sync::atomic::AtomicBool,
        dropped: tokio::sync::watch::Sender<Option<String>>,
    }

    #[async_trait::async_trait]
    impl super::PolicyControl for MockServices {
        async fn policy(&self) -> crate::backend::BackendResult<StorePolicy> {
            Ok(self.policy.lock().unwrap().clone())
        }
        async fn held(&self) -> crate::backend::BackendResult<(u64, u64)> {
            Ok((0, 0))
        }
        async fn apply(&self, policy: StorePolicy) -> crate::backend::BackendResult<u64> {
            if self.fail_policy.load(SeqCst) {
                return Err(super::failed("injected policy failure"));
            }
            *self.policy.lock().unwrap() = policy;
            Ok(0)
        }
    }

    #[async_trait::async_trait]
    impl crate::capture::CaptureControl for MockServices {
        fn dropped(&self) -> tokio::sync::watch::Receiver<Option<String>> {
            self.dropped.subscribe()
        }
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

    /// The daemon records before anybody looks for what is lost.
    #[tokio::test]
    async fn a_copy_that_was_lost_before_anybody_looked_is_told() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        let mut told = manager.watch_capture();
        services.dropped.send_replace(Some("made up".into()));
        let looking = manager.observe_drops();
        let heard = async {
            told.changed().await.unwrap();
            told.borrow().last_dropped.clone()
        };
        let heard = async { tokio::time::timeout(std::time::Duration::from_secs(2), heard).await };
        let heard = tokio::select! {
            heard = heard => heard,
            () = looking => unreachable!("it looks as long as the daemon runs"),
        };
        assert_eq!(heard.expect("nothing was told"), Some("made up".into()));
    }

    #[tokio::test]
    async fn failed_pause_retries_and_never_asserts_unverified_privacy() {
        let (manager, services) = manager(None);
        services.fail.store(true, SeqCst);
        assert!(manager.set_paused(true, true).await.is_err());
        let state = || manager.capture_state().unwrap();
        assert!(!state().private_mode);
        assert!(state().desired_private_mode);
        assert!(manager.recording().unwrap().paused());
        assert_eq!(state().paused, None);
        services.fail.store(false, SeqCst);
        assert!(manager.set_paused(true, true).await.unwrap().private_mode);
        assert_eq!(services.attempts.load(SeqCst), 2);
        // Detect an external capture restart instead of retaining a privacy claim.
        services.paused.store(false, SeqCst);
        assert!(manager.refresh_capture().await.is_err());
        assert!(!state().private_mode);
        manager.reconcile_capture().await.unwrap();
        assert!(state().private_mode);
        manager.set_paused(false, false).await.unwrap();
        assert!(!manager.recording().unwrap().paused());
    }

    /// What refuses the first step of a wipe or of new limits may come after the pause.
    #[tokio::test]
    async fn recording_runs_again_when_nothing_came_of_what_it_was_stopped_for() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        services.fail_policy.store(true, SeqCst);
        let refused = manager.quiesce().await.err().unwrap();
        assert!(refused.to_string().contains("injected"), "{refused}");
        manager.update(entries(7)).await.unwrap_err();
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
        manager.state.lock().unwrap().recording = Recording::Paused;
        manager.policy = Arc::new(store.clone());
        manager.initialize().await.unwrap();
        manager
            .update(SettingsUpdate {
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
        store.shutdown().unwrap();
    }

    #[tokio::test]
    async fn shutdown_fences_capture_and_rejects_late_resume() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        assert!(!services.paused.load(SeqCst));
        manager.stop_capture(Instant::now()).await.unwrap();
        assert!(services.paused.load(SeqCst));
        assert!(!services.policy.lock().unwrap().admission);
        assert!(manager.set_paused(false, false).await.is_err());
        assert!(manager.reconcile_capture().await.is_err());
        assert!(services.paused.load(SeqCst));
    }

    /// Whoever waits for their turn has changed nothing yet, so nobody has to find out how it
    /// ended, however long the one before them takes.
    #[tokio::test]
    async fn whoever_waits_for_the_settings_is_told_at_once_that_the_daemon_ends() {
        let (manager, services) = manager(None);
        manager.reconcile_capture().await.unwrap();
        let hangs = manager.transaction.lock().await;
        let stopping = |ended: Result<(), crate::backend::BackendError>| {
            let error = ended.unwrap_err();
            assert_eq!(
                error.kind,
                crate::backend::BackendErrorKind::Stopping,
                "{error}"
            );
        };
        let waiting = async {
            let (paused, updated, wiped, looked) = tokio::join!(
                manager.set_paused(true, false),
                manager.update(entries(5)),
                manager.quiesce(),
                manager.refresh_capture(),
            );
            stopping(paused.map(drop));
            stopping(updated.map(drop));
            stopping(wiped.map(drop));
            stopping(looked);
            // And whoever comes now.
            stopping(manager.set_paused(true, false).await.map(drop));
            stopping(manager.limits().await.map(drop));
            stopping(manager.max_entry_bytes().map(drop));
            stopping(manager.collapse_self_echoes().map(drop));
        };
        let told = tokio::time::timeout(std::time::Duration::from_secs(1), waiting);
        tokio::select! {
            biased;
            told = told => told.expect("they wait for the one who hangs"),
            _ = manager.stop_capture(Instant::now()) => panic!("it has not waited for its turn"),
        }
        assert!(!services.paused.load(SeqCst));
        drop(hangs);
        manager.stop_capture(Instant::now()).await.unwrap();
        assert!(services.paused.load(SeqCst));
    }

    #[tokio::test]
    async fn startup_policy_is_closed_without_consuming_capture_bootstrap() {
        let (manager, services) = manager(None);
        manager.initialize().await.unwrap();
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
            .update(SettingsUpdate {
                max_entries: Some(42),
                max_entry_bytes: Some(64 * 1024 * 1024),
                ..Default::default()
            })
            .await
            .unwrap();
        let policy = services.policy.lock().unwrap().clone();
        assert_eq!(policy.max_entries, 42);
        assert_eq!(policy.max_entry_bytes, 64 * 1024 * 1024);
        assert_eq!(
            policy.max_total_bytes,
            StorePolicy::default().max_total_bytes
        );
        services.fail_policy.store(true, SeqCst);
        assert!(manager.update(entries(43)).await.is_err());
        assert!(!services.paused.load(SeqCst));
        assert!(services.policy.lock().unwrap().admission);
        assert!(manager.capture_state().unwrap().verified);
        let shown = manager.limits().await.unwrap().settings.unwrap();
        assert_eq!(shown.max_entries, 42);
        services.fail_policy.store(false, SeqCst);
        manager.update(entries(43)).await.unwrap();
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

    /// A start of the settings on a real history, as a daemon does it.
    async fn start(folder: &std::path::Path) -> (super::HistoryStore, SettingsManager) {
        let store = super::HistoryStore::open(&folder.join("history.db")).unwrap();
        let capture = Arc::new(Opens(store.clone(), true.into()));
        let file = folder.join("recording");
        let manager = SettingsManager::with_store(Some(file), capture, store.clone());
        manager.initialize().await.unwrap();
        manager.reconcile_capture().await.unwrap();
        (store, manager)
    }
    fn copy(store: &super::HistoryStore, n: u32) -> crate::backend::BackendResult<()> {
        let text = format!("made-up {n}");
        store.insert("text/plain", text.as_bytes()).map(drop)
    }

    /// The limits are part of the history: whatever becomes of the file that says whether to
    /// record, what the history holds is kept under the limits that it has itself.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_limits_are_stored_with_the_history_and_nowhere_else() {
        let directory = tempdir().unwrap();
        let held = |store: &super::HistoryStore| store.held().unwrap().0;
        let shown = async |manager: &SettingsManager| manager.limits().await.unwrap();

        // A new installation records nothing until somebody wants it.
        let (store, manager) = start(directory.path()).await;
        assert!(manager.capture_state().unwrap().desired_paused);
        assert!(copy(&store, 0).is_err());
        let settings = shown(&manager).await.settings.unwrap();
        assert_eq!(settings.max_entries, 1000);
        assert!(settings.collapse_self_echoes);
        manager.set_paused(false, false).await.unwrap();
        let five_thousand = SettingsUpdate {
            collapse_self_echoes: Some(false),
            ..entries(5000)
        };
        let updated = manager.update(five_thousand).await.unwrap();
        assert_eq!(updated.settings.max_entries, 5000);
        for n in 0..1010 {
            copy(&store, n).unwrap();
        }
        store.shutdown().unwrap();
        fs::remove_file(directory.path().join("recording")).unwrap();

        let (store, manager) = start(directory.path()).await;
        assert!(manager.capture_state().unwrap().desired_paused);
        assert_eq!(shown(&manager).await.settings.unwrap(), updated.settings);
        assert!(!manager.collapse_self_echoes().unwrap());
        // Setting what holds already changes nothing and needs no pause.
        manager.set_paused(false, false).await.unwrap();
        manager.update(entries(5000)).await.unwrap();
        copy(&store, 1010).unwrap();
        assert_eq!(held(&store), 1011);

        // Whoever lowers a limit is told what that removed, and what it does not do.
        let updated = manager.update(entries(1005)).await.unwrap();
        assert_eq!(updated.settings.max_entries, 1005);
        let message = updated.message.unwrap();
        assert!(message.contains("removed 6 entries. "), "{message}");
        assert!(message.ends_with(clip_api::LEFT_AFTER_DELETING));
        assert_eq!(held(&store), 1005);

        // A history that has lost them gets the default ones, but not before something is
        // recorded, and whoever asks is told how much that will remove.
        store.forget_limits().unwrap();
        store.shutdown().unwrap();
        for _ in 0..2 {
            let (store, manager) = start(directory.path()).await;
            assert_eq!(held(&store), 1005);
            let limits = shown(&manager).await;
            assert_eq!(limits.settings.unwrap().max_entries, 1000);
            assert_eq!(limits.excess, 5);
            // This is no limit, so it removes nothing either.
            let echoes = SettingsUpdate {
                collapse_self_echoes: Some(false),
                ..Default::default()
            };
            manager.update(echoes).await.unwrap();
            assert_eq!(held(&store), 1005);
            store.shutdown().unwrap();
        }
        let (store, manager) = start(directory.path()).await;
        copy(&store, 2000).unwrap();
        assert_eq!(held(&store), 1000);
        assert_eq!(shown(&manager).await.excess, 0);
        store.shutdown().unwrap();
    }

    /// The store takes more than a request may ask for. That must not keep anyone from
    /// recording, pausing, or setting other limits.
    #[tokio::test(flavor = "multi_thread")]
    async fn limits_that_no_request_may_set_are_shown_and_can_be_changed() {
        let directory = tempdir().unwrap();
        let (store, _) = start(directory.path()).await;
        let none = StorePolicy {
            max_entries: 0,
            max_favorites: 0,
            max_entry_bytes: 1,
            ..StorePolicy::default()
        };
        store.apply_policy(none).unwrap();
        store.shutdown().unwrap();
        let (store, manager) = start(directory.path()).await;
        let limits = manager.limits().await.unwrap();
        assert_eq!(limits.error, None);
        assert_eq!(limits.settings.unwrap().max_entries, 0);
        manager.set_paused(false, false).await.unwrap();
        manager.set_paused(true, false).await.unwrap();
        manager.set_paused(false, false).await.unwrap();
        manager.quiesce().await.unwrap().resume().await.unwrap();
        assert!(copy(&store, 1).is_err());
        let wanted = SettingsUpdate {
            max_entry_bytes: Some(65536),
            ..entries(7)
        };
        let updated = manager.update(wanted).await.unwrap().settings;
        assert_eq!((updated.max_entries, updated.max_favorites), (7, 0));
        copy(&store, 1).unwrap();
        store.shutdown().unwrap();
    }

    #[test]
    fn nobody_has_chosen_to_record_if_nothing_says_so() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("recording");
        assert_eq!(load_recording(None), Ok(Recording::Paused));
        assert_eq!(load_recording(Some(&path)), Ok(Recording::Paused));
        for chosen in [Recording::On, Recording::Paused, Recording::Private] {
            super::persist(Some(&path), chosen).unwrap();
            assert_eq!(load_recording(Some(&path)), Ok(chosen));
        }
        assert_eq!(fs::read(&path).unwrap(), b"private\n");
        for broken in ["", "ON", "on on", "offline"] {
            fs::write(&path, broken).unwrap();
            load_recording(Some(&path)).unwrap_err();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_cannot_be_read_pauses_until_a_choice_is_saved() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("recording");
        fs::write(&path, b"perhaps").unwrap();
        let (store, manager) = start(directory.path()).await;
        assert!(manager.load_error().is_some());
        assert_eq!(manager.capture_state().unwrap().paused, Some(true));
        // Other settings do not repair it.
        manager.update(entries(7)).await.unwrap();
        assert!(manager.load_error().is_some());
        assert!(copy(&store, 1).is_err());
        manager.set_paused(false, false).await.unwrap();
        assert_eq!(manager.load_error(), None);
        assert_eq!(load_recording(Some(&path)), Ok(Recording::On));
        copy(&store, 1).unwrap();
        store.shutdown().unwrap();
    }
}
