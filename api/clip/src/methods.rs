//! One declaration binds the types, names, examples and replies of a method. The daemon
//! implements [`Handler`]; a caller names the unit struct of the method.
//!
//! The frozen contract of clip has neither schemas nor policies, so [`crate::registry`]
//! leaves them out. The policies here say what kind of method each one is; the daemon does
//! not enforce them one by one, it admits four calls at a time in all.
use serde_json::{Value, json};
use shelllist_daemon_core::{ExecutionMode, MAX_JSONL_REQUEST_BYTES, MethodPolicy, Sensitivity};

use crate::{
    action,
    model::{EntryDetails, EntryThumbnail, Operation},
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryParams,
        EntryTarget, FileSelection, FileSelectionOperation, InteractiveScreenshot,
        OperationStatusParams, PauseParams, PublishTextParams, QueryParams, ScreenshotMode,
        ScreenshotRegion, SearchParams, SensitiveTextParams, SessionParams, SettingsUpdate,
        WipeParams,
    },
    replies::{
        Challenge, ClipboardSettings, CommitReply, Edit, EditCancelled, HistoryReply, PauseReply,
        Reply, RevisionReply, SearchReply, Session, SettingsReply,
    },
    stream,
};

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "clipboard");
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "clipboard");
/// The clipboard content itself is in the request.
const PUBLISH: MethodPolicy = MethodPolicy {
    request_bytes: MAX_JSONL_REQUEST_BYTES,
    ..EFFECT
};
const OPERATION: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "clipboard");

fn session() -> SessionParams {
    SessionParams {
        session_id: "session-opaque".into(),
    }
}

fn entry(edge: Option<u32>) -> EntryParams {
    EntryParams {
        entry_id: "entry-opaque".into(),
        revision: Some(1),
        edge,
    }
}

shelllist_daemon_core::declare_api! {
    reply: Reply;
    SessionBegin {
        name: "clipboard.session.begin", params: Value, result: Session, handler: session_begin,
        reply: |session| Reply::Session { session }, response_key: "session",
        policy: EFFECT, stream: stream::SESSION, example: json!({}),
    }
    SessionEnd {
        name: "clipboard.session.end", params: SessionParams, result: Session, handler: session_end,
        reply: |session| Reply::Session { session }, response_key: "session",
        policy: EFFECT, stream: stream::SESSION, example: session(),
    }
    SessionHidden {
        name: "clipboard.session.hidden", params: SessionParams, result: Session, handler: session_hidden,
        reply: |session| Reply::Session { session }, response_key: "session",
        policy: EFFECT, stream: stream::SESSION, example: session(),
    }
    SessionWait {
        name: "clipboard.session.wait", params: SessionParams, result: Session, handler: session_wait,
        reply: |session| Reply::Session { session }, response_key: "session",
        policy: READ, stream: None::<&str>, example: session(),
    }
    HistoryQuery {
        name: "clipboard.history.query", params: QueryParams, result: HistoryReply, handler: history_query,
        reply: Reply::History, response_key: "history", whole_body: true,
        policy: READ, stream: stream::HISTORY,
        example: QueryParams { generation: 1, cursor_mode: true, ..QueryParams::default() },
        pagination: json!({"kind":"opaque-cursor", "request_field":"cursor", "response_field":"next_cursor", "revision_field":"snapshot_revision", "stale_error":"stale-cursor", "expires_seconds":120, "max_page_entries":crate::MAX_QUERY_LIMIT, "search_engine":"turso-fts", "offset_mode":"cursor_mode=false"}),
    }
    HistorySearch {
        name: "clipboard.history.search", params: SearchParams, result: SearchReply, handler: history_search,
        reply: Reply::Search, response_key: "search", whole_body: true,
        policy: READ, stream: stream::HISTORY,
        example: SearchParams { query: "invoice".into(), generation: 1, ..SearchParams::default() },
        pagination: json!({"kind":"offset", "request_field":"offset", "revision_field":"snapshot_revision", "stale_error":"stale-cursor", "max_page_entries":crate::MAX_QUERY_LIMIT, "complete_field":"complete"}),
    }
    HistoryRevision {
        name: "clipboard.history.revision", params: Value, result: RevisionReply, handler: history_revision,
        reply: Reply::Revision, response_key: "revision", whole_body: true,
        policy: READ, stream: stream::HISTORY, example: json!({}),
    }
    Details {
        name: "clipboard.entry.details", params: EntryParams, result: EntryDetails, handler: details,
        reply: |entry| Reply::Entry { entry }, response_key: "entry",
        policy: READ, stream: None::<&str>, example: entry(None),
    }
    Thumbnail {
        name: "clipboard.entry.thumbnail", params: EntryParams, result: EntryThumbnail, handler: thumbnail,
        reply: |thumbnail| Reply::Thumbnail { thumbnail }, response_key: "thumbnail",
        policy: READ, stream: None::<&str>, example: entry(Some(512)),
    }
    Action {
        name: "clipboard.entry.action", params: ActionParams, result: Operation, handler: action,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: OPERATION, stream: stream::OPERATION,
        example: ActionParams { entry_id: "entry-opaque".into(), revision: 1, action: action::COPY.into(), session_id: None, file_index: None },
    }
    DeleteEntries {
        name: "clipboard.entries.delete", params: DeleteEntriesParams, result: Operation, handler: delete_entries,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: EFFECT, stream: stream::OPERATION,
        example: DeleteEntriesParams { entries: vec![EntryTarget { opaque_id: "entry-opaque".into(), expected_revision: 1 }] },
    }
    EditBegin {
        name: "clipboard.entry.edit.begin", params: EntryParams, result: Edit, handler: edit_begin,
        reply: |edit| Reply::Edit { edit }, response_key: "edit",
        policy: EFFECT, stream: stream::OPERATION, example: entry(None),
    }
    EditCommit {
        name: "clipboard.entry.edit.commit", params: EditCommitParams, result: CommitReply, handler: edit_commit,
        reply: Reply::Committed, response_key: "entry", whole_body: true,
        policy: EFFECT, stream: stream::HISTORY,
        example: EditCommitParams { edit_id: "edit-opaque".into(), value: "replacement".into(), paste_session_id: Some("session-opaque".into()) },
    }
    EditCancel {
        name: "clipboard.entry.edit.cancel", params: EditCancelParams, result: EditCancelled, handler: edit_cancel,
        reply: |edit| Reply::EditCancelled { edit }, response_key: "edit",
        policy: EFFECT, stream: None::<&str>, example: EditCancelParams { edit_id: "edit-opaque".into() },
    }
    SetPaused {
        name: "clipboard.capture.setPaused", params: PauseParams, result: PauseReply, handler: set_paused,
        reply: Reply::Paused, response_key: "capture", whole_body: true,
        policy: EFFECT, stream: stream::CAPTURE, example: PauseParams { paused: true, private_mode: false },
    }
    Screenshot {
        name: "clipboard.capture.screenshot", params: ScreenshotRegion, result: Operation, handler: screenshot,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: EFFECT, stream: stream::OPERATION,
        example: ScreenshotRegion { x: 0, y: 0, width: 1280, height: 720 },
    }
    Interactive {
        name: "clipboard.capture.interactive", params: InteractiveScreenshot, result: Operation, handler: interactive,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: OPERATION, stream: stream::OPERATION,
        example: InteractiveScreenshot { mode: ScreenshotMode::Region, annotate: true },
    }
    PublishText {
        name: "clipboard.selection.publishText", params: PublishTextParams, result: Operation, handler: publish_text,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: PUBLISH, stream: stream::OPERATION,
        example: PublishTextParams { text: "Example clipboard text".into() },
    }
    PublishSensitive {
        name: "clipboard.selection.publishSensitive", params: SensitiveTextParams, result: Operation, handler: publish_sensitive,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: EFFECT, stream: stream::OPERATION,
        example: SensitiveTextParams { text: "123456".into(), expiry_seconds: 30 },
    }
    PublishFiles {
        name: "clipboard.selection.publishFiles", params: FileSelection, result: Operation, handler: publish_files,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: EFFECT, stream: stream::OPERATION,
        example: FileSelection { operation: FileSelectionOperation::Copy, paths: vec!["/home/user/Documents/one.txt".into(), "/home/user/Documents/two.txt".into()] },
    }
    GetSettings {
        name: "clipboard.settings.get", params: Value, result: SettingsReply, handler: get_settings,
        reply: Reply::Settings, response_key: "settings", whole_body: true,
        policy: READ, stream: None::<&str>, example: json!({}),
    }
    UpdateSettings {
        name: "clipboard.settings.update", params: SettingsUpdate, result: ClipboardSettings, handler: update_settings,
        reply: |settings| Reply::SettingsUpdated { settings }, response_key: "settings",
        policy: EFFECT, stream: None::<&str>,
        example: SettingsUpdate { max_entries: Some(1000), max_entry_bytes: Some(16_777_216), collapse_self_echoes: Some(true), ..SettingsUpdate::default() },
    }
    WipePrepare {
        name: "clipboard.history.wipe.prepare", params: Value, result: Challenge, handler: wipe_prepare,
        reply: |challenge| Reply::Challenge { challenge }, response_key: "challenge",
        policy: EFFECT, stream: None::<&str>, example: json!({}),
    }
    WipeCommit {
        name: "clipboard.history.wipe.commit", params: WipeParams, result: Operation, handler: wipe_commit,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: EFFECT, stream: stream::OPERATION,
        example: WipeParams { challenge_id: "challenge-opaque".into(), response: crate::WIPE.into() },
    }
    OperationStatus {
        name: "clipboard.operation.status", params: OperationStatusParams, result: Operation, handler: operation_status,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: READ, stream: None::<&str>,
        example: OperationStatusParams { operation_id: "operation-opaque".into() },
    }
}

/// A method in the frozen contract of clip.
pub(crate) fn registry_entry(method: Method) -> Value {
    let mut entry = method.registry_entry();
    if let Some(entry) = entry.as_object_mut() {
        for name in ["params_schema", "result_schema", "policy"] {
            entry.remove(name);
        }
        if method == Method::OperationStatus {
            entry.extend([
                ("read_only".into(), json!(true)),
                ("owner_scoped".into(), json!(true)),
                (
                    "terminal_retention_seconds".into(),
                    json!(crate::OPERATION_RETENTION_SECONDS),
                ),
                ("terminal_capacity".into(), json!(crate::MAX_OPERATIONS)),
                (
                    "unknown_error".into(),
                    json!(crate::replies::ErrorCode::OperationUnknown.as_str()),
                ),
            ]);
        }
    }
    entry
}
