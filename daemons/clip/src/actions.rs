use std::{
    collections::{HashMap, HashSet},
    path::{Component, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use clip_api::{
    MAX_DELETE_ENTRIES, MAX_TEXT_BYTES,
    model::{Committed, Edit, Paste, Publication, Session},
    params::{
        ActionParams, Content, DeleteEntriesParams, EditCancelParams, EditCommitParams,
        EntryParams, FilePath, PublishParams, PublishTextParams, QueryParams, SearchParams,
        SensitiveTextParams, SessionParams, SettingsUpdate, ThumbnailParams,
    },
    refusals::{
        NoEntry, NoPage, NoScreenshot, NoSession, NoThumbnail, NotActed, NotDeleted, NotEditable,
        NotPublished, NotSaved,
    },
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, FieldName, Never, Refused, Rule, Secret},
};
use tokio::{process::Command, sync::Mutex};
use url::Url;
use uuid::Uuid;

use crate::{
    backend::{
        BackendError, BackendErrorKind, BackendMutation, BackendResult, ClipboardBackend,
        EntryTarget, FileSelection, HistoryQuery, InteractiveScreenshot, MAX_FILES,
        MAX_QUERY_BYTES, MAX_QUERY_LIMIT, ScreenshotRegion, invalid_data as invalid,
        operation_error, valid_dimensions,
    },
    history_search::Found,
    history_store::MAX_ID_BYTES,
    model::{
        EntryAction, EntryDetails, EntryKind, EntryThumbnail, FilePreview, OperationResult,
        OperationStatus, SearchPage, SearchRequest, acted,
    },
    owned::{Owned, release_owned, take_owned},
    program,
    refusals::Invalid,
    selection::{SENSITIVE_BYTES, SENSITIVE_SECONDS, is_mime, secret},
    session::SessionManager,
    settings::{MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_FAVORITES},
};

#[cfg(test)]
mod tests;

pub type Backend = Arc<dyn ClipboardBackend>;
pub(crate) type OperationEvents = tokio::sync::broadcast::Receiver<OperationResult>;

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
    ) -> Answer<OperationResult, NotDeleted> {
        validate_delete_targets(&request.entries)?;
        Ok(self.backend.remove_many(&request.entries).await?)
    }

    pub async fn begin_session(&self, owner: &str) -> Session {
        self.sessions.begin(owner).await
    }

    pub async fn end_session(&self, params: &SessionParams, owner: &str) -> Session {
        self.sessions.end(&params.session_id, owner).await
    }

    pub async fn wait_session(
        &self,
        params: &SessionParams,
        owner: &str,
    ) -> Answer<Session, NoSession> {
        let waited = self.sessions.wait(&params.session_id, owner).await;
        waited.map_err(Refused::Said)
    }

    pub async fn hide_session(
        &self,
        params: &SessionParams,
        owner: &str,
    ) -> Answer<Session, NoSession> {
        let hidden = self.sessions.hidden(&params.session_id, owner).await;
        hidden.map_err(Refused::Said)
    }

    pub(crate) async fn query(
        &self,
        params: QueryParams,
        collapse_self_echoes: bool,
        owner: &str,
    ) -> Answer<Found, NoPage> {
        use clip_api::params::Page;
        validate_query(&params.query, params.limit)?;
        let question = self
            .history_search
            .question(&params.query, params.generation);
        let further = !matches!(params.page, Page::First | Page::At(0));
        let page = self
            .history_search
            .query(&self.backend, params, owner, collapse_self_echoes);
        self.history_search
            .newest(owner, question, further, page)
            .await
    }

    pub(crate) async fn search(
        &self,
        params: SearchParams,
        collapse_self_echoes: bool,
        owner: &str,
    ) -> Answer<SearchPage, NoPage> {
        validate_query(&params.query, params.limit)?;
        let page = self.backend.search(SearchRequest {
            owner: Some(owner.to_owned()),
            query: HistoryQuery {
                query: params.query,
                generation: params.generation,
                offset: params.offset,
                limit: params.limit,
                collapse_self_echoes,
            },
        });
        let page = page.await?;
        if params
            .revision
            .is_some_and(|before| before != page.revision)
        {
            return Err(Refused::Said(NoPage::CursorOver));
        }
        Ok(page)
    }

    pub(crate) async fn details(&self, params: EntryParams) -> Answer<EntryDetails, NoEntry> {
        validate_entry_id(&params.entry_id, field_name!("entry_id"))?;
        Ok(self.entry(&params.entry_id, params.revision).await?)
    }

    async fn entry(&self, id: &str, revision: Option<u64>) -> BackendResult<EntryDetails> {
        let details = self.backend.details(id, MAX_TEXT_BYTES).await?;
        validate_revision(revision, details.entry.revision)?;
        Ok(details)
    }

    pub(crate) async fn thumbnail(
        &self,
        params: ThumbnailParams,
    ) -> Answer<EntryThumbnail, NoThumbnail> {
        validate_entry_id(&params.entry_id, field_name!("entry_id"))?;
        let edge = params.edge.unwrap_or(512);
        let thumbnail = self
            .backend
            .thumbnail(&params.entry_id, params.revision, edge);
        Ok(thumbnail.await?)
    }

    pub(crate) async fn interactive_screenshot(
        &self,
        request: InteractiveScreenshot,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, NoScreenshot> {
        let begun = self
            .backend
            .interactive_screenshot(request, max_entry_bytes);
        Ok(begun.await?)
    }

    pub(crate) async fn capture_screenshot(
        &self,
        region: ScreenshotRegion,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, Never> {
        validate_region(region)?;
        let taken = self.backend.capture_screenshot(region, max_entry_bytes);
        Ok(taken.await?)
    }

    pub(crate) async fn publish(
        &self,
        params: PublishParams,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, NotPublished> {
        if !is_mime(&params.mime) {
            let field = field_name!("mime");
            return Err(Invalid {
                field,
                rule: Rule::Form,
            }
            .into());
        }
        self.publish_content(
            field_name!("bytes"),
            &params.mime,
            params.bytes,
            max_entry_bytes,
        )
        .await
    }

    pub(crate) async fn publish_text(
        &self,
        params: PublishTextParams,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, NotPublished> {
        const MIME: &str = "text/plain;charset=utf-8";
        let text = params.text.reveal_secret().as_bytes();
        // Before it is copied.
        crate::selection::validate_size(text.len() as u64, max_entry_bytes)?;
        let text = secret(text);
        self.publish_content(field_name!("text"), MIME, text, max_entry_bytes)
            .await
    }

    async fn publish_content(
        &self,
        field: FieldName,
        mime: &str,
        bytes: Secret<Content>,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, NotPublished> {
        let size = bytes.reveal_secret().as_ref().len();
        if size == 0 {
            return Err(Invalid {
                field,
                rule: Rule::Empty,
            }
            .into());
        }
        crate::selection::validate_size(size as u64, max_entry_bytes)?;
        let published = self.backend.publish(mime, bytes, max_entry_bytes);
        Ok(published.await?)
    }

    pub(crate) async fn publish_sensitive(
        &self,
        params: SensitiveTextParams,
    ) -> Answer<OperationResult, Never> {
        validate_sensitive(&params)?;
        let published = self
            .backend
            .publish_sensitive(params.text, params.expiry_seconds);
        Ok(published.await?)
    }

    pub(crate) async fn publish_files(
        &self,
        params: FileSelection,
        max_entry_bytes: u64,
    ) -> Answer<OperationResult, NotPublished> {
        validate_files(&params)?;
        let params = tokio::task::spawn_blocking(move || resolved(params))
            .await
            .map_err(|_| operation_error("The paths could not be looked at"))??;
        Ok(self.backend.publish_files(params, max_entry_bytes).await?)
    }

    pub(crate) fn active_operations(&self) -> BackendResult<HashSet<String>> {
        self.backend.active_operations()
    }

    pub(crate) fn operation_status(&self, id: &str) -> BackendResult<Option<OperationResult>> {
        self.backend.operation_status(id)
    }

    pub(crate) fn operation_events(&self) -> OperationEvents {
        self.backend.operation_events()
    }

    pub(crate) fn history_changes(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        self.backend.history_changes()
    }

    pub(crate) async fn change_token(&self) -> BackendResult<u64> {
        self.backend.change_token().await
    }

    pub(crate) async fn wipe(&self) -> BackendResult<OperationResult> {
        self.backend.mutate("", None, BackendMutation::Wipe).await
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

    pub(crate) async fn action(
        &self,
        params: ActionParams,
        max_entry_bytes: u64,
        owner: &str,
    ) -> Answer<OperationResult, NotActed> {
        validate_entry_id(&params.entry_id, field_name!("entry_id"))?;
        let details = self.entry(&params.entry_id, Some(params.revision)).await?;
        if !is_for(&details, params.action) {
            return Err(Refused::Said(NotActed::NotForThis));
        }
        let index = params.file_index;
        Ok(match params.action {
            EntryAction::OpenUrl => open_url(complete_text(&details)?)?,
            EntryAction::OpenFile => open_file(selected_file(&details, index)?)?,
            EntryAction::RevealFile => reveal_file(selected_file(&details, index)?).await?,
            EntryAction::Paste | EntryAction::ImageAsFile => {
                return self.paste(params, max_entry_bytes, owner).await;
            }
            _ => self.mutate_entry(&params, max_entry_bytes).await?,
        })
    }

    async fn mutate_entry(
        &self,
        params: &ActionParams,
        max_entry_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let mutation = BackendMutation::for_action(params.action, max_entry_bytes)
            .ok_or_else(|| operation_error("The history has nothing to do with this action"))?;
        let mut operation = self
            .backend
            .mutate(&params.entry_id, Some(params.revision), mutation)
            .await?;
        operation.kind = crate::model::OperationKind::Entry(params.action);
        Ok(operation)
    }

    async fn paste(
        &self,
        params: ActionParams,
        max_entry_bytes: u64,
        owner: &str,
    ) -> Answer<OperationResult, NotActed> {
        let Some(session_id) = &params.session_id else {
            let field = field_name!("session_id");
            return Err(Invalid {
                field,
                rule: Rule::Missing,
            }
            .into());
        };
        let has_target = self.sessions.validate_paste(session_id, owner).await;
        let has_target =
            has_target.map_err(|NoSession::NotKnown| Refused::Said(NotActed::NoSession))?;
        let image_as_file = params.action == EntryAction::ImageAsFile;
        let mut operation = self.mutate_entry(&params, max_entry_bytes).await?;
        let has_target = has_target && self.sessions.arm_paste(session_id, owner).await;
        let (status, message) = paste_feedback(has_target, image_as_file);
        operation.status = status;
        operation.message = message.into();
        Ok(operation)
    }

    pub(crate) async fn begin_edit(
        &self,
        params: EntryParams,
        owner: &str,
    ) -> Answer<Edit, NotEditable> {
        validate_entry_id(&params.entry_id, field_name!("entry_id"))?;
        let details = self.entry(&params.entry_id, params.revision).await?;
        let Some(value) =
            editable_value(details.text, details.entry.kind).filter(|_| !details.preview_truncated)
        else {
            return Err(Refused::Said(NotEditable::NotForThis));
        };
        let edit = Edit {
            id: format!("edit-{}", Uuid::new_v4()),
            value,
            entry_id: details.entry.id,
            revision: details.entry.revision,
            mime: details.entry.mime,
            max_bytes: MAX_TEXT_BYTES,
            expires_in_ms: 60_000,
        };
        self.edits().await.insert(
            edit.id.clone(),
            EditLease {
                owner: owner.to_owned(),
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
        owner: &str,
    ) -> Answer<Committed, NotSaved> {
        let paste_target = match &params.paste_session_id {
            Some(id) => {
                let target = self.sessions.validate_paste(id, owner).await;
                target.map_err(|NoSession::NotKnown| Refused::Said(NotSaved::NoSession))?
            }
            None => false,
        };
        let lease = take_owned(&mut *self.edits().await, &params.edit_id, owner)
            .ok_or(Refused::Said(NotSaved::NoEdit))?;
        let replacement = lease
            .replace(&self.backend, params.value, max_entry_bytes)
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
        Ok(Committed {
            entry: replacement.entry,
            publication: Publication {
                published: replacement.selection_published,
                message: replacement.publication_message,
            },
            paste,
        })
    }

    pub(crate) async fn cancel_edit(&self, params: &EditCancelParams, owner: &str) -> bool {
        take_owned(&mut *self.edits().await, &params.edit_id, owner).is_some()
    }
}

struct EditLease {
    owner: String,
    entry_id: String,
    revision: u64,
    mime: String,
    expires: Instant,
}

impl Owned for EditLease {
    fn owner(&self) -> &str {
        &self.owner
    }
}

impl EditLease {
    async fn replace(
        self,
        backend: &Backend,
        value: Secret<String>,
        max_entry_bytes: u64,
    ) -> Answer<crate::model::ReplacementResult, NotSaved> {
        let most = (MAX_TEXT_BYTES as u64).min(max_entry_bytes);
        if value.reveal_secret().len() as u64 > most {
            return Err(Refused::Said(NotSaved::TooLarge { most }));
        }
        validate_revision(Some(self.revision), backend.revision(&self.entry_id).await?)?;
        Ok(backend
            .replace(&self.entry_id, self.revision, &self.mime, value)
            .await?)
    }
}

fn validate_delete_targets(entries: &[EntryTarget]) -> Result<(), Invalid> {
    let field = field_name!("entries");
    in_length(field.clone(), entries.len(), 1, MAX_DELETE_ENTRIES)?;
    let mut unique_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        validate_entry_id(&entry.opaque_id, field_name!("entries.opaque_id"))?;
        if !unique_ids.insert(entry.opaque_id.as_str()) {
            let rule = Rule::Repeated;
            return Err(Invalid { field, rule });
        }
    }
    Ok(())
}

fn validate_files(selection: &FileSelection) -> Result<(), Invalid> {
    let field = field_name!("paths");
    in_length(field.clone(), selection.paths.len(), 1, MAX_FILES)?;
    if selection
        .paths
        .iter()
        .any(|path| !path.reveal_secret().is_absolute())
    {
        let rule = Rule::Form;
        return Err(Invalid { field, rule });
    }
    Ok(())
}

/// A `..` is the folder above the one that the way before it has led to, which may be a link to
/// another place. Every program that opens the path goes that way, and an address cannot say
/// it, so it is gone here. The file itself is not followed: a link is copied as a link.
fn resolved(selection: FileSelection) -> Result<FileSelection, Invalid> {
    let resolved = |path: FilePath| {
        let way = path.reveal_secret();
        if !way.components().any(|it| it == Component::ParentDir) {
            return Some(path);
        }
        let whole = match (way.parent(), way.file_name()) {
            (Some(folder), Some(name)) => folder.canonicalize().ok()?.join(name),
            _ => way.canonicalize().ok()?,
        };
        Some(FilePath::new(whole))
    };
    let paths: Option<Vec<_>> = selection.paths.into_iter().map(resolved).collect();
    let field = field_name!("paths");
    let paths = paths.ok_or(Invalid {
        field,
        rule: Rule::Form,
    })?;
    Ok(FileSelection { paths, ..selection })
}

fn validate_sensitive(params: &SensitiveTextParams) -> Result<(), Invalid> {
    let (text, seconds) = (params.text.reveal_secret(), params.expiry_seconds);
    let (least, most) = SENSITIVE_BYTES.into_inner();
    in_length(field_name!("text"), text.len(), least, most)?;
    if seconds == 0 {
        return Ok(());
    }
    let (least, most) = SENSITIVE_SECONDS.into_inner();
    let field = field_name!("expiry_seconds");
    in_range(field, Some(seconds.into()), least.into(), most.into())
}

fn validate_region(region: ScreenshotRegion) -> Result<(), Invalid> {
    for (field, side) in [
        (field_name!("width"), region.width),
        (field_name!("height"), region.height),
    ] {
        in_range(field, Some(side.into()), 1, 16_384)?;
    }
    if !valid_dimensions(region.width, region.height) {
        // Each side alone would do.
        let other = field_name!("height");
        let field = field_name!("width");
        return Err(Invalid {
            field,
            rule: Rule::Against { other },
        });
    }
    Ok(())
}

pub(crate) fn validate_settings(update: &SettingsUpdate) -> Result<(), Invalid> {
    let entries = update.max_entries.map(i64::from);
    let (least, most) = MAX_ENTRIES.into_inner();
    in_range(
        field_name!("max_entries"),
        entries,
        least.into(),
        most.into(),
    )?;
    let favorites = update.max_favorites.map(i64::from);
    let (least, most) = MAX_FAVORITES.into_inner();
    in_range(
        field_name!("max_favorites"),
        favorites,
        least.into(),
        most.into(),
    )?;
    // What does not fit is above every limit.
    let signed = |bytes| i64::try_from(bytes).unwrap_or(i64::MAX);
    let bytes = update.max_entry_bytes.map(signed);
    let (least, most) = MAX_ENTRY_BYTES.into_inner();
    in_range(
        field_name!("max_entry_bytes"),
        bytes,
        signed(least),
        signed(most),
    )
}

fn in_range(field: FieldName, value: Option<i64>, least: i64, most: i64) -> Result<(), Invalid> {
    if value.is_none_or(|value| (least..=most).contains(&value)) {
        return Ok(());
    }
    let rule = Rule::Range { least, most };
    Err(Invalid { field, rule })
}

fn editable_value(text: Option<Secret<String>>, kind: EntryKind) -> Option<Secret<String>> {
    use EntryKind::{Color, Html, Json, Link, Text};
    let editable = matches!(kind, Text | Link | Html | Json | Color);
    text.filter(|text| editable && text.reveal_secret().len() <= MAX_TEXT_BYTES)
}

fn complete_text(details: &EntryDetails) -> BackendResult<&str> {
    if details.preview_truncated {
        return Err(invalid("Clipboard text is too large to launch safely"));
    }
    details
        .text
        .as_ref()
        .map(|text| text.reveal_secret().as_str())
        .ok_or_else(|| invalid("Clipboard entry is not valid UTF-8 text"))
}

fn open_url(value: &str) -> BackendResult<OperationResult> {
    let url = Url::parse(value.trim()).map_err(|_| invalid("URL is malformed"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Only HTTP and HTTPS URLs can be opened directly"));
    }
    spawn("xdg-open", &[url.as_str()])?;
    Ok(acted(EntryAction::OpenUrl, "URL opened"))
}

fn open_file(file: &FilePreview) -> BackendResult<OperationResult> {
    let path = existing_local_path(file)?;
    spawn("xdg-open", &[path])?;
    Ok(acted(EntryAction::OpenFile, "File opened"))
}

async fn reveal_file(file: &FilePreview) -> BackendResult<OperationResult> {
    let path = existing_local_path(file)?;
    let uri = Url::from_file_path(&path)
        .map_err(|_| invalid("Clipboard entry is not a local file"))?
        .to_string();
    let connection = zbus::Connection::session()
        .await
        .map_err(|_| operation_error("Could not connect to the desktop file manager"))?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    )
    .await
    .map_err(|_| operation_error("Desktop file manager is unavailable"))?;
    proxy
        .call_method("ShowItems", &(vec![uri], ""))
        .await
        .map_err(|_| operation_error("Desktop file manager could not reveal the file"))?;
    Ok(acted(EntryAction::RevealFile, "File revealed"))
}

fn existing_local_path(file: &FilePreview) -> BackendResult<PathBuf> {
    let path = Url::parse(file.uri.reveal_secret())
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .ok_or_else(|| invalid("Clipboard entry is not a local file"))?;
    path.exists().then_some(path).ok_or_else(|| {
        BackendError::new(
            BackendErrorKind::FileGone,
            "Clipboard file no longer exists",
        )
    })
}

/// Launch a desktop handler. Under systemd it runs in its own transient scope
/// in app.slice: as a plain child it would join the daemon's service cgroup
/// and be killed with it on every daemon restart or stop. Without systemd, or
/// without systemd-run, it falls back to a direct child.
fn spawn(program: &str, arguments: &[impl AsRef<std::ffi::OsStr>]) -> BackendResult<()> {
    let failed = |_| operation_error("Application launch failed");
    let under_systemd = std::env::var_os("INVOCATION_ID").is_some();
    if under_systemd {
        match launch_command(program, arguments, true).spawn() {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed(error)),
        }
    }
    let launched = launch_command(program, arguments, false).spawn();
    launched.map(drop).map_err(failed)
}

fn launch_command(
    program: &str,
    arguments: &[impl AsRef<std::ffi::OsStr>],
    scoped: bool,
) -> Command {
    let mut command = if scoped {
        let mut command = program::command("systemd-run");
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
        program::command(program)
    };
    command.args(arguments);
    command
}

fn paste_feedback(has_target: bool, image_as_file: bool) -> (OperationStatus, &'static str) {
    use OperationStatus::{Completed, PastePrepared};
    match (has_target, image_as_file) {
        (true, true) => (PastePrepared, "Image file link prepared; hide the picker"),
        (true, false) => (PastePrepared, "Paste prepared; hide the picker"),
        (false, true) => (Completed, "Image file link copied; paste manually"),
        (false, false) => (Completed, "Copied; paste manually"),
    }
}

/// Whether the action can be done with what is in the entry.
fn is_for(details: &EntryDetails, action: EntryAction) -> bool {
    let kind = details.entry.kind;
    match action {
        EntryAction::Copy
        | EntryAction::Delete
        | EntryAction::Favorite
        | EntryAction::Unfavorite
        | EntryAction::Cleanup => true,
        EntryAction::Paste => kind != EntryKind::Binary,
        EntryAction::ImageAsFile | EntryAction::Annotate => kind == EntryKind::Image,
        EntryAction::OpenUrl => kind == EntryKind::Link,
        EntryAction::OpenFile | EntryAction::RevealFile => files_named(details) > 0,
    }
}

fn files_named(details: &EntryDetails) -> usize {
    details.files.len() + details.files_left_out as usize
}

fn selected_file(details: &EntryDetails, index: Option<usize>) -> Answer<&FilePreview, NotActed> {
    let index = index.unwrap_or_default();
    match details.files.get(index) {
        Some(file) => Ok(file),
        None if index < files_named(details) => Err(Refused::Said(NotActed::FileLeftOut)),
        None => {
            let field = field_name!("file_index");
            let most = files_named(details) as i64 - 1;
            let rule = Rule::Range { least: 0, most };
            Err(Invalid { field, rule }.into())
        }
    }
}

fn validate_query(query: &str, limit: usize) -> Result<(), Invalid> {
    in_length(field_name!("query"), query.len(), 0, MAX_QUERY_BYTES)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    in_range(field_name!("limit"), Some(limit), 1, MAX_QUERY_LIMIT as i64)
}

fn validate_entry_id(id: &str, field: FieldName) -> Result<(), Invalid> {
    if id.is_empty() {
        let rule = Rule::Empty;
        return Err(Invalid { field, rule });
    }
    in_length(field, id.len(), 1, MAX_ID_BYTES)
}

pub(crate) fn in_length(
    field: FieldName,
    length: usize,
    least: usize,
    most: usize,
) -> Result<(), Invalid> {
    if (least..=most).contains(&length) {
        return Ok(());
    }
    let (least, most) = (least as u32, most as u32);
    let rule = Rule::Length { least, most };
    Err(Invalid { field, rule })
}

fn validate_revision(expected: Option<u64>, actual: u64) -> BackendResult<()> {
    match expected {
        Some(revision) if revision != actual => Err(BackendError::stale(
            "Clipboard entry changed; refresh and try again",
        )),
        _ => Ok(()),
    }
}
