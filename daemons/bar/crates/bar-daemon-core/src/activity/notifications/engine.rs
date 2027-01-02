use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use bar_api::notifications::{
    active::NotHandled,
    history::NotDeleted,
    settings::{NotSet, Pause},
};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;
use tokio::sync::{Mutex, Notify, Semaphore, broadcast};

use crate::{
    activity::refusal::{Cause, check},
    state::StateStore,
    time::unix_ms,
};

use super::{
    history::{self, HistoryPage, HistoryQuery},
    model::{
        ActiveNotification, HistoryNotification, IncomingNotification, NotificationActiveState,
        NotificationSignal, NotificationState, close_reason, expire_flag,
    },
    persistence::{NotificationPersistence, PendingWrites},
    policy::NotificationPolicy,
    rules::*,
};

const CENTER_READ_TIMEOUT: Duration = Duration::from_secs(3);
/// The last moment of the year 9999. The store has no room for every `u64`.
const LAST_UNIX_MS: u64 = 253_402_300_799_999;

fn check_until(until: Option<u64>, least: u64) -> Result<()> {
    let right = until.is_none_or(|until| (least..=LAST_UNIX_MS).contains(&until));
    let (least, most) = (least as i64, LAST_UNIX_MS as i64);
    let field = field_name!("until_unix_ms");
    check(
        right,
        field,
        Rule::Range { least, most },
        "it cannot end then",
    )
}

/// A text that is not empty, and not longer than `most` bytes.
fn check_text(text: &str, field: FieldName, most: u32) -> Result<()> {
    check(!text.is_empty(), field.clone(), Rule::Empty, "it is empty")?;
    let rule = Rule::Length { least: 1, most };
    check(text.len() <= most as usize, field, rule, "it is too long")
}

fn gone() -> anyhow::Error {
    say(
        NotHandled::NotFound,
        "the notification is not there any more",
    )
}

struct EngineData {
    active: BTreeMap<u32, ActiveNotification>,
    // Internal routes have exactly the same lifetime as their active notification.
    update_targets: BTreeMap<u32, Option<String>>,
    dnd: bool,
    dnd_until_unix_ms: Option<u64>,
    history_revision: u64,
    app_policies: BTreeMap<String, super::policy::AppPolicy>,
    delete_tickets: BTreeMap<String, (u64, Vec<history::Position>)>,
    decks: super::decks::Decks,
    settings: super::settings::Settings,
    next_prune_ms: u64,
    retention_error: Option<String>,
    sharing: super::sharing::Sharing,
}

fn no_action() -> anyhow::Error {
    say(NotHandled::NoAction, "the notification has no such action")
}

fn has_action(notification: &ActiveNotification, key: &str) -> Result<()> {
    let has = notification.actions.iter().any(|action| action.key == key);
    has.then_some(()).ok_or_else(no_action)
}

#[derive(Default)]
struct ExpiryBatch {
    expired_ids: Vec<u32>,
    changed: Vec<ActiveNotification>,
    dnd_expired: bool,
}

impl EngineData {
    fn remove(&mut self, id: u32) -> Option<ActiveNotification> {
        self.update_targets.remove(&id);
        self.active.remove(&id)
    }

    fn upsert(
        &mut self,
        id: u32,
        incoming: IncomingNotification,
        source_monitor: String,
        now: u64,
        maximum_active: usize,
    ) -> (ActiveNotification, Option<u32>) {
        let mut evicted = None;
        let mut stored = if let Some(mut existing) = self.remove(id) {
            existing.replace_from(incoming, now);
            existing
        } else {
            if self.active.len() >= maximum_active
                && let Some(oldest) = self
                    .active
                    .values()
                    .min_by_key(|item| (item.created_unix_ms, item.id))
                    .map(|item| item.id)
            {
                self.remove(oldest);
                evicted = Some(oldest);
            }
            ActiveNotification::from_incoming(id, incoming, now)
        };
        if stored.source_monitor.is_empty() {
            stored.source_monitor = source_monitor;
        }
        let key = stored.app_key();
        if self
            .app_policies
            .get(&key)
            .is_some_and(|policy| policy.silenced(now))
        {
            stored.toast_visible = false;
        }
        if self.sharing.suppressed(now) {
            stored.toast_visible = false;
        }
        self.active.insert(id, stored.clone());
        self.history_revision = self.history_revision.wrapping_add(1);
        (stored, evicted)
    }

    fn expire(&mut self, now: u64) -> ExpiryBatch {
        let mut batch = ExpiryBatch::default();
        self.decks.expire(now, &mut self.active);
        self.sharing.expire(now);
        for policy in self.app_policies.values_mut() {
            if policy.silent && policy.expire(now) {
                self.history_revision = self.history_revision.wrapping_add(1);
            }
        }
        for notification in self.active.values_mut() {
            // Reading pauses popup lifetime only; sender protocol expiry remains authoritative.
            let held = self.decks.reading(&notification.source_monitor);
            let deadline = held
                .then(|| notification.toast_expires_unix_ms.take())
                .flatten();
            let (woke, expired) = notification.advance(now);
            if held {
                notification.toast_expires_unix_ms = deadline;
            }
            if expired {
                batch.expired_ids.push(notification.id);
            }
            if woke {
                batch.changed.push(notification.clone());
            }
        }
        batch.dnd_expired =
            self.dnd && expire_flag(&mut self.dnd, &mut self.dnd_until_unix_ms, now);
        // Popup-only changes do not invalidate persisted history.
        if !batch.changed.is_empty() {
            self.history_revision = self.history_revision.wrapping_add(1);
        }
        batch
    }
}

pub(crate) struct NotificationEngine {
    // Covers each mutation, persistence enqueue, signal, and state publication.
    // Keep this separate from data so internal reads never recursively lock it.
    mutations: Mutex<()>,
    data: Mutex<EngineData>,
    next_id: AtomicU32,
    ingress: Semaphore,
    expiry_wakeup: Notify,
    signals: broadcast::Sender<NotificationSignal>,
    state: StateStore,
    policy: NotificationPolicy,
    persistence: Option<NotificationPersistence>,
    /// Why history storage could not be opened; shown until the next start.
    history_unavailable: Option<String>,
    history_epoch: String,
    history_readers: Semaphore,
    context_effects: Mutex<()>,
}

impl NotificationEngine {
    #[cfg(test)]
    pub(crate) async fn new(state: StateStore) -> Arc<Self> {
        Self::build(state, None, None, 0, false, None)
            .await
            .unwrap()
    }

    #[cfg(test)]
    pub(crate) async fn catalog_fixture(
        records: Vec<ActiveNotification>,
        epoch: String,
        revision: u64,
    ) -> Arc<Self> {
        let mut engine = Self::new(StateStore::default()).await;
        let owned = Arc::get_mut(&mut engine).unwrap();
        owned.history_epoch = epoch;
        owned.next_id.store(
            records.iter().map(|n| n.id).max().unwrap_or(0),
            Ordering::Relaxed,
        );
        let data = owned.data.get_mut();
        data.history_revision = revision;
        data.active = records.into_iter().map(|n| (n.id, n)).collect();
        engine.publish_summary().await;
        engine
    }

    /// What `hyprland::monitor_routes` would find.
    #[cfg(test)]
    pub(crate) async fn know_workspaces(&self, workspaces: crate::model::WorkspaceState) {
        self.state.update_workspaces(workspaces).await;
    }

    /// Keep the directory guard alive for the entire persistence/restart test.
    #[cfg(test)]
    pub(crate) async fn persistent_fixture() -> (tempfile::TempDir, PathBuf, Arc<Self>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let engine = Self::persistent(StateStore::default(), path.clone())
            .await
            .unwrap();
        (dir, path, engine)
    }

    pub(crate) async fn persistent(state: StateStore, path: PathBuf) -> Result<Arc<Self>> {
        let (persistence, last_id, dnd, dnd_until_unix_ms) =
            NotificationPersistence::open(&path).await?;
        Self::build(
            state,
            Some(persistence),
            None,
            last_id,
            dnd,
            dnd_until_unix_ms,
        )
        .await
    }

    /// Open persistent history, or keep notifications working without it. A
    /// store that cannot be opened (unsupported schema, foreign or damaged
    /// file, held lock) is left untouched for the next start; it must not take
    /// down every toast with it.
    pub(crate) async fn open(state: StateStore, path: PathBuf) -> Result<Arc<Self>> {
        match Self::persistent(state.clone(), path.clone()).await {
            Ok(engine) => Ok(engine),
            Err(error) => {
                tracing::error!(
                    path = %path.display(),
                    error = %format_args!("{error:#}"),
                    "notification history unavailable; continuing without it"
                );
                let reason =
                    format!("Notification history is unavailable until the next start: {error:#}");
                Self::build(state, None, Some(reason), 0, false, None).await
            }
        }
    }

    pub(crate) async fn shutdown(&self) -> Result<()> {
        // Finish any mutation that has reserved a queue slot before closing admission.
        let _mutation = self.mutations.lock().await;
        if let Some(persistence) = &self.persistence {
            persistence.shutdown().await?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn fail_next_save(&self) {
        self.persistence
            .as_ref()
            .unwrap()
            .inject_fault(super::database::Fault::Save)
            .await;
    }

    async fn build(
        state: StateStore,
        persistence: Option<NotificationPersistence>,
        history_unavailable: Option<String>,
        last_id: u32,
        mut dnd: bool,
        mut dnd_until_unix_ms: Option<u64>,
    ) -> Result<Arc<Self>> {
        super::identity::refresh()
            .await
            .context("load notification application icons")?;
        let dnd_expired = expire_flag(&mut dnd, &mut dnd_until_unix_ms, unix_ms());
        let (signals, _) = broadcast::channel(256);
        let mut app_policies = if let Some(store) = &persistence {
            store.policies().await?
        } else {
            BTreeMap::new()
        };
        for policy in app_policies.values_mut() {
            policy.expire(unix_ms());
        }
        let settings = if let Some(store) = &persistence {
            store.settings().await?
        } else {
            Default::default()
        };
        let engine = Arc::new(Self {
            mutations: Mutex::new(()),
            data: Mutex::new(EngineData {
                active: BTreeMap::new(),
                update_targets: BTreeMap::new(),
                dnd,
                dnd_until_unix_ms,
                history_revision: 0,
                app_policies,
                delete_tickets: BTreeMap::new(),
                decks: super::decks::Decks::default(),
                settings,
                next_prune_ms: unix_ms().saturating_add(60_000),
                retention_error: None,
                sharing: Default::default(),
            }),
            next_id: AtomicU32::new(last_id),
            ingress: Semaphore::new(256),
            expiry_wakeup: Notify::new(),
            signals,
            state,
            policy: NotificationPolicy::default(),
            persistence,
            history_unavailable,
            history_epoch: history::new_epoch()?,
            history_readers: Semaphore::new(2),
            context_effects: Mutex::new(()),
        });
        if dnd_expired && let Some(persistence) = &engine.persistence {
            persistence.reserve().await?.set_dnd(false, None);
        }
        engine.publish_summary().await;
        Ok(engine)
    }

    async fn reserve_persistence(&self) -> Result<Option<PendingWrites<'_>>> {
        match &self.persistence {
            Some(persistence) => Ok(Some(persistence.reserve().await?)),
            None => Ok(None),
        }
    }

    pub(crate) fn subscribe_signals(&self) -> broadcast::Receiver<NotificationSignal> {
        self.signals.subscribe()
    }

    pub(crate) async fn notify(
        &self,
        replaces_id: u32,
        notification: IncomingNotification,
    ) -> Result<u32> {
        let _permit = self
            .ingress
            .try_acquire()
            .context("notification ingress is full")?;
        self.policy.validate(&notification)?;
        if let Err(error) = super::identity::refresh().await {
            tracing::warn!(%error, "desktop icon refresh failed; using previous registry");
        }
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let now = unix_ms();
        let source_monitor = self
            .state
            .read(|state| state.workspaces.focused_monitor.clone().unwrap_or_default())
            .await;
        let (id, stored, evicted) = {
            let mut data = self.data.lock().await;
            let id = if replaces_id != 0 && data.active.contains_key(&replaces_id) {
                replaces_id
            } else {
                self.allocate_id(&data.active)?
            };
            let (stored, evicted) = data.upsert(
                id,
                notification,
                source_monitor,
                now,
                self.policy.maximum_active,
            );
            (id, stored, evicted)
        };
        if let Some(persistence) = &mut writes {
            persistence.save(stored);
        }
        if let Some(id) = evicted {
            self.emit(NotificationSignal::Closed {
                id,
                reason: close_reason::UNDEFINED,
            });
            if let Some(persistence) = &mut writes {
                persistence.close(id, now, close_reason::UNDEFINED);
            }
        }
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(id)
    }

    /// Durable, idempotent update outcomes; publish only after storage ack.
    pub(crate) async fn notify_update_once(
        &self,
        key: String,
        run_id: Option<String>,
        incoming: IncomingNotification,
    ) -> Result<()> {
        check_text(&key, field_name!("key"), 1024)?;
        check(
            run_id
                .as_deref()
                .is_none_or(shelllist_update_status::valid_run_id),
            field_name!("run_id"),
            Rule::Form,
            "no update has this identity",
        )?;
        self.policy.validate(&incoming)?;
        let _mutation = self.mutations.lock().await;
        let store = self.persistence.as_ref().ok_or_else(|| {
            Cause::Unavailable.because("Update notifications require persistent storage")
        })?;
        let mut data = self.data.lock().await;
        let id = self.allocate_id(&data.active)?;
        let now = unix_ms();
        let mut stored = ActiveNotification::from_incoming(id, incoming, now);
        stored.source_monitor = self
            .state
            .read(|s| s.workspaces.focused_monitor.clone().unwrap_or_default())
            .await;
        if data
            .app_policies
            .get(&stored.app_key())
            .is_some_and(|p| p.silenced(now))
        {
            stored.toast_visible = false;
        }
        if data.sharing.suppressed(now) {
            stored.toast_visible = false;
        }
        if !store.save_once(key, stored.clone()).await? {
            return Ok(());
        }
        if data.active.len() >= self.policy.maximum_active {
            // Use the normal close path, including persistence, for eviction.
            let oldest = data
                .active
                .values()
                .min_by_key(|n| (n.created_unix_ms, n.id))
                .map(|n| n.id);
            drop(data);
            if let Some(oldest) = oldest {
                let mut writes = self.reserve_persistence().await?;
                self.close_locked(oldest, close_reason::UNDEFINED, &mut writes)
                    .await;
            }
            data = self.data.lock().await;
        }
        data.active.insert(id, stored);
        data.history_revision = data.history_revision.wrapping_add(1);
        data.update_targets.insert(id, run_id);
        drop(data);
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(())
    }

    pub(crate) async fn observe_sharing(&self, observation: Option<bool>) {
        let _mutation = self.mutations.lock().await;
        let mut data = self.data.lock().await;
        data.sharing.observe(observation);
        if data.sharing.suppressed(unix_ms()) {
            for n in data.active.values_mut() {
                n.toast_visible = false;
                n.toast_expires_unix_ms = None;
            }
        }
        drop(data);
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
    }

    pub(crate) async fn snooze_sharing(
        &self,
        generation: u64,
        pause: Pause,
    ) -> Result<NotificationState> {
        let _mutation = self.mutations.lock().await;
        self.data
            .lock()
            .await
            .sharing
            .snooze(generation, pause, unix_ms())?;
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(self.state.read(|s| s.notifications.clone()).await)
    }

    pub(crate) async fn set_settings(
        &self,
        patch: super::settings::SettingsPatch,
    ) -> Result<NotificationState> {
        let _mutation = self.mutations.lock().await;
        let settings = self.data.lock().await.settings.patched(patch)?;
        if let Some(store) = &self.persistence {
            store.set_settings(settings.clone()).await?;
        }
        let mut data = self.data.lock().await;
        data.settings = settings;
        data.history_revision = data.history_revision.wrapping_add(1);
        drop(data);
        self.publish_summary().await;
        Ok(self.state.read(|s| s.notifications.clone()).await)
    }

    pub(crate) async fn set_app_policy(
        &self,
        key: String,
        policy: super::policy::AppPolicy,
    ) -> Result<NotificationState> {
        check_text(&key, field_name!("app_key"), 1100)?;
        check(
            ["desktop:", "named:", "unknown:"]
                .iter()
                .any(|prefix| key.starts_with(prefix)),
            field_name!("app_key"),
            Rule::Form,
            "invalid notification app key",
        )?;
        policy.validate()?;
        let _mutation = self.mutations.lock().await;
        {
            let data = self.data.lock().await;
            if !data.app_policies.contains_key(&key) && data.app_policies.len() >= 256 {
                return Err(say(NotSet::TooMany, "Application policy limit reached"));
            }
        }
        if let Some(store) = &self.persistence {
            store.set_policy(key.clone(), policy.clone()).await?;
        }
        let mut data = self.data.lock().await;
        if policy.silenced(unix_ms()) {
            for notification in data.active.values_mut() {
                if notification.app_key() == key {
                    // Clearing silence must not replay an old popup.
                    notification.toast_visible = false;
                    notification.toast_expires_unix_ms = None;
                }
            }
        }
        data.app_policies.insert(key, policy);
        data.history_revision = data.history_revision.wrapping_add(1);
        drop(data);
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(self.state.read(|state| state.notifications.clone()).await)
    }

    pub(crate) async fn prepare_delete(
        &self,
        app_key: Option<String>,
        selected: Option<history::Position>,
    ) -> Result<super::model::DeleteConfirmation> {
        if let Some(key) = &app_key {
            check_text(key, field_name!("app_key"), 4096)?;
        }
        history::check_position(selected, field_name!("selected"))?;
        let _mutation = self.mutations.lock().await;
        let mut records = if let Some(store) = &self.persistence {
            store.targets(app_key.clone(), selected).await?
        } else {
            Vec::new()
        };
        let data = self.data.lock().await;
        for n in data.active.values() {
            if app_key.as_ref().is_none_or(|key| key == &n.app_key())
                && selected.is_none_or(|p| p.id == n.id && p.created == n.created_unix_ms)
            {
                records.push(history::Position {
                    id: n.id,
                    created: n.created_unix_ms,
                });
            }
        }
        drop(data);
        records.sort_by_key(|p| (p.created, p.id));
        records.dedup_by_key(|p| (p.created, p.id));
        if records.is_empty() {
            return Err(say(NotDeleted::Nothing, "No notifications to delete"));
        }
        let token = history::new_epoch()?;
        let expires = unix_ms() + 60_000;
        let count = super::count(records.len());
        let mut data = self.data.lock().await;
        data.delete_tickets
            .retain(|_, (until, _)| *until > unix_ms());
        if data.delete_tickets.len() >= 8 {
            return Err(Cause::Busy.because("Too many pending delete confirmations"));
        }
        data.delete_tickets
            .insert(token.clone(), (expires, records));
        Ok(super::model::DeleteConfirmation {
            token,
            count,
            app_key,
            selected,
            expires_unix_ms: expires,
        })
    }

    pub(crate) async fn cancel_delete(&self, token: &str) {
        self.data.lock().await.delete_tickets.remove(token);
    }

    pub(crate) async fn delete_confirmed(&self, token: &str) -> Result<u32> {
        let _mutation = self.mutations.lock().await;
        let ticket = self.data.lock().await.delete_tickets.remove(token);
        let Some((_, positions)) = ticket.filter(|(expires, _)| *expires > unix_ms()) else {
            return Err(say(
                NotDeleted::Expired,
                "Delete confirmation expired; request a new confirmation",
            ));
        };
        // Commit persistent removal before publishing/removing active records.
        // Queue ordering includes every prior accepted notification write.
        if let Some(store) = &self.persistence {
            store.delete(positions.clone()).await?;
        }
        let mut data = self.data.lock().await;
        for position in &positions {
            if data
                .active
                .get(&position.id)
                .is_some_and(|n| n.created_unix_ms == position.created)
            {
                data.remove(position.id);
                self.emit(NotificationSignal::Closed {
                    id: position.id,
                    reason: close_reason::DISMISSED,
                });
            }
        }
        data.history_revision = data.history_revision.wrapping_add(1);
        drop(data);
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(super::count(positions.len()))
    }

    pub(crate) async fn close(&self, id: u32, reason: u32) -> Result<bool> {
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let removed = self.close_locked(id, reason, &mut writes).await;
        if removed {
            self.publish_summary().await;
        }
        Ok(removed)
    }

    // Caller holds mutations and a reserved batch, including expiry/actions.
    async fn close_locked(
        &self,
        id: u32,
        reason: u32,
        writes: &mut Option<PendingWrites<'_>>,
    ) -> bool {
        let removed = {
            let mut data = self.data.lock().await;
            let removed = data.remove(id).is_some();
            if removed {
                data.history_revision = data.history_revision.wrapping_add(1);
            }
            removed
        };
        if removed {
            if let Some(persistence) = writes {
                persistence.close(id, unix_ms(), reason);
            }
            self.emit(NotificationSignal::Closed { id, reason });
            self.expiry_wakeup.notify_one();
        }
        removed
    }

    pub(crate) async fn dismiss(&self, id: u32) -> Result<()> {
        if self.close(id, close_reason::DISMISSED).await? {
            Ok(())
        } else {
            Err(gone())
        }
    }

    pub(crate) async fn clear(&self) -> Result<u32> {
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let ids = {
            let mut data = self.data.lock().await;
            let ids = data.active.keys().copied().collect::<Vec<_>>();
            data.active.clear();
            data.update_targets.clear();
            if !ids.is_empty() {
                data.history_revision = data.history_revision.wrapping_add(1);
            }
            ids
        };
        if let Some(persistence) = &mut writes
            && !ids.is_empty()
        {
            persistence.clear(unix_ms(), close_reason::DISMISSED);
        }
        for id in &ids {
            self.emit(NotificationSignal::Closed {
                id: *id,
                reason: close_reason::DISMISSED,
            });
        }
        if !ids.is_empty() {
            self.expiry_wakeup.notify_one();
            self.publish_summary().await;
        }
        Ok(super::count(ids.len()))
    }

    pub(crate) async fn set_dnd(
        &self,
        enabled: bool,
        until_unix_ms: Option<u64>,
    ) -> Result<NotificationState> {
        check_until(until_unix_ms, 0)?;
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        self.set_dnd_locked(enabled, until_unix_ms, &mut writes)
            .await;
        Ok(self.state.read(|state| state.notifications.clone()).await)
    }

    async fn set_dnd_locked(
        &self,
        enabled: bool,
        until_unix_ms: Option<u64>,
        writes: &mut Option<PendingWrites<'_>>,
    ) {
        let until = enabled.then_some(until_unix_ms).flatten();
        let changed = {
            let mut data = self.data.lock().await;
            let changed = data.dnd != enabled || data.dnd_until_unix_ms != until;
            data.dnd = enabled;
            data.dnd_until_unix_ms = until;
            changed
        };
        if changed {
            if let Some(persistence) = writes {
                persistence.set_dnd(enabled, until);
            }
            self.expiry_wakeup.notify_one();
            self.publish_summary().await;
        }
    }

    pub(crate) async fn toggle_dnd(&self) -> Result<bool> {
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let enabled = !self.data.lock().await.dnd;
        self.set_dnd_locked(enabled, None, &mut writes).await;
        Ok(enabled)
    }

    pub(crate) async fn snooze(&self, id: u32, until_unix_ms: u64) -> Result<()> {
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let now = unix_ms();
        check_until(Some(until_unix_ms), now + 1)?;
        let stored = {
            let mut data = self.data.lock().await;
            let notification = data.active.get_mut(&id).ok_or_else(gone)?;
            notification.snoozed_until_unix_ms = Some(until_unix_ms);
            notification.updated_unix_ms = now;
            notification.toast_visible = true;
            notification.toast_expires_unix_ms = Some(until_unix_ms.saturating_add(5_000));
            if notification.expires_unix_ms.is_some() {
                notification.expires_unix_ms = Some(until_unix_ms.saturating_add(5_000));
            }
            let stored = notification.clone();
            data.history_revision = data.history_revision.wrapping_add(1);
            stored
        };
        if let Some(persistence) = &mut writes {
            persistence.save(stored);
        }
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(())
    }

    pub(crate) async fn clear_group(&self, group_key: &str) -> Result<u32> {
        let empty = group_key.is_empty();
        check(
            !empty,
            field_name!("group_key"),
            Rule::Empty,
            "no group has this key",
        )?;
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let ids = {
            let data = self.data.lock().await;
            data.active
                .values()
                .filter(|item| item.group_key == group_key)
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };
        for id in &ids {
            self.close_locked(*id, close_reason::DISMISSED, &mut writes)
                .await;
        }
        if !ids.is_empty() {
            self.publish_summary().await;
        }
        Ok(super::count(ids.len()))
    }

    #[cfg(test)]
    pub(crate) async fn active(&self) -> Vec<ActiveNotification> {
        self.data.lock().await.active.values().cloned().collect()
    }

    pub(crate) async fn history(
        &self,
        before_history_id: Option<i64>,
        limit: u32,
    ) -> Result<Vec<HistoryNotification>> {
        check(
            (1..=200).contains(&limit),
            field_name!("limit"),
            Rule::Range {
                least: 1,
                most: 200,
            },
            "a page has from 1 to 200 notifications",
        )?;
        check(
            before_history_id.is_none_or(|before| before >= 1),
            field_name!("before_history_id"),
            Rule::Range {
                least: 1,
                most: i64::MAX,
            },
            "nothing is before this",
        )?;
        // A subscriber can query immediately after publication, before the
        // mutation's reserved write batch is dropped/enqueued. Wait for that
        // boundary so the published revision never leads its history data.
        let _mutation = self.mutations.lock().await;
        let Some(persistence) = &self.persistence else {
            return Ok(Vec::new());
        };
        persistence.list(before_history_id, limit).await
    }

    // Call while holding mutations: the revision and overlay must describe the
    // same persistence boundary as the subsequent storage read.
    async fn catalog_snapshot(&self) -> (u64, Vec<ActiveNotification>) {
        let data = self.data.lock().await;
        (
            data.history_revision,
            data.active
                .values()
                .filter(|n| n.snoozed_until_unix_ms.is_none())
                .cloned()
                .collect(),
        )
    }

    pub(crate) async fn query_center(
        &self,
        mut query: super::center::CenterQuery,
    ) -> Result<super::center::CenterPage> {
        query.normalize()?;
        // Brief contention is native-owned recovery, not a frontend retry loop.
        // One deadline covers admission, the mutation boundary and storage read.
        let read = async {
            let _reader = self.history_readers.acquire().await?;
            self.query_center_admitted(query).await
        };
        tokio::time::timeout(CENTER_READ_TIMEOUT, read)
            .await
            .unwrap_or_else(|_| {
                Err(Cause::Busy
                    .because("Notification history read timed out; refresh to try again"))
            })
    }

    async fn query_center_admitted(
        &self,
        query: super::center::CenterQuery,
    ) -> Result<super::center::CenterPage> {
        let _mutation = self.mutations.lock().await;
        let (revision, active) = self.catalog_snapshot().await;
        query.validate_revision(&self.history_epoch, revision)?;
        if let Some(persistence) = &self.persistence {
            return persistence
                .center(query, active, self.history_epoch.clone(), revision)
                .await;
        }
        super::center::project(
            active
                .iter()
                .map(|n| super::center::Candidate::from_active(n, &query.query))
                .collect(),
            &query,
            &self.history_epoch,
            revision,
            |preview| {
                active
                    .iter()
                    .find(|n| n.id == preview.id && n.created_unix_ms == preview.created_unix_ms)
                    .cloned()
                    .map(Into::into)
                    .ok_or_else(|| anyhow::anyhow!("Notification unavailable"))
            },
        )
    }

    pub(crate) async fn query_history(&self, mut query: HistoryQuery) -> Result<HistoryPage> {
        query.normalize()?;
        let _reader = self
            .history_readers
            .try_acquire()
            .map_err(|_| Cause::Busy.because("Notification history is already being read"))?;
        // The revision, active overlay and persisted rows are one read. This
        // also waits for the preceding mutation's reserved writes to enqueue.
        let _mutation = self.mutations.lock().await;
        let (revision, active) = self.catalog_snapshot().await;
        let now = unix_ms();
        let before = query.position(&self.history_epoch, revision, now)?;
        let persisted = if let Some(persistence) = &self.persistence {
            persistence
                .query(
                    query.query.clone(),
                    before,
                    query.limit,
                    active
                        .iter()
                        .map(|item| (item.created_unix_ms, item.id))
                        .collect(),
                )
                .await?
        } else {
            Vec::new()
        };
        history::page(
            persisted,
            active,
            &query,
            before,
            &self.history_epoch,
            revision,
            now,
        )
    }

    pub(crate) async fn reply(&self, id: u32, text: String) -> Result<()> {
        let field = || field_name!("text");
        check(
            !text.trim().is_empty(),
            field(),
            Rule::Empty,
            "the reply is empty",
        )?;
        check_text(&text, field(), 4096)?;
        // Serialize capability validation and signal emission with close/action.
        let _mutation = self.mutations.lock().await;
        let data = self.data.lock().await;
        let notification = data.active.get(&id).ok_or_else(gone)?;
        has_action(notification, "inline-reply")?;
        self.emit(NotificationSignal::Replied { id, text });
        Ok(())
    }

    pub(crate) async fn invoke_action(
        &self,
        id: u32,
        action_key: &str,
        token: Option<String>,
    ) -> Result<()> {
        let _mutation = self.mutations.lock().await;
        let mut writes = self.reserve_persistence().await?;
        let (resident, update_target) = {
            let data = self.data.lock().await;
            let notification = data.active.get(&id).ok_or_else(gone)?;
            has_action(notification, action_key)?;
            (
                notification.hints.resident,
                data.update_targets.get(&id).cloned(),
            )
        };
        if action_key == "default"
            && let Some(run_id) = update_target
        {
            crate::updates::open(run_id.as_deref().unwrap_or_default(), token.as_deref()).await?;
        }
        if let Some(token) = token {
            self.emit(NotificationSignal::ActivationToken { id, token });
        }
        self.emit(NotificationSignal::ActionInvoked {
            id,
            action_key: action_key.into(),
        });
        if !resident {
            self.close_locked(id, close_reason::DISMISSED, &mut writes)
                .await;
            self.publish_summary().await;
        }
        Ok(())
    }

    pub(crate) async fn context_action(
        &self,
        id: u32,
        created: u64,
        updated: u64,
        key: &str,
    ) -> Result<bool> {
        let _effect = self
            .context_effects
            .try_lock()
            .map_err(|_| Cause::Busy.because("Notification action already pending"))?;
        let (target, seconds) = {
            use super::context_actions::Target;
            let _mutation = self.mutations.lock().await;
            let data = self.data.lock().await;
            let record = data
                .active
                .get(&id)
                .filter(|n| n.expires_unix_ms.is_none_or(|until| until > unix_ms()))
                .ok_or_else(gone)?;
            if (record.created_unix_ms, record.updated_unix_ms) != (created, updated) {
                return Err(say(NotHandled::Changed, "the notification was replaced"));
            }
            let target = if key == "focus" {
                Target::Focus(record.hints.desktop_entry.clone())
            } else {
                super::context_actions::extract(&record.summary, &record.body)
                    .into_iter()
                    .find(|t| t.key() == key)
                    .ok_or_else(no_action)?
            };
            (target, data.settings.code_expiry_seconds)
        };
        super::context_actions::execute(target, seconds).await
    }

    pub(crate) async fn set_reading(&self, monitor: String, reading: bool) -> Result<()> {
        check_text(&monitor, field_name!("monitor"), 256)?;
        let known = self
            .state
            .read(|s| s.workspaces.monitors.iter().any(|m| m.name == monitor));
        if !known.await {
            return Err(say(NotSet::NoMonitor, "Toast monitor unavailable"));
        }
        let _mutation = self.mutations.lock().await;
        let mut data = self.data.lock().await;
        let EngineData { decks, active, .. } = &mut *data;
        decks.set_reading(monitor, reading, unix_ms(), active);
        drop(data);
        self.expiry_wakeup.notify_one();
        self.publish_summary().await;
        Ok(())
    }

    pub(crate) async fn run_routes(self: Arc<Self>) {
        let mut changes = self.state.changes(&[crate::protocol::stream::WORKSPACES]);
        loop {
            changes.next().await;
            let _mutation = self.mutations.lock().await;
            self.publish_summary().await;
        }
    }

    pub(crate) async fn run_expiry(self: Arc<Self>) {
        loop {
            let delay = self.next_expiry_delay().await;
            match delay {
                Some(delay) => {
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => self.expire_due().await,
                        _ = self.expiry_wakeup.notified() => {}
                    }
                }
                None => self.expiry_wakeup.notified().await,
            }
        }
    }

    async fn next_expiry_delay(&self) -> Option<Duration> {
        let data = self.data.lock().await;
        let notification_wakeup = data.active.values().filter_map(|n| {
            if data.decks.reading(&n.source_monitor) {
                n.snoozed_until_unix_ms.or(n.expires_unix_ms)
            } else {
                n.next_deadline()
            }
        });
        let next = notification_wakeup
            .chain(data.decks.deadline())
            .chain(data.sharing.until_unix_ms)
            .chain(Some(data.next_prune_ms))
            .chain(data.dnd_until_unix_ms)
            .chain(
                data.app_policies
                    .values()
                    .filter(|p| p.silent)
                    .filter_map(|p| p.until_unix_ms),
            )
            .min()?;
        Some(Duration::from_millis(next.saturating_sub(unix_ms())))
    }

    async fn expire_due(&self) {
        let _mutation = self.mutations.lock().await;
        let mut writes = match self.reserve_persistence().await {
            Ok(writes) => writes,
            Err(error) => {
                tracing::warn!(%error, "notification expiry persistence unavailable");
                // Don't spin on an already-due expiry after worker failure.
                tokio::time::sleep(Duration::from_secs(1)).await;
                return;
            }
        };
        let prune_due = self.data.lock().await.next_prune_ms <= unix_ms();
        if prune_due {
            self.prune_retention().await;
        }
        let batch = self.data.lock().await.expire(unix_ms());
        if let Some(persistence) = &mut writes {
            for notification in batch.changed {
                persistence.save(notification);
            }
            if batch.dnd_expired {
                persistence.set_dnd(false, None);
            }
        }
        for id in batch.expired_ids {
            self.close_locked(id, close_reason::EXPIRED, &mut writes)
                .await;
        }
        self.publish_summary().await;
    }

    /// Applies history retention at most once a minute; failures are reported
    /// on the summary rather than retried immediately.
    async fn prune_retention(&self) {
        let result = match &self.persistence {
            Some(store) => store.prune().await,
            None => Ok(0),
        };
        let mut data = self.data.lock().await;
        data.next_prune_ms = unix_ms().saturating_add(60_000);
        match result {
            Ok(removed) => {
                data.retention_error = None;
                if removed > 0 {
                    data.history_revision = data.history_revision.wrapping_add(1);
                }
            }
            Err(error) => {
                data.retention_error = Some(format!("Notification retention failed: {error}"))
            }
        }
    }

    fn allocate_id(&self, active: &BTreeMap<u32, ActiveNotification>) -> Result<u32> {
        for _ in 0..u32::MAX {
            let id = self
                .next_id
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_add(1)
                .max(1);
            if !active.contains_key(&id) {
                return Ok(id);
            }
        }
        bail!("notification ID space is exhausted")
    }

    fn emit(&self, signal: NotificationSignal) {
        let _ = self.signals.send(signal);
    }

    async fn publish_summary(&self) {
        // Copy routing identity only, not the workspace/window snapshot. Compute
        // the fallback once, preserving compositor monitor order.
        let (monitors, fallback) = self
            .state
            .read(|s| {
                let monitors: Vec<_> = s
                    .workspaces
                    .monitors
                    .iter()
                    .map(|m| m.name.clone())
                    .collect();
                let fallback = s
                    .workspaces
                    .focused_monitor
                    .as_ref()
                    .filter(|name| monitors.contains(name))
                    .or_else(|| monitors.first())
                    .cloned()
                    .unwrap_or_default();
                (monitors, fallback)
            })
            .await;
        let (summary, active) = {
            let mut data = self.data.lock().await;
            for n in data
                .active
                .values_mut()
                .filter(|n| !monitors.contains(&n.source_monitor))
            {
                n.source_monitor.clone_from(&fallback);
            }
            let visible = data
                .active
                .values()
                .filter(|item| item.snoozed_until_unix_ms.is_none())
                .map(|item| {
                    let mut item = item.clone();
                    let key = item.app_key();
                    if let Some(policy) = data.app_policies.get(&key) {
                        item.dnd_bypass = policy.bypass_dnd;
                        if policy.silenced(unix_ms()) {
                            item.toast_visible = false;
                            item.hints.suppress_sound = true;
                        }
                    }
                    if data.sharing.suppressed(unix_ms()) {
                        item.toast_visible = false;
                    }
                    item
                })
                .collect::<Vec<_>>();
            let dnd = data.dnd;
            let toast_decks = data.decks.project(&visible, dnd);
            let count = visible.len().try_into().unwrap_or(u32::MAX);
            let noun = if count == 1 {
                "Notification"
            } else {
                "Notifications"
            };
            let class_name = if data.dnd {
                "dnd-notification"
            } else {
                "notification"
            };
            (
                NotificationState {
                    available: true,
                    count,
                    dnd: data.dnd,
                    dnd_until_unix_ms: data.dnd_until_unix_ms,
                    inhibited: false,
                    text: count.to_string(),
                    tooltip: format!("{count} {noun}"),
                    alt: class_name.into(),
                    class_name: class_name.into(),
                    backend: "native".into(),
                    history_revision: data.history_revision,
                    settings: Some(data.settings.clone()),
                    sharing: Some(data.sharing.clone()),
                    app_policies: data.app_policies.clone(),
                    error: data
                        .retention_error
                        .clone()
                        .or_else(|| self.history_unavailable.clone()),
                },
                NotificationActiveState {
                    available: true,
                    revision: data.history_revision,
                    notifications: visible,
                    toast_decks,
                    error: None,
                },
            )
        };
        self.state.update_notifications(summary).await;
        self.state.update_notification_active(active).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::state::StateStore;

    use super::{NotificationEngine, Pause};
    use crate::activity::notifications::{
        model::{IncomingNotification, close_reason},
        rules::*,
    };

    fn notification(summary: &str, timeout_ms: i32) -> IncomingNotification {
        let mut n = super::super::model::incoming("test", summary, "");
        n.expire_timeout = timeout_ms;
        n
    }

    #[tokio::test]
    async fn update_outcomes_commit_once_across_dismissal_and_restart() {
        let (_directory, path, engine) = NotificationEngine::persistent_fixture().await;
        engine.toggle_dnd().await.unwrap();
        let staged = || notification("Staged, not activated", -1);
        for _ in 0..3 {
            let (key, run) = ("updates:run:run-1".into(), Some("run-1".into()));
            engine.notify_update_once(key, run, staged()).await.unwrap();
        }
        for (key, run) in [
            (String::new(), "run-1"),
            ("key".into(), "../invalid"),
            ("k".repeat(1025), "run-1"),
        ] {
            let refused = engine.notify_update_once(key, Some(run.into()), staged());
            assert!(refused.await.is_err());
        }
        assert_eq!(engine.active().await.len(), 1);
        assert!(engine.state.read(|s| s.notifications.dnd).await);
        engine.clear().await.unwrap();
        assert_eq!(engine.history(None, 100).await.unwrap().len(), 1);
        engine.shutdown().await.unwrap();
        drop(engine);
        let engine = NotificationEngine::persistent(StateStore::default(), path)
            .await
            .unwrap();
        engine
            .notify_update_once(
                "updates:run:run-1".into(),
                Some("run-1".into()),
                notification("Must not replay", -1),
            )
            .await
            .unwrap();
        assert!(engine.active().await.is_empty());
        assert_eq!(engine.history(None, 100).await.unwrap().len(), 1);
        engine
            .notify_update_once(
                "updates:run:run-2".into(),
                Some("run-2".into()),
                notification("New outcome", -1),
            )
            .await
            .unwrap();
        assert_eq!(engine.active().await.len(), 1);
        assert_eq!(engine.history(None, 100).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn an_unopenable_history_store_degrades_instead_of_stopping_notifications() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        std::fs::write(&path, b"not a database").unwrap();
        let engine = NotificationEngine::open(StateStore::default(), path.clone())
            .await
            .expect("notifications start without history");
        let error = engine.state.read(|s| s.notifications.error.clone()).await;
        assert!(
            error
                .as_deref()
                .is_some_and(|e| e.contains("history is unavailable")),
            "{error:?}"
        );
        engine
            .notify(0, notification("Still delivered", 0))
            .await
            .unwrap();
        assert_eq!(engine.active().await.len(), 1);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"not a database",
            "the unreadable store is left for the next start"
        );
    }

    #[tokio::test]
    async fn internal_routes_retire_with_replacement_eviction_deletion_and_close() {
        for operation in ["replace", "evict", "delete", "dismiss", "clear"] {
            let (_directory, _path, mut engine) = NotificationEngine::persistent_fixture().await;
            Arc::get_mut(&mut engine).unwrap().policy.maximum_active = 1;
            engine
                .notify_update_once(
                    "once".into(),
                    Some("run-1".into()),
                    notification("Internal", 0),
                )
                .await
                .unwrap();
            let id = engine.active().await[0].id;
            assert!(engine.data.lock().await.update_targets.contains_key(&id));
            let mut signals = engine.subscribe_signals();
            match operation {
                "replace" => {
                    engine
                        .notify(id, notification("External", 0))
                        .await
                        .unwrap();
                }
                "evict" => {
                    engine.notify(0, notification("External", 0)).await.unwrap();
                }
                "delete" => {
                    let ticket = engine.prepare_delete(None, None).await.unwrap();
                    assert_eq!(engine.delete_confirmed(&ticket.token).await.unwrap(), 1);
                }
                "dismiss" => engine.dismiss(id).await.unwrap(),
                _ => {
                    assert_eq!(engine.clear().await.unwrap(), 1);
                }
            }
            assert!(
                engine.data.lock().await.update_targets.is_empty(),
                "{operation}"
            );
            if operation == "replace" {
                assert!(signals.try_recv().is_err());
            } else {
                let reason = if operation == "evict" {
                    close_reason::UNDEFINED
                } else {
                    close_reason::DISMISSED
                };
                assert_eq!(
                    signals.try_recv().unwrap(),
                    super::NotificationSignal::Closed { id, reason }
                );
            }
            assert!(signals.try_recv().is_err(), "no duplicate close signal");
            let stored = engine.history(None, 100).await.unwrap();
            if operation == "delete" {
                assert!(stored.is_empty());
            } else {
                assert_eq!(
                    stored.iter().filter(|n| n.closed_unix_ms.is_none()).count(),
                    engine.active().await.len()
                );
            }
        }
    }

    #[test]
    fn expiry_keeps_snooze_popup_and_protocol_deadlines_distinct() {
        use super::super::policy::AppPolicy;
        use super::{ActiveNotification, EngineData};
        let mut data = EngineData {
            active: Default::default(),
            update_targets: Default::default(),
            dnd: true,
            dnd_until_unix_ms: Some(100),
            history_revision: u64::MAX,
            app_policies: Default::default(),
            delete_tickets: Default::default(),
            decks: Default::default(),
            settings: Default::default(),
            next_prune_ms: u64::MAX,
            retention_error: None,
            sharing: Default::default(),
        };
        for (id, snooze, expiry) in [
            (1, Some(101), Some(99)),
            (2, Some(100), Some(100)),
            (3, None, None),
        ] {
            let mut item = ActiveNotification::from_incoming(id, notification("deadline", 0), 0);
            item.snoozed_until_unix_ms = snooze;
            item.toast_expires_unix_ms = Some(100);
            item.expires_unix_ms = expiry;
            data.active.insert(id, item);
        }
        for silent in [false, true] {
            data.app_policies.insert(
                silent.to_string(),
                AppPolicy {
                    silent,
                    until_unix_ms: Some(100),
                    ..Default::default()
                },
            );
        }
        let batch = data.expire(100);
        assert_eq!(batch.expired_ids, [2]);
        assert_eq!(
            batch.changed.as_slice(),
            std::slice::from_ref(&data.active[&2])
        );
        assert_eq!(data.active[&1].next_deadline(), Some(101));
        assert!(data.active[&1].toast_visible);
        assert_eq!(data.active[&1].toast_expires_unix_ms, Some(100));
        assert!(data.active[&2].snoozed_until_unix_ms.is_none());
        assert!(!data.active[&2].toast_visible);
        assert!(!data.active[&3].toast_visible);
        assert!(data.active[&3].next_deadline().is_none());
        assert!(batch.dnd_expired);
        assert!(!data.dnd);
        assert!(data.dnd_until_unix_ms.is_none());
        assert_eq!(data.history_revision, 1); // one policy + one wake; popup-only changes excluded
        let again = data.expire(100);
        assert!(again.changed.is_empty() && !again.dnd_expired);
        assert_eq!(data.history_revision, 1);
        // Startup also cleans expired deadlines on disabled policies; runtime does not.
        let disabled = data.app_policies.get_mut("false").unwrap();
        assert_eq!(disabled.until_unix_ms, Some(100));
        assert!(disabled.expire(100));
        assert!(!disabled.silent && disabled.until_unix_ms.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_mutations_keep_persistence_and_snapshot_consistent() {
        let (_directory, path, engine) = NotificationEngine::persistent_fixture().await;
        let state = &engine.state;
        for round in 0..1_000 {
            let mut tasks = tokio::task::JoinSet::new();
            for worker in 0..4 {
                let engine = Arc::clone(&engine);
                tasks.spawn(async move {
                    if worker == 0 {
                        engine.clear().await.unwrap();
                    } else {
                        engine
                            .notify(1, notification(&format!("{round}-{worker}"), 0))
                            .await
                            .unwrap();
                    }
                });
            }
            while let Some(task) = tasks.join_next().await {
                task.unwrap();
            }
            // Listing is also a barrier for the persistence worker.
            let mut stored = engine
                .history(None, 100)
                .await
                .unwrap()
                .into_iter()
                .filter(|item| item.closed_unix_ms.is_none())
                .map(|item| item.notification)
                .collect::<Vec<_>>();
            stored.sort_by_key(|item| item.id);
            let active = engine.active().await;
            let historical = active
                .iter()
                .cloned()
                .map(|mut item| {
                    // v2 stores history content, never live popup/frozen-card state.
                    item.toast_visible = false;
                    item.toast_expires_unix_ms = None;
                    item.interaction_blocked = false;
                    item
                })
                .collect::<Vec<_>>();
            assert_eq!(stored, historical, "persistence diverged at round {round}");
            let snapshot = state.snapshot().await;
            assert_eq!(snapshot.notifications.count as usize, active.len());
            assert_eq!(snapshot.notification_active.notifications, active);
        }
        let last_id = engine
            .active()
            .await
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0);
        engine.shutdown().await.unwrap();
        drop(engine);
        let restarted = NotificationEngine::persistent(StateStore::default(), path)
            .await
            .unwrap();
        assert!(
            restarted.active().await.is_empty(),
            "a new server session must not revive old actions"
        );
        assert!(
            restarted
                .history(None, 100)
                .await
                .unwrap()
                .iter()
                .all(|item| item.closed_unix_ms.is_some())
        );
        assert!(
            restarted
                .notify(0, notification("new session", 0))
                .await
                .unwrap()
                > last_id
        );
    }

    #[tokio::test(start_paused = true)]
    async fn center_waits_for_capacity_but_bounds_reads_and_releases_cancelled_owners() {
        use super::super::center::{CenterQuery, View};
        use crate::activity::refusal::refused;
        use bar_api::notifications::history::NotRead;
        use shelllist_daemon_core::socket::{NotDone, Refused};
        let engine = NotificationEngine::new(StateStore::default()).await;
        let query = || CenterQuery::new(View::Apps);
        let busy = async || {
            let error = engine.query_center(query()).await.unwrap_err();
            assert_eq!(refused::<NotRead>(error), Refused::NotDone(NotDone::Busy));
        };
        let permits = engine.history_readers.acquire_many(2).await.unwrap();
        let reader = Arc::clone(&engine);
        let task = tokio::spawn(async move { reader.query_center(query()).await });
        tokio::task::yield_now().await;
        assert!(!task.is_finished(), "brief contention should wait natively");
        drop(permits);
        assert!(task.await.unwrap().is_ok());
        assert_eq!(engine.history_readers.available_permits(), 2);

        let permits = engine.history_readers.acquire_many(2).await.unwrap();
        busy().await;
        drop(permits);
        let mutation = engine.mutations.lock().await;
        busy().await;
        assert_eq!(
            engine.history_readers.available_permits(),
            2,
            "deadline releases read admission"
        );
        let reader = Arc::clone(&engine);
        let task = tokio::spawn(async move { reader.query_center(query()).await });
        tokio::task::yield_now().await;
        assert_eq!(engine.history_readers.available_permits(), 1);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        drop(mutation);
        assert_eq!(engine.history_readers.available_permits(), 2);
        assert!(engine.query_center(query()).await.is_ok());
    }

    #[tokio::test]
    async fn stopped_persistence_rejects_mutations_before_changing_state() {
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        let id = engine.notify(0, notification("Keep me", 0)).await.unwrap();
        let before = engine.active().await;
        let mut engine = Arc::try_unwrap(engine).ok().unwrap();
        engine.persistence = Some(super::NotificationPersistence::stopped_for_test());
        assert!(
            engine
                .notify(id, notification("Replacement", 0))
                .await
                .is_err()
        );
        assert!(engine.dismiss(id).await.is_err());
        assert!(engine.clear().await.is_err());
        assert!(engine.clear_group("test").await.is_err());
        assert!(
            engine
                .snooze(id, crate::time::unix_ms() + 60_000)
                .await
                .is_err()
        );
        assert!(engine.set_dnd(true, None).await.is_err());
        assert!(engine.toggle_dnd().await.is_err());
        assert!(engine.invoke_action(id, "default", None).await.is_err());
        assert!(engine.history(None, 10).await.is_err());
        assert_eq!(engine.active().await, before);
        let snapshot = state.snapshot().await;
        assert_eq!(snapshot.notifications.count, 1);
        assert!(!snapshot.notifications.dnd);
        assert_eq!(snapshot.notification_active.notifications, before);
    }

    #[tokio::test]
    async fn arrival_monitor_is_pinned_until_unplug_and_same_tick_replacements_are_fenced() {
        use crate::model::{MonitorState, WorkspaceState};
        let state = StateStore::default();
        let monitors = ["DP-1", "DP-2"]
            .into_iter()
            .enumerate()
            .map(|(id, name)| MonitorState {
                id: id as i64,
                name: name.into(),
                focused: id == 0,
                active_workspace_id: Some(1),
                active_workspace_address: None,
            })
            .collect();
        let mut workspaces = WorkspaceState {
            available: true,
            focused_monitor: Some("DP-1".into()),
            monitors,
            ..Default::default()
        };
        state.update_workspaces(workspaces.clone()).await;
        let engine = NotificationEngine::new(state.clone()).await;
        let id = engine.notify(0, notification("Pinned", -1)).await.unwrap();
        engine.set_reading("DP-1".into(), true).await.unwrap();
        {
            let mut data = engine.data.lock().await;
            data.active.get_mut(&id).unwrap().toast_expires_unix_ms = Some(0);
        }
        engine.expire_due().await;
        assert!(
            engine.active().await[0].toast_visible,
            "reading pauses popup-only expiry"
        );
        workspaces.focused_monitor = Some("DP-2".into());
        state.update_workspaces(workspaces.clone()).await;
        engine.publish_summary().await;
        assert_eq!(engine.active().await[0].source_monitor, "DP-1");
        workspaces.monitors.remove(0);
        state.update_workspaces(workspaces).await;
        engine.publish_summary().await;
        assert_eq!(engine.active().await[0].source_monitor, "DP-2");
        let mut record = engine.active().await.remove(0);
        let old = record.updated_unix_ms;
        record.replace_from(notification("Verification code 123456", 0), old);
        assert!(record.updated_unix_ms > old);
        assert_eq!(record.source_monitor, "DP-2");
    }

    #[tokio::test]
    async fn sharing_suppresses_bypass_and_never_replays_messages_or_changes_dnd() {
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        let id = engine
            .notify(0, notification("Before sharing", 0))
            .await
            .unwrap();
        engine.observe_sharing(Some(true)).await;
        let generation = state
            .read(|s| s.notifications.sharing.as_ref().unwrap().generation)
            .await;
        engine
            .set_app_policy(
                "named:test".into(),
                super::super::policy::AppPolicy {
                    bypass_dnd: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let during = engine
            .notify(0, notification("Private message", 0))
            .await
            .unwrap();
        assert!(
            state
                .read(|s| s.notification_active.toast_decks.is_empty())
                .await
        );
        assert!(!state.read(|s| s.notifications.dnd).await);
        engine.observe_sharing(None).await;
        assert!(
            state
                .read(|s| s.notifications.sharing.as_ref().unwrap().active)
                .await
        );
        engine
            .snooze_sharing(generation, Pause::WhileSharing)
            .await
            .unwrap();
        engine.observe_sharing(Some(false)).await;
        assert!(
            state
                .read(|s| s.notification_active.toast_decks.is_empty())
                .await,
            "No replay after sharing ends"
        );
        assert_eq!(
            engine
                .active()
                .await
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            [id, during]
        );
        engine
            .notify(0, notification("After sharing", 0))
            .await
            .unwrap();
        assert_eq!(
            state
                .read(|s| s.notification_active.toast_decks.len())
                .await,
            1
        );
    }

    #[tokio::test]
    async fn context_actions_reject_stale_identity_and_arbitrary_keys_before_effects() {
        let engine = NotificationEngine::new(StateStore::default()).await;
        let id = engine
            .notify(0, notification("Verification code 001234", 0))
            .await
            .unwrap();
        let record = engine.active().await.remove(0);
        assert_eq!(record.context_actions[0].key, "copy-code");
        let (created, updated) = (record.created_unix_ms, record.updated_unix_ms);
        for (target, created, updated, key) in [
            (id, created + 1, updated, "copy-code"),
            (id, created, updated + 1, "copy-code"),
            (id, created, updated, "javascript:bad"),
            (0, created, updated, "copy-code"),
        ] {
            assert!(
                engine
                    .context_action(target, created, updated, key)
                    .await
                    .is_err(),
                "{target}/{created}/{updated}/{key}"
            );
        }
        engine.dismiss(id).await.unwrap();
        assert!(
            engine
                .context_action(id, created, updated, "copy-code")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn popup_expiry_keeps_default_notifications_actionable_even_in_dnd() {
        use super::super::model::{NotificationAction, NotificationSignal};
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        engine.set_dnd(true, None).await.unwrap();
        let mut incoming = notification("Retained", -1);
        incoming.actions = vec![NotificationAction {
            key: "default".into(),
            label: "Open".into(),
        }];
        let id = engine.notify(0, incoming).await.unwrap();
        let mut signals = engine.subscribe_signals();
        {
            let mut data = engine.data.lock().await;
            let record = data.active.get_mut(&id).unwrap();
            assert!(record.expires_unix_ms.is_none());
            record.toast_expires_unix_ms = Some(0);
        }
        engine.expire_due().await;
        let snapshot = state.snapshot().await;
        assert_eq!(snapshot.notifications.count, 1);
        assert!(!snapshot.notification_active.notifications[0].toast_visible);
        assert!(
            signals.try_recv().is_err(),
            "hiding a popup must not emit NotificationClosed"
        );
        engine
            .invoke_action(id, "default", Some("token".into()))
            .await
            .unwrap();
        for signal in [
            NotificationSignal::ActivationToken {
                id,
                token: "token".into(),
            },
            NotificationSignal::ActionInvoked {
                id,
                action_key: "default".into(),
            },
            NotificationSignal::Closed {
                id,
                reason: close_reason::DISMISSED,
            },
        ] {
            assert_eq!(signals.recv().await.unwrap(), signal);
        }
        assert!(signals.try_recv().is_err(), "no extra protocol signals");
        assert!(engine.invoke_action(id, "default", None).await.is_err());
    }
}
