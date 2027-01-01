use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use clip_api::{
    Call, action,
    events::{Data, HistoryChange, OperationData, SessionData},
    methods::{Details, Handler, HistoryQuery, Request, Thumbnail},
    model::{EntryDetails, EntryThumbnail, Operation, OperationResult, Seal, status},
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryParams,
        FileSelection, InteractiveScreenshot, OperationStatusParams, PauseParams,
        PublishTextParams, QueryParams, ScreenshotRegion, SearchParams, SensitiveTextParams,
        SessionParams, SettingsUpdate, WipeParams,
    },
    replies::{
        self, Challenge, CommitReply, Edit, EditCancelled, ErrorCode, HistoryReply, PauseReply,
        Reply, RevisionReply, SearchReply, Session, SettingsReply, UpdatedSettings,
    },
    stream,
};
use serde_json::Value;
use shelllist_daemon_core::CallError;
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

use crate::{
    actions::{self, ApiError, ClipboardService},
    owned::{Owned, lease_owners, release_owned, take_owned},
    settings::SettingsManager,
};

mod history;
mod operations;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod search_tests;

/// How often a search is repeated because the history changed before its page was labelled.
const UNLOCKED_TRIES: usize = 3;

/// An event before a subscription is known.
#[derive(Clone, Debug)]
pub(crate) struct LifecycleEvent {
    pub stream: &'static str,
    pub event: String,
    pub data: Data,
    audience: EventAudience,
}

#[derive(Clone, Debug)]
enum EventAudience {
    Everyone,
    Owner(Option<String>),
}

impl LifecycleEvent {
    fn owned(stream: &'static str, event: &str, data: Data, owner: Option<&str>) -> Self {
        Self {
            stream,
            event: event.into(),
            data,
            audience: EventAudience::Owner(owner.map(str::to_owned)),
        }
    }

    fn operation(operation: Operation, owner: Option<&str>) -> Self {
        let event = operation.result.status.clone();
        let data = Data::Operation(OperationData { operation });
        Self::owned(stream::OPERATION, &event, data, owner)
    }

    fn session(session: Session, owner: Option<&str>) -> Self {
        let nowhere_to_paste = session.state == "active" && !session.target_available;
        let event = if nowhere_to_paste {
            "fallback"
        } else {
            "completed"
        };
        let data = Data::Session(SessionData { session });
        Self::owned(stream::SESSION, event, data, owner)
    }

    fn paused(reply: PauseReply) -> Self {
        Self {
            stream: stream::CAPTURE,
            event: "changed".into(),
            data: Data::Paused(reply),
            audience: EventAudience::Everyone,
        }
    }

    pub(crate) fn visible_to(&self, owner: Option<&str>) -> bool {
        match &self.audience {
            EventAudience::Everyone => true,
            EventAudience::Owner(expected) => expected.as_deref() == owner,
        }
    }
}

struct WipeChallenge {
    owner: Option<String>,
    expires: Instant,
}

impl Owned for WipeChallenge {
    fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }
}

pub struct ApiService {
    epoch: String,
    history: Mutex<history::Clock>,
    wipe_challenges: Mutex<HashMap<String, WipeChallenge>>,
    settings: SettingsManager,
    actions: ClipboardService,
    lifecycle_events: broadcast::Sender<LifecycleEvent>,
    operations: Arc<std::sync::Mutex<operations::Book>>,
}

impl ApiService {
    pub fn new(backend: actions::Backend) -> Self {
        Self::with_settings(backend, SettingsManager::isolated())
    }

    pub(crate) fn with_settings(backend: actions::Backend, settings: SettingsManager) -> Self {
        let (lifecycle_events, _) = broadcast::channel(64);
        Self {
            epoch: Uuid::new_v4().to_string(),
            history: Mutex::new(history::Clock::default()),
            wipe_challenges: Mutex::new(HashMap::new()),
            settings,
            actions: ClipboardService::new(backend),
            lifecycle_events,
            operations: Arc::new(std::sync::Mutex::new(operations::Book::default())),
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

    /// What a caller gets that reads the answer as its type. A field that the type has not is
    /// no question a test could ask.
    #[cfg(test)]
    pub(crate) async fn ask<C: clip_api::Call>(
        &self,
        owner: &str,
        params: &C::Params,
    ) -> Result<C::Result, shelllist_daemon_core::WireError>
    where
        C::Params: serde::Serialize,
        C::Result: serde::de::DeserializeOwned,
    {
        let params = serde_json::to_value(params).unwrap();
        let answer = self.dispatch_owned(C::NAME, params, Some(owner.into()));
        clip_api::read_result::<C>(clip_api::API, &answer.await.to_string())
    }

    pub(crate) async fn stop_capture(&self) -> crate::backend::BackendResult<()> {
        self.settings.stop_capture().await
    }

    pub(crate) fn history_changes(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        self.actions.history_changes()
    }

    pub(crate) async fn history_observation(&self) -> Result<HistoryChange, ApiError> {
        self.observe_history()
            .await
            .map(|(token, seal)| HistoryChange::observed(token.to_string(), seal))
    }

    async fn observe_history(&self) -> Result<(u64, Seal), ApiError> {
        let mut clock = self.history.lock().await;
        let token = match self.actions.change_token().await {
            Ok(token) => token,
            Err(error) => {
                clock.invalidate();
                return Err(error);
            }
        };
        let revision = clock.observe(token)?;
        Ok((token, self.seal(revision)))
    }

    /// The seal of a page of the history at `token`, unless that has changed since.
    async fn seal_if_current(&self, token: u64) -> Result<Option<Seal>, ApiError> {
        let mut clock = self.history.lock().await;
        if self.actions.change_token().await? != token {
            return Ok(None);
        }
        Ok(Some(self.seal(clock.observe(token)?)))
    }

    fn seal(&self, revision: u64) -> Seal {
        Seal {
            epoch: self.epoch.clone(),
            revision,
        }
    }

    pub(crate) fn operation_events(&self) -> actions::OperationEvents {
        self.actions.operation_events()
    }

    pub(crate) fn lifecycle_events(&self) -> broadcast::Receiver<LifecycleEvent> {
        self.lifecycle_events.subscribe()
    }

    pub async fn cancel_operation(&self, operation_id: &str) -> bool {
        self.cancel_operation_owned(operation_id, None).await
    }

    pub async fn cancel_operation_owned(&self, operation_id: &str, owner: Option<&str>) -> bool {
        self.refresh_operations();
        if !self
            .book()
            .records
            .get(operation_id)
            .is_some_and(|record| record.owner.as_deref() == owner && record.active())
        {
            return false;
        }
        // Never hold the ownership lock while waiting for backend cancellation.
        let cancelled = self.actions.cancel(operation_id).await;
        self.refresh_operation(operation_id);
        cancelled
    }

    fn book(&self) -> std::sync::MutexGuard<'_, operations::Book> {
        operations::lock(&self.operations)
    }

    fn track_operation(&self, initial: OperationResult, owner: Option<String>) {
        let mut book = self.book();
        let current = self
            .actions
            .operation_status(&initial.id)
            .ok()
            .flatten()
            .unwrap_or(initial);
        let id = current.id.clone();
        book.register(current, owner);
        self.emit_operation(&book.records[&id]);
    }

    fn emit(&self, event: LifecycleEvent) {
        let _ = self.lifecycle_events.send(event);
    }

    fn emit_operation(&self, record: &operations::Record) {
        self.emit(LifecycleEvent::operation(
            self.recorded(record),
            record.owner.as_deref(),
        ));
    }

    fn recorded(&self, record: &operations::Record) -> Operation {
        Operation {
            result: record.operation.clone(),
            publication: self.seal(record.revision),
        }
    }

    /// The answer to a method that acted. What only started is tracked, and tells of its
    /// end itself; the rest is told now, and to `further` too: the capture stream for a
    /// screenshot, the session stream for a paste.
    fn settle(
        &self,
        result: OperationResult,
        owner: Option<&str>,
        further: Option<&'static str>,
    ) -> Result<Operation, ApiError> {
        if result.status == status::STARTED {
            let id = result.id.clone();
            self.track_operation(result, owner.map(str::to_owned));
            return self.current_operation(&id, owner);
        }
        let operation = Operation {
            result,
            publication: self.seal(1),
        };
        self.emit(LifecycleEvent::operation(operation.clone(), owner));
        if let Some(stream) = further {
            let mut event = LifecycleEvent::operation(operation.clone(), owner);
            event.stream = stream;
            if stream == stream::CAPTURE {
                event.event = "changed".into();
            }
            self.emit(event);
        }
        Ok(operation)
    }

    fn current_operation(&self, id: &str, owner: Option<&str>) -> Result<Operation, ApiError> {
        if id.is_empty() || id.len() > 256 {
            return Err(ApiError::validation("Invalid operation identity"));
        }
        self.refresh_operation(id);
        let mut book = self.book();
        book.prune();
        book.records
            .get(id)
            .filter(|record| record.owner.as_deref() == owner)
            .map(|record| self.recorded(record))
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::OperationUnknown,
                    "Operation outcome is unknown or expired; do not replay",
                )
            })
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
                OperationResult::with_id(
                    id.into(),
                    &record.operation.action,
                    status::UNKNOWN,
                    "Operation outcome is unavailable; do not replay",
                )
            }
            None => return,
        };
        if record.operation != current {
            record.operation = current;
            record.revision += 1;
            record.updated = Instant::now();
            self.emit_operation(record);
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

    pub async fn publish_selection(&self, mime: &str, bytes: Vec<u8>) -> Value {
        self.publish_selection_owned(mime, bytes, None).await
    }

    /// The D-Bus method `Publish`. It answers like `clipboard.selection.publishText`.
    pub(crate) async fn publish_selection_owned(
        &self,
        mime: &str,
        bytes: Vec<u8>,
        owner: Option<&str>,
    ) -> Value {
        const METHOD: &str = "clipboard.selection.publish";
        tracing::debug!(method = METHOD, "clip-api request started");
        let result = async {
            let limit = self.max_entry_bytes()?;
            let result = self.actions.publish(mime, bytes, limit).await?;
            let operation = self.settle(result, owner, None)?;
            Ok(Reply::Operation { operation })
        };
        finish_request(METHOD, result.await)
    }

    pub async fn dispatch(&self, method: &str, params: Value) -> Value {
        self.dispatch_owned(method, params, None).await
    }

    pub async fn dispatch_owned(
        &self,
        method: &str,
        params: Value,
        owner: Option<String>,
    ) -> Value {
        tracing::debug!(%method, "clip-api request started");
        let result = self.dispatch_admitted(method, params, owner).await;
        finish_request(method, result)
    }

    async fn dispatch_admitted(
        &self,
        method: &str,
        params: Value,
        owner: Option<String>,
    ) -> Result<Reply, ApiError> {
        self.refresh_operations();
        // Held until the started operation is tracked.
        let _reservation = operations::may_start(method, &params)
            .then(|| operations::Book::reserve(&self.operations, owner.as_deref()))
            .transpose()?;
        // These say that the daemon is stopping before what is wrong with the parameters.
        let entry_effect = method.starts_with("clipboard.entry.")
            && ![Details::NAME, Thumbnail::NAME].contains(&method);
        if entry_effect || method == HistoryQuery::NAME {
            self.max_entry_bytes()?;
        }
        let request = Request::decode(method, params).map_err(|error| match error {
            CallError::UnknownMethod => {
                ApiError::new(ErrorCode::UnsupportedMethod, unsupported(method))
            }
            CallError::Params(error) => ApiError::validation(error.to_string()),
        })?;
        request.dispatch(self, owner).await
    }

    /// Revoke authority and request cancellation. Committing work retains its
    /// actual outcome; disconnect is never evidence of rollback or completion.
    pub(crate) async fn release_owner(&self, owner: &str) {
        self.actions.release_owner(owner).await;
        let ids: Vec<_> = self
            .book()
            .records
            .iter()
            .filter(|(_, record)| record.active() && record.owner.as_deref() == Some(owner))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.actions.cancel(&id).await;
            self.refresh_operation(&id);
        }
        release_owned(&mut *self.wipe_challenges.lock().await, owner);
    }

    pub(crate) async fn resource_owners(&self) -> std::collections::HashSet<String> {
        let mut owners: std::collections::HashSet<_> =
            self.actions.owners().await.into_iter().collect();
        owners.extend(
            self.book()
                .records
                .values()
                .filter(|record| record.active())
                .filter_map(|record| record.owner.clone()),
        );
        let mut challenges = self.wipe_challenges.lock().await;
        challenges.retain(|_, challenge| challenge.expires > Instant::now());
        owners.extend(lease_owners(&challenges));
        owners
    }

    fn max_entry_bytes(&self) -> Result<u64, ApiError> {
        self.settings.max_entry_bytes().map_err(settings_error)
    }

    fn collapse_self_echoes(&self) -> Result<bool, ApiError> {
        self.settings.collapse_self_echoes().map_err(settings_error)
    }
}

impl Handler for ApiService {
    type Error = ApiError;

    async fn session_begin(&self, _: Value, owner: Option<String>) -> Result<Session, ApiError> {
        let session = self.actions.begin_session(owner.as_deref()).await;
        self.emit(LifecycleEvent::session(session.clone(), owner.as_deref()));
        Ok(session)
    }

    async fn session_end(
        &self,
        params: SessionParams,
        owner: Option<String>,
    ) -> Result<Session, ApiError> {
        let session = self.actions.end_session(&params, owner.as_deref()).await;
        self.emit(LifecycleEvent::session(session.clone(), owner.as_deref()));
        Ok(session)
    }

    async fn session_hidden(
        &self,
        params: SessionParams,
        owner: Option<String>,
    ) -> Result<Session, ApiError> {
        let session = self.actions.hide_session(&params, owner.as_deref()).await?;
        self.emit(LifecycleEvent::session(session.clone(), owner.as_deref()));
        Ok(session)
    }

    async fn session_wait(
        &self,
        params: SessionParams,
        owner: Option<String>,
    ) -> Result<Session, ApiError> {
        self.actions.wait_session(&params, owner.as_deref()).await
    }

    async fn history_query(
        &self,
        params: QueryParams,
        owner: Option<String>,
    ) -> Result<HistoryReply, ApiError> {
        let collapse = self.collapse_self_echoes()?;
        // The lock orders clock observations with the snapshots they label: the page
        // carries its own revision. A search takes long, and must not keep every other
        // observation waiting. So its page is labelled afterwards, if it is still true.
        if !params.query.trim().is_empty() {
            for _ in 0..UNLOCKED_TRIES {
                let history = self
                    .actions
                    .query(params.clone(), collapse, owner.as_deref())
                    .await?;
                if let Some(seal) = self.seal_if_current(history.revision).await? {
                    return Ok(HistoryReply { history, seal });
                }
            }
        }
        let mut clock = self.history.lock().await;
        let history = self
            .actions
            .query(params, collapse, owner.as_deref())
            .await?;
        let seal = self.seal(clock.observe(history.revision)?);
        Ok(HistoryReply { history, seal })
    }

    async fn history_search(
        &self,
        params: SearchParams,
        owner: Option<String>,
    ) -> Result<SearchReply, ApiError> {
        let collapse = self.collapse_self_echoes()?;
        let search = async || {
            self.actions
                .search(params.clone(), collapse, owner.as_deref())
                .await
        };
        // As above. The search goes on meanwhile, so another try costs little.
        for _ in 0..UNLOCKED_TRIES {
            let search = search().await?;
            if let Some(seal) = self.seal_if_current(search.revision).await? {
                return Ok(SearchReply { search, seal });
            }
        }
        let mut clock = self.history.lock().await;
        let search = search().await?;
        let seal = self.seal(clock.observe(search.revision)?);
        Ok(SearchReply { search, seal })
    }

    async fn history_revision(
        &self,
        _: Value,
        _: Option<String>,
    ) -> Result<RevisionReply, ApiError> {
        let (revision, seal) = self.observe_history().await?;
        Ok(RevisionReply {
            revision,
            snapshot_revision: revision.to_string(),
            seal,
        })
    }

    async fn details(
        &self,
        params: EntryParams,
        _: Option<String>,
    ) -> Result<EntryDetails, ApiError> {
        self.actions
            .details(&params.entry_id, params.revision)
            .await
    }

    async fn thumbnail(
        &self,
        params: EntryParams,
        _: Option<String>,
    ) -> Result<EntryThumbnail, ApiError> {
        self.actions.thumbnail(params).await
    }

    async fn action(
        &self,
        params: ActionParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let limit = self.max_entry_bytes()?;
        let result = self.actions.action(params, limit, owner.as_deref()).await?;
        let pastes = [action::PASTE, action::IMAGE_AS_FILE].contains(&result.action.as_str());
        self.settle(result, owner.as_deref(), pastes.then_some(stream::SESSION))
    }

    async fn delete_entries(
        &self,
        params: DeleteEntriesParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let result = self.actions.delete_entries(params).await?;
        self.settle(result, owner.as_deref(), None)
    }

    async fn edit_begin(
        &self,
        params: EntryParams,
        owner: Option<String>,
    ) -> Result<Edit, ApiError> {
        self.actions.begin_edit(params, owner.as_deref()).await
    }

    async fn edit_commit(
        &self,
        params: EditCommitParams,
        owner: Option<String>,
    ) -> Result<CommitReply, ApiError> {
        let limit = self.max_entry_bytes()?;
        self.actions
            .commit_edit(params, limit, owner.as_deref())
            .await
    }

    async fn edit_cancel(
        &self,
        params: EditCancelParams,
        owner: Option<String>,
    ) -> Result<EditCancelled, ApiError> {
        Ok(self.actions.cancel_edit(params, owner.as_deref()).await)
    }

    async fn set_paused(
        &self,
        params: PauseParams,
        _: Option<String>,
    ) -> Result<PauseReply, ApiError> {
        let capture = self
            .settings
            .set_paused(params.paused, params.private_mode)
            .await
            .map_err(settings_error)?;
        let reply = PauseReply { capture };
        self.emit(LifecycleEvent::paused(reply));
        Ok(reply)
    }

    async fn screenshot(
        &self,
        params: ScreenshotRegion,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let limit = self.max_entry_bytes()?;
        let result = self.actions.capture_screenshot(params, limit).await?;
        self.settle(result, owner.as_deref(), Some(stream::CAPTURE))
    }

    async fn interactive(
        &self,
        params: InteractiveScreenshot,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let limit = self.max_entry_bytes()?;
        let result = self.actions.interactive_screenshot(params, limit).await?;
        self.settle(result, owner.as_deref(), None)
    }

    async fn publish_text(
        &self,
        params: PublishTextParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let limit = self.max_entry_bytes()?;
        let result = self.actions.publish_text(params, limit).await?;
        self.settle(result, owner.as_deref(), None)
    }

    async fn publish_sensitive(
        &self,
        params: SensitiveTextParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let result = self.actions.publish_sensitive(params).await?;
        self.settle(result, owner.as_deref(), None)
    }

    async fn publish_files(
        &self,
        params: FileSelection,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        let limit = self.max_entry_bytes()?;
        let result = self.actions.publish_files(params, limit).await?;
        self.settle(result, owner.as_deref(), None)
    }

    async fn get_settings(&self, _: Value, _: Option<String>) -> Result<SettingsReply, ApiError> {
        let _ = self.settings.refresh_capture().await;
        let limits = self.settings.limits().await.map_err(settings_error)?;
        Ok(SettingsReply {
            settings: limits.settings,
            excess: limits.excess,
            error: limits.error,
            capture: self.settings.capture_state().map_err(settings_error)?,
            load_error: self.settings.load_error(),
        })
    }

    async fn update_settings(
        &self,
        params: SettingsUpdate,
        _: Option<String>,
    ) -> Result<UpdatedSettings, ApiError> {
        self.settings.update(params).await.map_err(settings_error)
    }

    async fn wipe_prepare(&self, _: Value, owner: Option<String>) -> Result<Challenge, ApiError> {
        let id = format!("challenge-{}", Uuid::new_v4());
        let expires = Instant::now() + Duration::from_secs(30);
        let mut challenges = self.wipe_challenges.lock().await;
        challenges.retain(|_, challenge| challenge.expires > Instant::now());
        challenges.insert(id.clone(), WipeChallenge { owner, expires });
        Ok(Challenge {
            id,
            confirmation: clip_api::WIPE.into(),
            expires_in_ms: 30_000,
        })
    }

    async fn wipe_commit(
        &self,
        params: WipeParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        if params.response != clip_api::WIPE {
            return Err(ApiError::validation("wipe confirmation must be WIPE"));
        }
        let challenge = {
            let mut challenges = self.wipe_challenges.lock().await;
            take_owned(&mut challenges, &params.challenge_id, owner.as_deref()).ok_or_else(
                || {
                    ApiError::new(
                        ErrorCode::StaleAction,
                        "wipe challenge is unknown or already used",
                    )
                },
            )?
        };
        if challenge.expires <= Instant::now() {
            return Err(ApiError::new(
                ErrorCode::StaleAction,
                "wipe challenge expired",
            ));
        }
        let capture = self.settings.quiesce().await.map_err(settings_error)?;
        self.actions.clear().await;
        let wiped = self.actions.wipe().await;
        // Also if the wipe did not happen, or left something: the person has switched recording
        // on, and what is copied from now on is not what they wanted gone.
        let resumed = capture.resume().await;
        let mut result = wiped.map_err(|mut error| {
            if let Err(stopped) = &resumed {
                error.message += &format!(". Capture remains stopped: {stopped}");
            }
            error
        })?;
        if let Err(error) = resumed {
            // Wipe has committed. Report failed capture recovery separately.
            let stopped = format!("History was wiped; capture remains stopped: {error}");
            result.warning = Some(match result.warning {
                Some(left) => format!("{left}. {stopped}"),
                None => stopped,
            });
        }
        self.settle(result, owner.as_deref(), None)
    }

    async fn operation_status(
        &self,
        params: OperationStatusParams,
        owner: Option<String>,
    ) -> Result<Operation, ApiError> {
        self.current_operation(&params.operation_id, owner.as_deref())
    }
}

fn unsupported(method: &str) -> String {
    let group = [
        ("clipboard.entry.", "entry"),
        ("clipboard.session.", "session"),
        ("clipboard.history.wipe.", "wipe"),
    ];
    match group.iter().find(|(prefix, _)| method.starts_with(prefix)) {
        Some((_, group)) => format!("Unsupported {group} method"),
        None => format!("Unsupported clip-api method: {method}"),
    }
}

/// A refusal of the store keeps its code: to be asked again, or that there is no history.
fn settings_error(error: crate::backend::BackendError) -> ApiError {
    use crate::backend::BackendErrorKind::{Busy, Damaged, Unavailable};
    match error.kind {
        Unavailable | Busy | Damaged => error.into(),
        _ => ApiError::new(ErrorCode::SettingsError, error.to_string()),
    }
}

fn finish_request(method: &str, result: Result<Reply, ApiError>) -> Value {
    match result {
        Ok(reply) => replies::success(reply),
        Err(error) => {
            tracing::warn!(%method, code = %error.code.as_str(), "clip-api request failed");
            replies::error(error.code, error.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ApiService;
    use crate::{backend::ClipboardBackend, history::HistoryBackend};
    use std::{sync::Arc, time::Duration};
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn wipe_challenges_are_owner_scoped_single_use_and_released() {
        use serde_json::json;
        let settings = crate::settings::SettingsManager::isolated();
        // Explicit unsatisfied active intent, without reading or writing host
        // preferences. Fresh startup now correctly defaults to paused.
        assert!(settings.set_paused(false, false).await.is_err());
        let api =
            ApiService::with_settings(Arc::new(crate::fake::FakeBackend::default()), settings);
        let owner = Some(":1.1".to_owned());
        let prepared = api
            .dispatch_owned("clipboard.history.wipe.prepare", json!({}), owner.clone())
            .await;
        let id = prepared["data"]["challenge"]["id"].as_str().unwrap();
        let params = || json!({"challenge_id":id, "response":"WIPE"});
        for foreign in [None, Some(":1.2".to_owned())] {
            let result = api
                .dispatch_owned("clipboard.history.wipe.commit", params(), foreign)
                .await;
            assert_eq!(result["error"]["code"], "stale-action");
            assert!(api.wipe_challenges.lock().await.contains_key(id));
        }
        let result = api
            .dispatch_owned("clipboard.history.wipe.commit", params(), owner.clone())
            .await;
        // Unavailable capture can acknowledge pause, but cannot resume. Only
        // the empty fake history is wiped; no host capture or storage is used.
        assert_eq!(result["ok"], true);
        assert!(result["data"]["operation"]["warning"].is_string());
        assert!(!api.wipe_challenges.lock().await.contains_key(id));
        assert_eq!(
            api.dispatch_owned("clipboard.history.wipe.commit", params(), owner.clone())
                .await["error"]["code"],
            "stale-action"
        );
        for other in [owner.clone(), Some(":1.2".into()), None] {
            api.dispatch_owned("clipboard.history.wipe.prepare", json!({}), other)
                .await;
        }
        api.release_owner(":1.1").await;
        assert_eq!(api.wipe_challenges.lock().await.len(), 2);
        assert_eq!(api.resource_owners().await, [":1.2".to_owned()].into());
    }

    #[test]
    fn lifecycle_receipts_are_private_but_capture_configuration_remains_shared() {
        use super::LifecycleEvent;
        use clip_api::{model, replies, stream};
        let operation = model::Operation {
            result: crate::model::completed("paste", "Copied"),
            publication: model::Seal {
                epoch: "epoch".into(),
                revision: 1,
            },
        };
        let session = |state: &'static str, target_available| replies::Session {
            id: "private-session".into(),
            target_available,
            paste_mode: "copy-paste".into(),
            expires_in_ms: 1,
            state: state.into(),
        };
        for owner in [None, Some(":1.1")] {
            for (event, name) in [
                (
                    LifecycleEvent::session(session("active", true), owner),
                    "completed",
                ),
                (
                    LifecycleEvent::session(session("active", false), owner),
                    "fallback",
                ),
                (
                    LifecycleEvent::session(session("hidden", false), owner),
                    "completed",
                ),
                (
                    LifecycleEvent::session(session("ended", false), owner),
                    "completed",
                ),
                (
                    LifecycleEvent::operation(operation.clone(), owner),
                    "completed",
                ),
            ] {
                assert_eq!(event.event, name);
                assert!(event.visible_to(owner));
                assert!(!event.visible_to(Some(":1.2")));
                assert_eq!(event.visible_to(None), owner.is_none());
            }
            // The screenshot and the paste go to a second stream, and are as private there.
            let api = ApiService::new(Arc::new(crate::fake::FakeBackend::default()));
            for (further, name) in [(stream::CAPTURE, "changed"), (stream::SESSION, "completed")] {
                let mut events = api.lifecycle_events();
                api.settle(operation.result.clone(), owner, Some(further))
                    .unwrap();
                for (stream, name) in [(stream::OPERATION, "completed"), (further, name)] {
                    let event = events.try_recv().unwrap();
                    assert_eq!((event.stream, event.event.as_str()), (stream, name));
                    assert!(event.visible_to(owner));
                    assert!(!event.visible_to(Some(":1.2")));
                    assert_eq!(event.visible_to(None), owner.is_none());
                }
                assert!(events.try_recv().is_err());
            }
        }
        let configuration = LifecycleEvent::paused(replies::PauseReply {
            capture: replies::Capture {
                paused: true,
                private_mode: false,
            },
        });
        assert!(configuration.visible_to(Some(":1.2")));
        assert!(configuration.visible_to(None));
    }

    #[tokio::test]
    async fn asynchronous_receipts_and_release_are_owned_even_after_early_completion() {
        let backend = Arc::new(HistoryBackend::default());
        let api = Arc::new(ApiService::new(backend.clone()));
        let mut receipts = api.lifecycle_events();
        let raw = api.operation_events();
        let watched = api.clone();
        let observer = tokio::spawn(async move { watched.observe_operations(raw).await });
        let (finish_a, wait_a) = oneshot::channel();
        let (_finish_b, wait_b) = oneshot::channel();
        let a = backend.test_operation(wait_a).unwrap();
        let b = backend.test_operation(wait_b).unwrap();
        finish_a.send(true).unwrap();
        // Force terminal-before-registration, without relying on broadcast delivery.
        crate::fake::until_inactive(backend.as_ref(), &a.id).await;
        api.track_operation(a.clone(), Some(":1.a".into()));
        api.track_operation(b.clone(), Some(":1.b".into()));
        let first = receipts.recv().await.unwrap();
        assert_eq!(first.event, "completed");
        assert!(first.visible_to(Some(":1.a")));
        assert!(!first.visible_to(Some(":1.b")));
        assert!(!first.visible_to(None));
        let second = receipts.recv().await.unwrap();
        assert!(second.visible_to(Some(":1.b")));
        api.release_owner(":1.a").await;
        assert!(backend.active_operations().unwrap().contains(&b.id));
        api.release_owner(":1.b").await;
        assert!(!backend.active_operations().unwrap().contains(&b.id));
        let cancelled = receipts.recv().await.unwrap();
        assert_eq!(cancelled.event, "cancelled");
        assert!(!cancelled.visible_to(Some(":1.a")));
        // Loss can precede registration. The transport's post-dispatch cleanup
        // must also cancel that newly accepted work, without a permanent tombstone.
        let (_finish, waiting) = oneshot::channel();
        let late = backend.test_operation(waiting).unwrap();
        api.track_operation(late.clone(), Some(":1.a".into()));
        api.release_owner(":1.a").await;
        assert!(!backend.active_operations().unwrap().contains(&late.id));
        observer.abort();
        let _ = observer.await;
    }

    #[tokio::test]
    async fn ownership_tracks_live_jobs_without_relying_on_event_delivery() {
        let backend = Arc::new(HistoryBackend::default());
        let api = ApiService::new(backend.clone());
        for early in [false, true] {
            for success in [false, true] {
                let mut events = backend.operation_events();
                let (finish, finished) = oneshot::channel();
                let operation = backend.test_operation(finished).unwrap();
                assert_eq!(events.recv().await.unwrap().status, "started");
                if !early {
                    api.track_operation(operation.clone(), Some(":1.1".into()));
                    assert!(api.operations.lock().unwrap().records[&operation.id].active());
                }
                finish.send(success).unwrap();
                let terminal = tokio::time::timeout(Duration::from_secs(2), events.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    terminal.status,
                    if success { "completed" } else { "failed" }
                );
                // No API event observer: the snapshot also covers lost/lagged events.
                if early {
                    api.track_operation(operation.clone(), Some(":1.1".into()));
                }
                api.refresh_operations();
                let book = api.operations.lock().unwrap();
                let record = &book.records[&operation.id];
                assert_eq!(record.operation, terminal);
                assert!(!record.active());
            }
        }
        for owner in [None, Some(":1.1")] {
            let (_finish, finished) = oneshot::channel();
            let operation = backend.test_operation(finished).unwrap();
            // Missing records are never equivalent to explicitly unowned jobs.
            assert!(!api.cancel_operation(&operation.id).await);
            assert!(backend.active_operations().unwrap().contains(&operation.id));
            api.track_operation(operation.clone(), owner.map(str::to_owned));
            assert!(
                !api.cancel_operation_owned(&operation.id, Some(":1.2"))
                    .await
            );
            assert!(api.cancel_operation_owned(&operation.id, owner).await);
            assert!(!api.cancel_operation_owned(&operation.id, owner).await);
            assert_eq!(
                api.operations.lock().unwrap().records[&operation.id]
                    .operation
                    .status,
                "cancelled"
            );
        }
    }
}
