use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use clip_api::{
    MAX_DELETE_ENTRIES, MAX_TEXT_BYTES, action,
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryParams,
        PublishTextParams, QueryParams, SearchParams, SensitiveTextParams, SessionParams,
    },
    replies::{
        CommitReply, Edit, EditCancelled, ErrorCode, History, Next, Paste, Publication, Search,
        Session,
    },
};
use tokio::{process::Command, sync::Mutex};
use url::Url;
use uuid::Uuid;

use crate::{
    backend::{
        BackendError, BackendErrorKind, BackendMutation, ClipboardBackend, EntryTarget,
        FileSelection, HistoryQuery, InteractiveScreenshot, MAX_QUERY_BYTES, MAX_QUERY_LIMIT,
        ScreenshotRegion, invalid_data as invalid, valid_dimensions, validate_files,
    },
    model::{
        EntryDetails, EntryKind, EntryThumbnail, FilePreview, OperationResult, SearchRequest,
        status,
    },
    owned::{Owned, lease_owners, release_owned, take_owned},
    session::SessionManager,
};

pub type Backend = Arc<dyn ClipboardBackend>;
pub(crate) type OperationEvents = tokio::sync::broadcast::Receiver<OperationResult>;

#[derive(Debug, Clone)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ValidationError, message)
    }
}

impl From<BackendError> for ApiError {
    fn from(error: BackendError) -> Self {
        Self::new(error.kind.code(), error.to_string())
    }
}

pub(crate) struct ClipboardService {
    backend: Backend,
    edits: Mutex<HashMap<String, EditLease>>,
    sessions: SessionManager,
    history_search: crate::history_search::HistorySearch,
}

impl ClipboardService {
    pub fn new(backend: Backend) -> Self {
        Self {
            backend,
            edits: Mutex::new(HashMap::new()),
            sessions: SessionManager::default(),
            history_search: Default::default(),
        }
    }

    pub async fn delete_entries(
        &self,
        request: DeleteEntriesParams,
    ) -> Result<OperationResult, ApiError> {
        validate_delete_targets(&request.entries)?;
        Ok(self.backend.remove_many(&request.entries).await?)
    }

    pub async fn begin_session(&self, owner: Option<&str>) -> Session {
        self.sessions.begin(owner).await
    }

    pub async fn end_session(&self, params: &SessionParams, owner: Option<&str>) -> Session {
        self.sessions.end(&params.session_id, owner).await
    }

    pub async fn wait_session(
        &self,
        params: &SessionParams,
        owner: Option<&str>,
    ) -> Result<Session, ApiError> {
        let waited = self.sessions.wait(&params.session_id, owner).await;
        waited.map_err(stale_target)
    }

    pub async fn hide_session(
        &self,
        params: &SessionParams,
        owner: Option<&str>,
    ) -> Result<Session, ApiError> {
        let hidden = self.sessions.hidden(&params.session_id, owner).await;
        hidden.map_err(stale_target)
    }

    pub(crate) async fn query(
        &self,
        params: QueryParams,
        collapse_self_echoes: bool,
        owner: Option<&str>,
    ) -> Result<History, ApiError> {
        validate_query(&params.query, params.limit)?;
        let question = self
            .history_search
            .question(&params.query, params.generation);
        let further = params.offset > 0 || params.cursor.is_some();
        if params.cursor_mode {
            if params.offset != 0 {
                return Err(ApiError::validation(
                    "Use next_cursor, not offsets, in cursor mode",
                ));
            }
            let page =
                self.history_search
                    .query(&self.backend, params, owner, collapse_self_echoes);
            return self
                .history_search
                .newest(owner, question, further, page)
                .await;
        }
        if params.cursor.is_some() {
            return Err(ApiError::validation("A cursor requires cursor mode"));
        }
        let page = self.backend.query(HistoryQuery {
            query: params.query,
            generation: params.generation,
            offset: params.offset,
            limit: params.limit,
            collapse_self_echoes,
        });
        let page = async { Ok(page.await?) };
        let page = self
            .history_search
            .newest(owner, question, further, page)
            .await?;
        Ok(History {
            total: page.total,
            revision: page.revision,
            snapshot_revision: page.revision.to_string(),
            generation: page.generation,
            current: page.current,
            entries: page.entries,
            has_more: page.has_more,
            next: Next::Offset {
                next_offset: page.next_offset,
            },
        })
    }

    pub(crate) async fn search(
        &self,
        params: SearchParams,
        collapse_self_echoes: bool,
        owner: Option<&str>,
    ) -> Result<Search, ApiError> {
        validate_query(&params.query, params.limit)?;
        let page = self.backend.search(SearchRequest {
            owner: owner.map(str::to_owned),
            query: HistoryQuery {
                query: params.query,
                generation: params.generation,
                offset: params.offset,
                limit: params.limit,
                collapse_self_echoes,
            },
        });
        let page = page.await?;
        let snapshot_revision = page.revision.to_string();
        if params
            .snapshot_revision
            .is_some_and(|before| before != snapshot_revision)
        {
            return Err(ApiError::new(
                ErrorCode::StaleCursor,
                "Clipboard history changed; read the search from its first page",
            ));
        }
        Ok(Search {
            generation: params.generation,
            revision: page.revision,
            snapshot_revision,
            offset: params.offset,
            entries: page.entries,
            current: page.current,
            found: page.found,
            searched: page.searched,
            entries_total: page.entries_total,
            complete: page.complete,
        })
    }

    pub(crate) async fn details(
        &self,
        entry_id: &str,
        revision: Option<u64>,
    ) -> Result<EntryDetails, ApiError> {
        validate_entry_id(entry_id)?;
        let details = self.backend.details(entry_id, MAX_TEXT_BYTES).await?;
        validate_revision(revision, details.entry.revision)?;
        Ok(details)
    }

    pub(crate) async fn thumbnail(&self, params: EntryParams) -> Result<EntryThumbnail, ApiError> {
        validate_entry_id(&params.entry_id)?;
        Ok(self
            .backend
            .thumbnail(
                &params.entry_id,
                params.revision,
                params.edge.unwrap_or(512),
            )
            .await?)
    }

    pub(crate) async fn interactive_screenshot(
        &self,
        request: InteractiveScreenshot,
        max_entry_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        Ok(self
            .backend
            .interactive_screenshot(request, max_entry_bytes)
            .await?)
    }

    pub(crate) async fn capture_screenshot(
        &self,
        region: ScreenshotRegion,
        max_entry_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        if !valid_dimensions(region.width, region.height) {
            return Err(ApiError::validation(
                "screenshot dimensions exceed the 16384-pixel edge or 32-megapixel limit",
            ));
        }
        Ok(self
            .backend
            .capture_screenshot(region, max_entry_bytes)
            .await?)
    }

    pub(crate) async fn publish(
        &self,
        mime: &str,
        bytes: Vec<u8>,
        max_entry_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        if bytes.is_empty() {
            return Err(ApiError::validation("clipboard content must not be empty"));
        }
        Ok(self.backend.publish(mime, bytes, max_entry_bytes).await?)
    }

    pub(crate) async fn publish_sensitive(
        &self,
        params: SensitiveTextParams,
    ) -> Result<OperationResult, ApiError> {
        crate::selection::validate_sensitive(params.text.as_bytes(), params.expiry_seconds)
            .map_err(ApiError::validation)?;
        Ok(self
            .backend
            .publish_sensitive(params.text, params.expiry_seconds)
            .await?)
    }

    pub(crate) async fn publish_text(
        &self,
        params: PublishTextParams,
        max_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        self.publish(
            "text/plain;charset=utf-8",
            params.text.into_bytes(),
            max_bytes,
        )
        .await
    }

    pub(crate) async fn publish_files(
        &self,
        params: FileSelection,
        max_entry_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        validate_files(&params).map_err(ApiError::validation)?;
        Ok(self.backend.publish_files(params, max_entry_bytes).await?)
    }

    pub(crate) fn active_operations(&self) -> Result<HashSet<String>, ApiError> {
        Ok(self.backend.active_operations()?)
    }

    pub(crate) fn operation_status(&self, id: &str) -> Result<Option<OperationResult>, ApiError> {
        Ok(self.backend.operation_status(id)?)
    }

    pub(crate) fn operation_events(&self) -> OperationEvents {
        self.backend.operation_events()
    }

    pub(crate) fn history_changes(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        self.backend.history_changes()
    }

    pub(crate) async fn change_token(&self) -> Result<u64, ApiError> {
        Ok(self.backend.change_token().await?)
    }

    pub(crate) async fn wipe(&self) -> Result<OperationResult, ApiError> {
        Ok(self.backend.mutate("", None, BackendMutation::Wipe).await?)
    }

    pub async fn cancel(&self, operation_id: &str) -> bool {
        self.backend
            .cancel_operation(operation_id)
            .await
            .unwrap_or(false)
    }

    pub async fn clear(&self) {
        self.edits.lock().await.clear();
    }

    pub(crate) async fn release_owner(&self, owner: &str) {
        self.backend.end_search(owner);
        self.sessions.release_owner(owner).await;
        release_owned(&mut *self.edits.lock().await, owner);
    }

    /// The open edits. Every use of them drops the expired ones first.
    async fn edits(&self) -> tokio::sync::MutexGuard<'_, HashMap<String, EditLease>> {
        let mut edits = self.edits.lock().await;
        edits.retain(|_, lease| lease.expires > Instant::now());
        edits
    }

    pub(crate) async fn owners(&self) -> Vec<String> {
        let mut owners = self.sessions.owners().await;
        owners.extend(self.backend.search_owners());
        owners.extend(lease_owners(&*self.edits().await));
        owners
    }

    pub(crate) async fn action(
        &self,
        params: ActionParams,
        max_entry_bytes: u64,
        owner: Option<&str>,
    ) -> Result<OperationResult, ApiError> {
        let details = self
            .details(&params.entry_id, Some(params.revision))
            .await?;
        validate_action(&details, &params.action)?;
        match params.action.as_str() {
            action::OPEN_URL => open_url(complete_text(&details)?),
            action::OPEN_FILE => open_file(selected_file(&details, params.file_index)?),
            action::REVEAL_FILE => reveal_file(selected_file(&details, params.file_index)?).await,
            action::PASTE | action::IMAGE_AS_FILE => {
                self.paste(params, max_entry_bytes, owner).await
            }
            _ => self.mutate_entry(params, max_entry_bytes).await,
        }
    }

    async fn mutate_entry(
        &self,
        params: ActionParams,
        max_entry_bytes: u64,
    ) -> Result<OperationResult, ApiError> {
        let mutation = required_mutation(&params.action, max_entry_bytes)?;
        let mut operation = self
            .backend
            .mutate(&params.entry_id, Some(params.revision), mutation)
            .await?;
        operation.action = params.action;
        Ok(operation)
    }

    async fn paste(
        &self,
        params: ActionParams,
        max_entry_bytes: u64,
        owner: Option<&str>,
    ) -> Result<OperationResult, ApiError> {
        let session_id = params
            .session_id
            .clone()
            .ok_or_else(|| ApiError::validation("session_id is required for paste"))?;
        let has_target = self.validate_paste(Some(&session_id), owner).await?;
        let image_as_file = params.action == action::IMAGE_AS_FILE;
        let mut operation = self.mutate_entry(params, max_entry_bytes).await?;
        let has_target = has_target && self.sessions.arm_paste(&session_id, owner).await;
        let (status, message) = paste_feedback(has_target, image_as_file);
        operation.status = status.into();
        operation.message = message.into();
        Ok(operation)
    }

    async fn validate_paste(
        &self,
        session_id: Option<&str>,
        owner: Option<&str>,
    ) -> Result<bool, ApiError> {
        match session_id {
            Some(id) => self
                .sessions
                .validate_paste(id, owner)
                .await
                .map_err(stale_target),
            None => Ok(false),
        }
    }

    pub(crate) async fn begin_edit(
        &self,
        params: EntryParams,
        owner: Option<&str>,
    ) -> Result<Edit, ApiError> {
        let details = self.details(&params.entry_id, params.revision).await?;
        let edit = Edit {
            id: format!("edit-{}", Uuid::new_v4()),
            value: editable_value(&details)?.to_owned(),
            entry_id: details.entry.id,
            revision: details.entry.revision,
            mime: details.entry.mime,
            max_bytes: MAX_TEXT_BYTES,
            expires_in_ms: 60_000,
        };
        self.edits().await.insert(
            edit.id.clone(),
            EditLease {
                owner: owner.map(str::to_owned),
                entry_id: edit.entry_id.clone(),
                revision: edit.revision,
                mime: edit.mime.clone(),
                expires: Instant::now() + Duration::from_secs(60),
            },
        );
        Ok(edit)
    }

    pub(crate) async fn commit_edit(
        &self,
        params: EditCommitParams,
        max_entry_bytes: u64,
        owner: Option<&str>,
    ) -> Result<CommitReply, ApiError> {
        let paste_target = self
            .validate_paste(params.paste_session_id.as_deref(), owner)
            .await?;
        let lease = take_owned(&mut *self.edits().await, &params.edit_id, owner)
            .ok_or_else(|| edit_error("Edit session is unknown or already used"))?;
        let replacement = lease
            .replace(&self.backend, &params.value, max_entry_bytes)
            .await?;
        let paste = match params.paste_session_id {
            Some(session_id) => {
                // A saved edit is not evidence of successful selection publication.
                // Arming does not inject input: the existing hidden handshake owns it.
                let prepared = replacement.selection_published
                    && paste_target
                    && self.sessions.arm_paste(&session_id, owner).await;
                let message = if prepared {
                    "Paste prepared; hide the picker"
                } else if replacement.selection_published {
                    "Text saved and copied; paste manually"
                } else {
                    "Text saved, but clipboard publication failed; paste was not prepared"
                };
                Some(Paste {
                    session_id,
                    prepared,
                    message: message.into(),
                })
            }
            None => None,
        };
        Ok(CommitReply {
            entry: replacement.entry,
            publication: Publication {
                published: replacement.selection_published,
                message: replacement.publication_message,
            },
            paste,
        })
    }

    pub(crate) async fn cancel_edit(
        &self,
        params: EditCancelParams,
        owner: Option<&str>,
    ) -> EditCancelled {
        let cancelled = take_owned(&mut *self.edits().await, &params.edit_id, owner).is_some();
        EditCancelled {
            id: params.edit_id,
            cancelled,
        }
    }
}

struct EditLease {
    owner: Option<String>,
    entry_id: String,
    revision: u64,
    mime: String,
    expires: Instant,
}

impl Owned for EditLease {
    fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }
}

impl EditLease {
    async fn replace(
        self,
        backend: &Backend,
        value: &str,
        max_entry_bytes: u64,
    ) -> Result<crate::model::ReplacementResult, ApiError> {
        if self.expires <= Instant::now() {
            return Err(edit_error("Edit session expired"));
        }
        if value.len() as u64 > (MAX_TEXT_BYTES as u64).min(max_entry_bytes) {
            return Err(edit_error("Edited text exceeds the configured limit"));
        }
        validate_revision(Some(self.revision), backend.revision(&self.entry_id).await?)?;
        Ok(backend
            .replace(&self.entry_id, self.revision, &self.mime, value.as_bytes())
            .await?)
    }
}

fn validate_delete_targets(entries: &[EntryTarget]) -> Result<(), ApiError> {
    if !(1..=MAX_DELETE_ENTRIES).contains(&entries.len()) {
        return Err(ApiError::validation(
            "entries must contain between 1 and 5000 clipboard entries",
        ));
    }
    let mut unique_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        validate_entry_id(&entry.opaque_id)?;
        if !unique_ids.insert(entry.opaque_id.as_str()) {
            return Err(ApiError::validation("entries must not contain duplicates"));
        }
    }
    Ok(())
}

fn editable_value(details: &EntryDetails) -> Result<&str, ApiError> {
    let editable = matches!(
        details.entry.kind,
        EntryKind::Text | EntryKind::Link | EntryKind::Html | EntryKind::Json | EntryKind::Color
    );
    if !editable || details.preview_truncated {
        return Err(edit_error("Clipboard entry is not safely editable"));
    }
    let value = details
        .text
        .as_deref()
        .ok_or_else(|| edit_error("Clipboard entry is not valid UTF-8 text"))?;
    (value.len() <= MAX_TEXT_BYTES)
        .then_some(value)
        .ok_or_else(|| edit_error("Clipboard entry exceeds the editable text limit"))
}

fn complete_text(details: &EntryDetails) -> Result<&str, ApiError> {
    if details.preview_truncated {
        return Err(invalid("Clipboard text is too large to launch safely").into());
    }
    details
        .text
        .as_deref()
        .ok_or_else(|| invalid("Clipboard entry is not valid UTF-8 text").into())
}

fn open_url(value: &str) -> Result<OperationResult, ApiError> {
    let url = Url::parse(value.trim()).map_err(|_| invalid("URL is malformed"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Only HTTP and HTTPS URLs can be opened directly").into());
    }
    spawn("xdg-open", &[url.as_str()])?;
    Ok(crate::model::completed(action::OPEN_URL, "URL opened"))
}

fn open_file(file: &FilePreview) -> Result<OperationResult, ApiError> {
    let path = existing_local_path(file)?;
    spawn("xdg-open", &[path])?;
    Ok(crate::model::completed(action::OPEN_FILE, "File opened"))
}

async fn reveal_file(file: &FilePreview) -> Result<OperationResult, ApiError> {
    let path = existing_local_path(file)?;
    let uri = Url::from_file_path(&path)
        .map_err(|_| invalid("Clipboard entry is not a local file"))?
        .to_string();
    let connection = zbus::Connection::session()
        .await
        .map_err(|_| launch_error("Could not connect to the desktop file manager"))?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    )
    .await
    .map_err(|_| launch_error("Desktop file manager is unavailable"))?;
    proxy
        .call_method("ShowItems", &(vec![uri], ""))
        .await
        .map_err(|_| launch_error("Desktop file manager could not reveal the file"))?;
    Ok(crate::model::completed(
        action::REVEAL_FILE,
        "File revealed",
    ))
}

fn existing_local_path(file: &FilePreview) -> Result<PathBuf, ApiError> {
    let path = Url::parse(&file.uri)
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .ok_or_else(|| ApiError::from(invalid("Clipboard entry is not a local file")))?;
    path.exists()
        .then_some(path)
        .ok_or_else(|| BackendError::not_found("Clipboard file no longer exists").into())
}

/// Launch a desktop handler. Under systemd it runs in its own transient scope
/// in app.slice: as a plain child it would join the daemon's service cgroup
/// and be killed with it on every daemon restart or stop. Without systemd, or
/// without systemd-run, it falls back to a direct child.
fn spawn(program: &str, arguments: &[impl AsRef<std::ffi::OsStr>]) -> Result<(), ApiError> {
    let under_systemd = std::env::var_os("INVOCATION_ID").is_some();
    if under_systemd {
        match launch_command(program, arguments, true).spawn() {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(launch_error("Application launch failed")),
        }
    }
    launch_command(program, arguments, false)
        .spawn()
        .map(|_| ())
        .map_err(|_| launch_error("Application launch failed"))
}

fn launch_command(
    program: &str,
    arguments: &[impl AsRef<std::ffi::OsStr>],
    scoped: bool,
) -> Command {
    let mut command = if scoped {
        let mut command = Command::new("systemd-run");
        command
            .args([
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--slice=app.slice",
                "--",
            ])
            .arg(program);
        command
    } else {
        Command::new(program)
    };
    command.args(arguments);
    command
}

fn launch_error(message: &'static str) -> ApiError {
    BackendError::new(BackendErrorKind::OperationFailed, message).into()
}

fn required_mutation(action: &str, max_bytes: u64) -> Result<BackendMutation, ApiError> {
    BackendMutation::for_action(action, max_bytes)
        .ok_or_else(|| ApiError::validation("unsupported entry action"))
}

fn paste_feedback(has_target: bool, image_as_file: bool) -> (&'static str, &'static str) {
    match (has_target, image_as_file) {
        (true, true) => (
            status::PASTE_PREPARED,
            "Image file link prepared; hide the picker",
        ),
        (true, false) => (status::PASTE_PREPARED, "Paste prepared; hide the picker"),
        (false, true) => (status::COMPLETED, "Image file link copied; paste manually"),
        (false, false) => (status::COMPLETED, "Copied; paste manually"),
    }
}

fn validate_action(details: &EntryDetails, action: &str) -> Result<(), ApiError> {
    let kind = details.entry.kind;
    let allowed = match action {
        action::COPY
        | action::DELETE
        | action::FAVORITE
        | action::UNFAVORITE
        | action::PIN_CURRENT
        | action::CLEANUP => true,
        action::PASTE => kind != EntryKind::Binary,
        action::IMAGE_AS_FILE | action::ANNOTATE => kind == EntryKind::Image,
        action::OPEN_URL => kind == EntryKind::Link,
        action::OPEN_FILE | action::REVEAL_FILE => !details.files.is_empty(),
        _ => false,
    };
    allowed
        .then_some(())
        .ok_or_else(|| ApiError::validation("action is unsafe for this clipboard type"))
}

fn selected_file(details: &EntryDetails, index: Option<usize>) -> Result<&FilePreview, ApiError> {
    details
        .files
        .get(index.unwrap_or_default())
        .ok_or_else(|| ApiError::validation("file_index does not identify a clipboard file"))
}

pub(crate) fn validate_query(query: &str, limit: usize) -> Result<(), ApiError> {
    if query.len() > MAX_QUERY_BYTES {
        return Err(ApiError::validation("Search query exceeds 4096 bytes"));
    }
    if !(1..=MAX_QUERY_LIMIT).contains(&limit) {
        return Err(ApiError::validation("limit must be between 1 and 200"));
    }
    Ok(())
}

fn validate_entry_id(id: &str) -> Result<(), ApiError> {
    (!id.is_empty())
        .then_some(())
        .ok_or_else(|| ApiError::validation("entry_id is required"))
}

pub(crate) fn validate_revision(expected: Option<u64>, actual: u64) -> Result<(), ApiError> {
    match expected {
        Some(revision) if revision != actual => Err(ApiError::new(
            ErrorCode::StaleEntry,
            "Clipboard entry changed; refresh and try again",
        )),
        _ => Ok(()),
    }
}

fn edit_error(message: &'static str) -> ApiError {
    ApiError::new(ErrorCode::EditError, message)
}

fn stale_target(message: &'static str) -> ApiError {
    ApiError::new(ErrorCode::StaleTarget, message)
}

#[cfg(test)]
mod tests {
    use super::ClipboardService;
    use crate::{
        backend::ClipboardBackend,
        fake::FakeBackend,
        model::{EntryDetails, EntryKind, EntrySummary},
    };
    use clip_api::methods::Request;
    use serde_json::{Value, json};
    use std::sync::Arc;

    fn text_details(truncated: bool) -> EntryDetails {
        EntryDetails {
            entry: EntrySummary {
                id: "entry".into(),
                revision: 1,
                kind: EntryKind::Link,
                mime: "text/plain".into(),
                byte_size: 1,
                favorite: false,
                current: false,
                preview: "https://example.test".into(),
            },
            text: Some("https://example.test".into()),
            files: Vec::new(),
            image: None,
            preview_truncated: truncated,
        }
    }

    /// An entry method by its name, as a client calls it.
    async fn dispatch_entry(
        service: &ClipboardService,
        method: &str,
        params: Value,
        limit: u64,
        owner: Option<&str>,
    ) -> Result<Value, super::ApiError> {
        Ok(match Request::decode(method, params).unwrap() {
            Request::Action(params) => {
                json!({"operation": service.action(params, limit, owner).await?})
            }
            Request::EditBegin(params) => json!({"edit": service.begin_edit(params, owner).await?}),
            Request::EditCommit(params) => json!(service.commit_edit(params, limit, owner).await?),
            Request::EditCancel(params) => {
                json!({"edit": service.cancel_edit(params, owner).await})
            }
            other => panic!("not an entry method: {other:?}"),
        })
    }

    async fn edit(
        service: &ClipboardService,
        action: &str,
        params: Value,
        owner: Option<&str>,
    ) -> Result<Value, super::ApiError> {
        dispatch_entry(
            service,
            &format!("clipboard.entry.edit.{action}"),
            params,
            1024,
            owner,
        )
        .await
    }

    async fn begin_edit(service: &ClipboardService, owner: Option<&str>) -> Value {
        edit(
            service,
            "begin",
            json!({"entry_id":"entry", "revision":1}),
            owner,
        )
        .await
        .unwrap()["edit"]["id"]
            .take()
    }

    #[tokio::test]
    async fn edits_and_paste_authority_are_owner_scoped_single_use_and_require_publication() {
        for (owner, published) in [
            (Some(":1.1"), true),
            (Some(":1.1"), false),
            (None, true),
            (None, false),
        ] {
            let backend = FakeBackend::with_entries(vec![text_details(false)]);
            let backend = Arc::new(if published {
                backend
            } else {
                backend.with_failed_publication()
            });
            let service = ClipboardService::new(backend.clone());
            let session = service.sessions.test_target_owned(owner).await;
            let id = begin_edit(&service, owner).await;
            for foreign in [None, Some(":1.2")]
                .into_iter()
                .filter(|foreign| *foreign != owner)
            {
                let rejected = edit(
                    &service,
                    "commit",
                    json!({"edit_id":id, "value":"foreign"}),
                    foreign,
                )
                .await
                .unwrap_err();
                assert_eq!(rejected.code.as_str(), "edit-error");
                let cancel = edit(&service, "cancel", json!({"edit_id":id}), foreign)
                    .await
                    .unwrap();
                assert_eq!(cancel["edit"]["cancelled"], false);
                let rejected = dispatch_entry(&service, "clipboard.entry.action",
                    json!({"entry_id":"entry", "revision":1, "action":"paste", "session_id":session}),
                    1024, foreign).await.unwrap_err();
                assert_eq!(rejected.code.as_str(), "stale-target");
                let unchanged = backend.details("entry", 1024).await.unwrap();
                assert_eq!(unchanged.text.as_deref(), Some("https://example.test"));
                assert!(!unchanged.entry.current);
                assert!(!service.sessions.test_is_armed(&session).await);
            }
            // An owned edit must not be committed into a different owner's session.
            let peer = service.sessions.test_target_owned(Some(":1.2")).await;
            let rejected = edit(
                &service,
                "commit",
                json!({"edit_id":id, "value":"replacement", "paste_session_id":peer}),
                owner,
            )
            .await
            .unwrap_err();
            assert_eq!(rejected.code.as_str(), "stale-target");
            let params = json!({"edit_id":id, "value":"replacement", "paste_session_id":session});
            let committed = edit(&service, "commit", params.clone(), owner)
                .await
                .unwrap();
            assert_eq!(committed["entry"]["text"], "replacement");
            assert_eq!(committed["publication"]["published"], published);
            assert!(
                !committed["publication"]["message"]
                    .as_str()
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(committed["paste"]["prepared"], published);
            assert_eq!(
                edit(&service, "commit", params, owner)
                    .await
                    .unwrap_err()
                    .code
                    .as_str(),
                "edit-error"
            );
            assert!(!service.sessions.test_is_armed(&peer).await);
            assert_eq!(service.sessions.test_is_armed(&session).await, published);
            service.release_owner(":1.1").await;
            assert_eq!(
                service
                    .sessions
                    .validate_paste(&session, owner)
                    .await
                    .is_err(),
                owner.is_some()
            );
            assert!(
                service
                    .sessions
                    .validate_paste(&peer, Some(":1.2"))
                    .await
                    .unwrap()
            );
        }
    }

    #[tokio::test]
    async fn releasing_an_owner_preserves_peer_and_unowned_edit_leases() {
        let backend = FakeBackend::with_entries(vec![text_details(false)]);
        let service = ClipboardService::new(Arc::new(backend));
        let mut edits = Vec::new();
        for owner in [Some(":1.1"), Some(":1.2"), None] {
            edits.push((owner, begin_edit(&service, owner).await));
        }
        service.release_owner(":1.1").await;
        service.release_owner(":1.1").await;
        for (owner, id) in edits {
            let cancel = edit(&service, "cancel", json!({"edit_id":id}), owner)
                .await
                .unwrap();
            assert_eq!(cancel["edit"]["cancelled"], owner != Some(":1.1"));
        }
    }

    #[tokio::test]
    async fn failed_publication_never_arms_a_targeted_paste() {
        let mut entry = text_details(false);
        entry.entry.kind = EntryKind::Image;
        let backend = FakeBackend::with_entries(vec![entry]).with_failed_publication();
        let service = ClipboardService::new(Arc::new(backend));
        let session_id = service.sessions.test_target().await;
        for action in ["paste", "image-as-file"] {
            let error = dispatch_entry(
                &service,
                "clipboard.entry.action",
                json!({
                    "entry_id": "entry", "revision": 1, "action": action, "session_id": session_id
                }),
                1024,
                None,
            )
            .await
            .unwrap_err();
            assert_eq!(error.code.as_str(), "operation-failed");
            assert!(!service.sessions.test_is_armed(&session_id).await);
        }
    }

    #[tokio::test]
    async fn stale_and_invalid_edits_preserve_content_and_lease_rules() {
        let oversized = "a".repeat(super::MAX_TEXT_BYTES + 1);
        for (case, value, limit, code) in [
            ("session", "stale value", 1024, "stale-target"),
            ("revision", "stale value", 1024, "stale-entry"),
            ("expiry", "stale value", 1024, "edit-error"),
            ("configured-limit", "stale value", 2, "edit-error"),
            ("hard-limit", oversized.as_str(), u64::MAX, "edit-error"),
        ] {
            let backend = Arc::new(FakeBackend::with_entries(vec![text_details(false)]));
            let service = ClipboardService::new(backend.clone());
            let id = begin_edit(&service, None).await;
            if case == "revision" {
                backend
                    .replace("entry", 1, "text/plain", b"concurrent value")
                    .await
                    .unwrap();
            }
            if case == "expiry" {
                let mut edits = service.edits.lock().await;
                edits.get_mut(id.as_str().unwrap()).unwrap().expires = std::time::Instant::now();
            }
            let expected = backend.details("entry", 1024).await.unwrap();
            let error = dispatch_entry(&service, "clipboard.entry.edit.commit",
                json!({"edit_id":id,"value":value,"paste_session_id":(case == "session").then_some("expired")}),
                limit, None).await.unwrap_err();
            assert_eq!(error.code.as_str(), code, "{case}");
            assert_eq!(backend.details("entry", 1024).await.unwrap(), expected);
            // Paste authority is validated before consuming the edit. Once an
            // owned edit is consumed, validation failures must not allow replay.
            let retry = edit(
                &service,
                "commit",
                json!({"edit_id":id,"value":"retry"}),
                None,
            )
            .await;
            if case == "session" {
                assert_eq!(retry.unwrap()["entry"]["text"], "retry");
            } else {
                assert_eq!(retry.unwrap_err().code.as_str(), "edit-error");
            }
        }
    }

    #[test]
    fn launched_handlers_leave_the_service_cgroup_under_systemd() {
        let args = |command: tokio::process::Command| {
            let command = command.as_std();
            std::iter::once(command.get_program())
                .chain(command.get_args())
                .map(|arg| arg.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            args(super::launch_command("xdg-open", &["https://x.test"], true)),
            [
                "systemd-run",
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--slice=app.slice",
                "--",
                "xdg-open",
                "https://x.test"
            ]
        );
        assert_eq!(
            args(super::launch_command("xdg-open", &["/tmp/a b"], false)),
            ["xdg-open", "/tmp/a b"]
        );
    }
}
