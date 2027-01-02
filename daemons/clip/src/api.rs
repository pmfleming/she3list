//! What the daemon does for a caller, whoever brings the call: the history with its clock, and
//! what belongs to the connection that began it.
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use clip_api::{
    model::{
        Capture, CaptureState, Challenge, Committed, Edit, EntryDetails, EntryThumbnail, History,
        HistoryRevision, HistoryState, OperationResult, OperationStatus, Seal, Search, Session,
        Settings, UpdatedSettings,
    },
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryAction,
        EntryParams, FileSelection, InteractiveScreenshot, PauseParams, PublishParams,
        PublishTextParams, QueryParams, ScreenshotRegion, SearchParams, SensitiveTextParams,
        SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
    refusals::{
        NoEntry, NoHistory, NoOperation, NoPage, NoScreenshot, NoSession, NoThumbnail, NotActed,
        NotCancelled, NotDeleted, NotEditable, NotPublished, NotSaved, NotSwitched, NotUpdated,
        NotWiped,
    },
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Never, Refused, Rule},
};
use tokio::sync::{Mutex, broadcast, watch};
use uuid::Uuid;

use crate::{
    actions::{self, ClipboardService},
    backend::{BackendErrorKind, BackendResult},
    owned::{Owned, release_owned, take_owned},
    refusals::{Invalid, Words},
    settings::SettingsManager,
};

mod history;
mod operations;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod tests;

/// How often a search is repeated because the history changed before its page was labelled.
const UNLOCKED_TRIES: usize = 3;
const CHALLENGE: Duration = Duration::from_secs(30);

struct WipeChallenge {
    owner: String,
    expires: Instant,
}

impl Owned for WipeChallenge {
    fn owner(&self) -> &str {
        &self.owner
    }
}

pub struct ApiService {
    epoch: String,
    history: Mutex<history::Clock>,
    /// What was observed last. It is told while the clock is locked, so never an older one
    /// after a newer one.
    observed: watch::Sender<HistoryState>,
    wipe_challenges: Mutex<HashMap<String, WipeChallenge>>,
    settings: SettingsManager,
    actions: ClipboardService,
    operations: Arc<std::sync::Mutex<operations::Book>>,
    /// Every new state of an operation in the book, told while the book is locked.
    steps: broadcast::Sender<OperationResult>,
}

impl ApiService {
    pub fn new(backend: actions::Backend) -> Self {
        Self::with_settings(backend, SettingsManager::isolated())
    }

    pub(crate) fn with_settings(backend: actions::Backend, settings: SettingsManager) -> Self {
        Self {
            epoch: Uuid::new_v4().to_string(),
            history: Mutex::new(history::Clock::default()),
            observed: watch::Sender::new(HistoryState::Unreadable(NoHistory::Unavailable)),
            wipe_challenges: Mutex::new(HashMap::new()),
            settings,
            actions: ClipboardService::new(backend),
            operations: Arc::new(std::sync::Mutex::new(operations::Book::default())),
            steps: broadcast::channel(64).0,
        }
    }

    /// Inject capture ownership without opening Wayland in API/unit-test constructors.
    pub fn with_capture(
        backend: actions::Backend,
        recording: Option<std::path::PathBuf>,
        capture: Arc<dyn crate::capture::CaptureControl>,
    ) -> Self {
        Self::with_settings(backend, SettingsManager::with_capture(recording, capture))
    }

    pub(crate) async fn initialize(&self) {
        if let Err(error) = self.settings.initialize().await {
            tracing::warn!(%error, "The settings of the clipboard history could not be read");
        }
        if let Err(error) = self.settings.reconcile_capture().await {
            tracing::warn!(%error, "Capture preference could not be verified; privacy is not asserted");
        }
    }

    /// What is being copied has until `last`.
    pub(crate) async fn stop_capture(&self, last: std::time::Instant) -> BackendResult<()> {
        self.settings.stop_capture(last).await
    }

    pub(crate) fn watch_capture(&self) -> watch::Receiver<CaptureState> {
        self.settings.watch_capture()
    }

    pub(crate) async fn observe_drops(&self) {
        self.settings.observe_drops().await;
    }

    pub(crate) fn history_changes(&self) -> Option<watch::Receiver<()>> {
        self.actions.history_changes()
    }

    /// Which history there is. Whoever has the receiver counts as watching.
    pub(crate) fn watch_history(&self) -> watch::Receiver<HistoryState> {
        self.observed.subscribe()
    }

    pub(crate) fn history_is_watched(&self) -> bool {
        self.observed.receiver_count() > 0
    }

    pub(crate) async fn observe_history(&self) -> BackendResult<HistoryRevision> {
        let mut clock = self.history.lock().await;
        match self.actions.change_token().await {
            Ok(token) => Ok(HistoryRevision {
                revision: token,
                seal: self.seal(&mut clock, token),
            }),
            Err(error) => {
                clock.invalidate();
                let why = NoHistory::of(error.kind).unwrap_or(NoHistory::Unavailable);
                self.tell(HistoryState::Unreadable(why));
                Err(error)
            }
        }
    }

    /// The seal of a page of the history at `token`, unless that has changed since.
    async fn seal_if_current(&self, token: u64) -> BackendResult<Option<Seal>> {
        let mut clock = self.history.lock().await;
        let current = self.actions.change_token().await? == token;
        Ok(current.then(|| self.seal(&mut clock, token)))
    }

    /// The clock has to be locked since the history was seen at `token`.
    fn seal(&self, clock: &mut history::Clock, token: u64) -> Seal {
        let seal = Seal {
            epoch: self.epoch.clone(),
            revision: clock.observe(token),
        };
        self.tell(HistoryState::Readable(HistoryRevision {
            revision: token,
            seal: seal.clone(),
        }));
        seal
    }

    fn tell(&self, state: HistoryState) {
        self.observed.send_if_modified(|told| {
            let other = *told != state;
            *told = state;
            other
        });
    }

    pub(crate) fn operation_events(&self) -> actions::OperationEvents {
        self.actions.operation_events()
    }

    pub(crate) fn operation_steps(&self) -> broadcast::Receiver<OperationResult> {
        self.steps.subscribe()
    }

    pub async fn cancel_operation(
        &self,
        id: &str,
        owner: &str,
    ) -> Answer<OperationResult, NotCancelled> {
        let not_known = |NoOperation::NotKnown| NotCancelled::NotKnown;
        validate_operation_id(id)?;
        let current = self.operation(id, owner).map_err(not_known);
        let current = current.map_err(Refused::Said)?;
        // Never hold the ownership lock while waiting for backend cancellation.
        if current.status != OperationStatus::Started || !self.actions.cancel(id).await {
            return Err(Refused::Said(NotCancelled::TooLate));
        }
        let cancelled = self.operation(id, owner).map_err(not_known);
        cancelled.map_err(Refused::Said)
    }

    fn book(&self) -> std::sync::MutexGuard<'_, operations::Book> {
        operations::lock(&self.operations)
    }

    /// A place among the operations that are under way. Held until the operation is tracked.
    fn reserve(&self, owner: &str) -> BackendResult<operations::Reservation> {
        self.refresh_operations();
        operations::Book::reserve(&self.operations, owner)
    }

    /// The answer to a method that acted. What only started is tracked, and is told of until
    /// its end.
    fn settle(&self, result: OperationResult, owner: &str) -> OperationResult {
        if result.status != OperationStatus::Started {
            return result;
        }
        let mut book = self.book();
        let current = self.actions.operation_status(&result.id).ok().flatten();
        let current = current.unwrap_or(result);
        book.register(current.clone(), owner.to_owned());
        current
    }

    pub(crate) fn operation(&self, id: &str, owner: &str) -> Result<OperationResult, NoOperation> {
        self.refresh_operation(id);
        let mut book = self.book();
        book.prune();
        book.records
            .get(id)
            .filter(|record| record.owner == owner)
            .map(|record| record.operation.clone())
            .ok_or(NoOperation::NotKnown)
    }

    fn refresh_operation(&self, id: &str) {
        let mut book = self.book();
        let Some(record) = book.records.get_mut(id) else {
            return;
        };
        if !record.active() {
            return;
        }
        // A queued backend event is only an invalidation. Reading current status
        // under this lock cannot regress a terminal result to a delayed start.
        let Ok(current) = self.actions.operation_status(id) else {
            return;
        };
        let current = match current {
            Some(current) => current,
            None if self
                .actions
                .active_operations()
                .is_ok_and(|active| !active.contains(id)) =>
            {
                crate::model::operation(
                    id.into(),
                    record.operation.kind,
                    OperationStatus::Unknown,
                    "Operation outcome is unavailable; do not replay",
                )
            }
            None => return,
        };
        if record.becomes(current) {
            let _ = self.steps.send(record.operation.clone());
        }
    }

    fn refresh_operations(&self) {
        let ids: Vec<_> = self.book().records.keys().cloned().collect();
        for id in ids {
            self.refresh_operation(&id);
        }
        self.book().prune();
    }

    pub(crate) async fn observe_operations(&self, mut events: actions::OperationEvents) {
        loop {
            match events.recv().await {
                Ok(operation) => self.refresh_operation(&operation.id),
                Err(broadcast::error::RecvError::Lagged(_)) => self.refresh_operations(),
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    /// Revoke authority and request cancellation. Committing work retains its
    /// actual outcome; disconnect is never evidence of rollback or completion.
    pub(crate) async fn release_owner(&self, owner: &str) {
        self.actions.release_owner(owner).await;
        let ids: Vec<_> = self
            .book()
            .records
            .iter()
            .filter(|(_, record)| record.active() && record.owner == owner)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.actions.cancel(&id).await;
            self.refresh_operation(&id);
        }
        release_owned(&mut *self.wipe_challenges.lock().await, owner);
    }

    /// The largest entry that is taken. Also says first of all that the daemon is stopping.
    fn max_entry_bytes(&self) -> BackendResult<u64> {
        self.settings.max_entry_bytes()
    }
}

/// The methods. `owner` is the connection that asks.
impl ApiService {
    pub async fn session_begin(&self, owner: &str) -> Session {
        self.actions.begin_session(owner).await
    }

    pub async fn session_end(&self, params: SessionParams, owner: &str) -> Session {
        self.actions.end_session(&params, owner).await
    }

    pub async fn session_hidden(
        &self,
        params: SessionParams,
        owner: &str,
    ) -> Answer<Session, NoSession> {
        self.actions.hide_session(&params, owner).await
    }

    pub async fn session_wait(
        &self,
        params: SessionParams,
        owner: &str,
    ) -> Answer<Session, NoSession> {
        self.actions.wait_session(&params, owner).await
    }

    pub async fn history_query(&self, params: QueryParams, owner: &str) -> Answer<History, NoPage> {
        let collapse = self.settings.collapse_self_echoes()?;
        // The lock orders clock observations with the snapshots they label: the page
        // carries its own revision. A search takes long, and must not keep every other
        // observation waiting. So its page is labelled afterwards, if it is still true.
        if !params.query.trim().is_empty() {
            for _ in 0..UNLOCKED_TRIES {
                let page = self.actions.query(params.clone(), collapse, owner).await?;
                if let Some(seal) = self.seal_if_current(page.revision()).await? {
                    return Ok(page.sealed(seal));
                }
            }
        }
        let mut clock = self.history.lock().await;
        let page = self.actions.query(params, collapse, owner).await?;
        let seal = self.seal(&mut clock, page.revision());
        Ok(page.sealed(seal))
    }

    pub async fn history_search(
        &self,
        params: SearchParams,
        owner: &str,
    ) -> Answer<Search, NoPage> {
        let collapse = self.settings.collapse_self_echoes()?;
        let (generation, offset) = (params.generation, params.offset);
        let search = async || self.actions.search(params.clone(), collapse, owner).await;
        let sealed = |page: crate::model::SearchPage, seal| Search {
            generation,
            revision: page.revision,
            offset,
            entries: page.entries,
            current: page.current,
            found: page.found,
            searched: page.searched,
            entries_total: page.entries_total,
            complete: page.complete,
            seal,
        };
        // As above. The search goes on meanwhile, so another try costs little.
        for _ in 0..UNLOCKED_TRIES {
            let page = search().await?;
            if let Some(seal) = self.seal_if_current(page.revision).await? {
                return Ok(sealed(page, seal));
            }
        }
        let mut clock = self.history.lock().await;
        let page = search().await?;
        let seal = self.seal(&mut clock, page.revision);
        Ok(sealed(page, seal))
    }

    pub async fn history_revision(&self) -> Answer<HistoryRevision, NoHistory> {
        Ok(self.observe_history().await?)
    }

    pub async fn details(&self, params: EntryParams) -> Answer<EntryDetails, NoEntry> {
        self.actions.details(params).await
    }

    pub async fn thumbnail(&self, params: ThumbnailParams) -> Answer<EntryThumbnail, NoThumbnail> {
        self.actions.thumbnail(params).await
    }

    pub async fn action(
        &self,
        params: ActionParams,
        owner: &str,
    ) -> Answer<OperationResult, NotActed> {
        let goes_on = params.action == EntryAction::Annotate;
        let _reservation = goes_on.then(|| self.reserve(owner)).transpose()?;
        let limit = self.max_entry_bytes()?;
        let result = self.actions.action(params, limit, owner).await?;
        Ok(self.settle(result, owner))
    }

    pub async fn delete_entries(
        &self,
        params: DeleteEntriesParams,
    ) -> Answer<OperationResult, NotDeleted> {
        self.max_entry_bytes()?;
        self.actions.delete_entries(params).await
    }

    pub async fn edit_begin(&self, params: EntryParams, owner: &str) -> Answer<Edit, NotEditable> {
        self.max_entry_bytes()?;
        self.actions.begin_edit(params, owner).await
    }

    pub async fn edit_commit(
        &self,
        params: EditCommitParams,
        owner: &str,
    ) -> Answer<Committed, NotSaved> {
        let limit = self.max_entry_bytes()?;
        self.actions.commit_edit(params, limit, owner).await
    }

    pub async fn edit_cancel(&self, params: EditCancelParams, owner: &str) -> bool {
        self.actions.cancel_edit(&params, owner).await
    }

    pub async fn set_paused(&self, params: PauseParams) -> Answer<Capture, NotSwitched> {
        let PauseParams {
            paused,
            private_mode,
        } = params;
        Ok(self.settings.set_paused(paused, private_mode).await?)
    }

    pub async fn screenshot(&self, params: ScreenshotRegion) -> Answer<OperationResult, Never> {
        let limit = self.max_entry_bytes()?;
        self.actions.capture_screenshot(params, limit).await
    }

    pub async fn interactive(
        &self,
        params: InteractiveScreenshot,
        owner: &str,
    ) -> Answer<OperationResult, NoScreenshot> {
        let _reservation = self.reserve(owner)?;
        let limit = self.max_entry_bytes()?;
        let result = self.actions.interactive_screenshot(params, limit).await?;
        Ok(self.settle(result, owner))
    }

    pub async fn publish(&self, params: PublishParams) -> Answer<OperationResult, NotPublished> {
        let limit = self.max_entry_bytes()?;
        self.actions.publish(params, limit).await
    }

    pub async fn publish_text(
        &self,
        params: PublishTextParams,
    ) -> Answer<OperationResult, NotPublished> {
        let limit = self.max_entry_bytes()?;
        self.actions.publish_text(params, limit).await
    }

    pub async fn publish_sensitive(
        &self,
        params: SensitiveTextParams,
    ) -> Answer<OperationResult, Never> {
        self.actions.publish_sensitive(params).await
    }

    pub async fn publish_files(
        &self,
        params: FileSelection,
    ) -> Answer<OperationResult, NotPublished> {
        let limit = self.max_entry_bytes()?;
        self.actions.publish_files(params, limit).await
    }

    pub async fn get_settings(&self) -> Answer<Settings, Never> {
        let _ = self.settings.refresh_capture().await;
        let limits = self.settings.limits().await?;
        Ok(Settings {
            history: limits.settings,
            excess: limits.excess,
            error: limits.error,
            capture: self.settings.capture_state()?,
            load_error: self.settings.load_error(),
        })
    }

    pub async fn update_settings(
        &self,
        params: SettingsUpdate,
    ) -> Answer<UpdatedSettings, NotUpdated> {
        actions::validate_settings(&params)?;
        Ok(self.settings.update(params).await?)
    }

    pub async fn wipe_prepare(&self, owner: &str) -> Challenge {
        let id = format!("challenge-{}", Uuid::new_v4());
        let owner = owner.to_owned();
        let expires = Instant::now() + CHALLENGE;
        let mut challenges = self.wipe_challenges.lock().await;
        challenges.retain(|_, challenge| challenge.expires > Instant::now());
        challenges.insert(id.clone(), WipeChallenge { owner, expires });
        Challenge {
            id,
            confirmation: clip_api::WIPE.into(),
            expires_in_ms: CHALLENGE.as_secs() * 1000,
        }
    }

    pub async fn wipe_commit(
        &self,
        params: WipeParams,
        owner: &str,
    ) -> Answer<OperationResult, NotWiped> {
        if params.response != clip_api::WIPE {
            let field = field_name!("response");
            let rule = Rule::Form;
            return Err(Invalid { field, rule }.into());
        }
        let challenge = {
            let mut challenges = self.wipe_challenges.lock().await;
            take_owned(&mut challenges, &params.challenge_id, owner)
        };
        let Some(challenge) = challenge.filter(|it| it.expires > Instant::now()) else {
            return Err(Refused::Said(NotWiped::ChallengeOver));
        };
        let capture = match self.settings.quiesce().await {
            Ok(capture) => capture,
            Err(error) => {
                // A daemon that ends has not begun, so the challenge is not used up.
                if error.kind == BackendErrorKind::Stopping {
                    let mut challenges = self.wipe_challenges.lock().await;
                    challenges.insert(params.challenge_id, challenge);
                }
                return Err(error.into());
            }
        };
        self.actions.clear().await;
        let wiped = self.actions.wipe().await;
        // Also if the wipe did not happen, or left something: the person has switched recording
        // on, and what is copied from now on is not what they wanted gone.
        let resumed = capture.resume().await;
        let mut result = wiped.map_err(|error| match &resumed {
            Ok(()) => error,
            Err(stopped) => error.and(&format!(". Capture remains stopped: {stopped}")),
        })?;
        if let Err(error) = resumed {
            // Wipe has committed. Report failed capture recovery separately.
            let stopped = format!("History was wiped; capture remains stopped: {error}");
            result.warning = Some(match result.warning {
                Some(left) => format!("{left}. {stopped}"),
                None => stopped,
            });
        }
        Ok(result)
    }

    pub fn operation_status(&self, id: &str, owner: &str) -> Answer<OperationResult, NoOperation> {
        validate_operation_id(id)?;
        self.operation(id, owner).map_err(Refused::Said)
    }
}

fn validate_operation_id(id: &str) -> Result<(), Invalid> {
    actions::in_length(field_name!("operation_id"), id.len(), 1, 256)
}
