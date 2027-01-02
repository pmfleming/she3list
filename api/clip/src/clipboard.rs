//! The one table of this api.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, socket::Secret};

use crate::{
    MOST_PAGE_BYTES, MOST_PUBLISHED_BYTES, MOST_TEXT_BYTES, examples,
    model::{
        Capture, CaptureState, Challenge, Committed, Edit, EntryDetails, EntryThumbnail, History,
        HistoryRevision as Revision, HistoryState, OperationResult, OperationStatus as Status,
        Search, Session, Settings, UpdatedSettings,
    },
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryAction,
        EntryParams, EntryTarget, FilePath, FileSelection, FileSelectionOperation,
        InteractiveScreenshot, OperationParams, PauseParams, PublishParams, PublishTextParams,
        QueryParams, ScreenshotMode, ScreenshotRegion, SearchParams, SensitiveTextParams,
        SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
    refusals::{
        NoEntry, NoHistory, NoOperation, NoPage, NoScreenshot, NoSession, NoThumbnail, NotActed,
        NotCancelled, NotDeleted, NotEditable, NotPublished, NotSaved, NotSwitched, NotUpdated,
        NotWiped,
    },
};

/// An answer that is a few words.
const SMALL: usize = 64 * 1024;

const READ: MethodPolicy = MethodPolicy {
    result_bytes: SMALL,
    ..MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "clipboard")
};
const PAGE: MethodPolicy = MethodPolicy {
    result_bytes: MOST_PAGE_BYTES,
    // Whoever types asks with every letter, and the older questions are given up.
    max_owner_in_flight: 16,
    ..READ
};
const DETAILS: MethodPolicy = MethodPolicy {
    result_bytes: MOST_TEXT_BYTES,
    ..READ
};
const EFFECT: MethodPolicy = MethodPolicy {
    result_bytes: SMALL,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "clipboard")
};
/// The text of an entry is in the answer, and with `EditCommit` in the request too.
const EDIT: MethodPolicy = MethodPolicy {
    result_bytes: MOST_TEXT_BYTES,
    ..EFFECT
};
/// Through the whole history and every file that was made from it. Whoever waits is not told
/// that it takes too long while it goes on.
const MANY: MethodPolicy = MethodPolicy {
    ack_budget_ms: 300_000,
    ..EFFECT
};
/// The clipboard content itself is in the request, so a few of them are much already.
const PUBLISH: MethodPolicy = MethodPolicy {
    request_bytes: MOST_PUBLISHED_BYTES,
    max_in_flight: 4,
    max_owner_in_flight: 4,
    ..EFFECT
};
const OPERATION: MethodPolicy = MethodPolicy {
    result_bytes: SMALL,
    ..MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "clipboard")
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::ClipDaemon];
    table: 0;
    methods {
        /// A window is about to ask for the clipboard. The window that has the keyboard now is
        /// where a paste goes.
        SessionBegin {
            name: "clipboard.session.begin", params: (), result: Session,
            handler: session_begin, policy: EFFECT, example: (),
            result_example: examples::session(),
        }
        /// What was prepared is not pasted any more. Also for a session that there is not.
        SessionEnd {
            name: "clipboard.session.end", params: SessionParams, result: Session,
            handler: session_end, policy: EFFECT, example: examples::session_params(),
        }
        /// The window is hidden, so what was prepared is pasted now. Only once.
        SessionHidden {
            name: "clipboard.session.hidden", params: SessionParams, result: Session,
            refuses: NoSession, handler: session_hidden, policy: EFFECT,
            example: examples::session_params(),
        }
        /// Answers when nothing is pasted any more. It pastes nothing itself.
        SessionWait {
            name: "clipboard.session.wait", params: SessionParams, result: Session,
            refuses: NoSession, handler: session_wait, policy: READ,
            example: examples::session_params(),
        }
        HistoryQuery {
            name: "clipboard.history.query", params: QueryParams, result: History,
            refuses: NoPage, handler: history_query, policy: PAGE,
            example: QueryParams {
                query: "invoice".into(), generation: 1, ..QueryParams::default()
            },
            result_example: examples::history(),
        }
        HistorySearch {
            name: "clipboard.history.search", params: SearchParams, result: Search,
            refuses: NoPage, handler: history_search, policy: PAGE,
            example: SearchParams {
                query: "invoice".into(), generation: 1, revision: Some(4),
                ..SearchParams::default()
            },
            result_example: examples::search(),
        }
        /// Names everything that a page can show. Another number means: ask again.
        HistoryRevision {
            name: "clipboard.history.revision", params: (), result: Revision,
            refuses: NoHistory, handler: history_revision, policy: READ, example: (),
            result_example: examples::revision(),
        }
        Details {
            name: "clipboard.entry.details", params: EntryParams, result: EntryDetails,
            refuses: NoEntry, handler: details, policy: DETAILS,
            example: examples::entry_params(), result_example: examples::details(),
        }
        Thumbnail {
            name: "clipboard.entry.thumbnail", params: ThumbnailParams, result: EntryThumbnail,
            refuses: NoThumbnail, handler: thumbnail, policy: READ,
            example: ThumbnailParams {
                entry_id: "entry-example".into(), revision: Some(1), edge: Some(512),
            },
            result_example: examples::thumbnail(),
        }
        /// Answers when it is done. Only `Annotate` goes on after the answer.
        Action {
            name: "clipboard.entry.action", params: ActionParams, result: OperationResult,
            refuses: NotActed, then: Operation, handler: action, policy: OPERATION,
            example: ActionParams {
                session_id: Some("session-example".into()), file_index: Some(1),
                ..ActionParams::of("entry-example", 1, EntryAction::ImageAsFile)
            },
            result_example: examples::operation(Status::PastePrepared),
        }
        DeleteEntries {
            name: "clipboard.entries.delete", params: DeleteEntriesParams,
            result: OperationResult, refuses: NotDeleted, handler: delete_entries, policy: MANY,
            example: DeleteEntriesParams {
                entries: vec![EntryTarget {
                    opaque_id: "entry-example".into(), expected_revision: 1,
                }],
            },
        }
        EditBegin {
            name: "clipboard.entry.edit.begin", params: EntryParams, result: Edit,
            refuses: NotEditable, handler: edit_begin, policy: EDIT,
            example: examples::entry_params(), result_example: examples::edit(),
        }
        EditCommit {
            name: "clipboard.entry.edit.commit", params: EditCommitParams, result: Committed,
            refuses: NotSaved, handler: edit_commit, policy: EDIT,
            example: EditCommitParams {
                edit_id: "edit-example".into(), value: Secret::new("replacement".into()),
                paste_session_id: Some("session-example".into()),
            },
            result_example: examples::committed(),
        }
        /// Whether there was such an edit on this connection.
        EditCancel {
            name: "clipboard.entry.edit.cancel", params: EditCancelParams, result: bool,
            handler: edit_cancel, policy: EFFECT,
            example: EditCancelParams { edit_id: "edit-example".into() },
        }
        SetPaused {
            name: "clipboard.capture.setPaused", params: PauseParams, result: Capture,
            refuses: NotSwitched, handler: set_paused, policy: EFFECT,
            example: PauseParams { paused: true, private_mode: true },
            result_example: Capture { paused: true, private_mode: true },
        }
        /// Answers when the picture is on the clipboard.
        Screenshot {
            name: "clipboard.capture.screenshot", params: ScreenshotRegion,
            result: OperationResult, handler: screenshot, policy: EFFECT,
            example: ScreenshotRegion { x: -1, y: 0, width: 1280, height: 720 },
        }
        /// Lets the person choose. What becomes of it comes after the answer, to its end.
        Interactive {
            name: "clipboard.capture.interactive", params: InteractiveScreenshot,
            result: OperationResult, refuses: NoScreenshot, then: Operation,
            handler: interactive, policy: OPERATION,
            example: InteractiveScreenshot { mode: ScreenshotMode::Region, annotate: true },
        }
        Publish {
            name: "clipboard.selection.publish", params: PublishParams, result: OperationResult,
            refuses: NotPublished, handler: publish, policy: PUBLISH,
            example: PublishParams {
                mime: "application/octet-stream".into(), bytes: Secret::new(vec![0, 1, 0xff].into()),
            },
        }
        PublishText {
            name: "clipboard.selection.publishText", params: PublishTextParams,
            result: OperationResult, refuses: NotPublished, handler: publish_text,
            policy: PUBLISH,
            example: PublishTextParams { text: Secret::new("made up".into()) },
        }
        PublishSensitive {
            name: "clipboard.selection.publishSensitive", params: SensitiveTextParams,
            result: OperationResult, handler: publish_sensitive, policy: EFFECT,
            example: SensitiveTextParams {
                text: Secret::new("123456".into()), expiry_seconds: 30,
            },
        }
        PublishFiles {
            name: "clipboard.selection.publishFiles", params: FileSelection,
            result: OperationResult, refuses: NotPublished, handler: publish_files,
            policy: EFFECT,
            example: FileSelection {
                operation: FileSelectionOperation::Copy, paths: vec![FilePath::new("/home/a/b.txt")],
            },
        }
        GetSettings {
            name: "clipboard.settings.get", params: (), result: Settings,
            handler: get_settings, policy: READ, example: (),
            result_example: examples::settings(),
        }
        UpdateSettings {
            name: "clipboard.settings.update", params: SettingsUpdate, result: UpdatedSettings,
            refuses: NotUpdated, handler: update_settings, policy: MANY,
            example: SettingsUpdate {
                max_entries: Some(1000), max_favorites: Some(100),
                max_entry_bytes: Some(1024 * 1024), collapse_self_echoes: Some(true),
            },
            result_example: examples::updated_settings(),
        }
        /// Asks for the word that lets the history be wiped. Nothing happens yet.
        WipePrepare {
            name: "clipboard.history.wipe.prepare", params: (), result: Challenge,
            handler: wipe_prepare, policy: EFFECT, example: (),
            result_example: examples::challenge(),
        }
        /// Takes everything out of the history, favourites too, and clears the clipboard.
        WipeCommit {
            name: "clipboard.history.wipe.commit", params: WipeParams, result: OperationResult,
            refuses: NotWiped, handler: wipe_commit, policy: MANY,
            example: WipeParams {
                challenge_id: "challenge-example".into(), response: crate::WIPE.into(),
            },
        }
        OperationStatus {
            name: "clipboard.operation.status", params: OperationParams,
            result: OperationResult, refuses: NoOperation, handler: operation_status,
            policy: READ,
            example: OperationParams { operation_id: "operation-example".into() },
        }
        /// Ends an operation that is under way. To stop watching it does not. What is being
        /// written at that moment is written.
        CancelOperation {
            name: "clipboard.operation.cancel", params: OperationParams,
            result: OperationResult, refuses: NotCancelled, handler: cancel_operation,
            policy: EFFECT,
            example: OperationParams { operation_id: "operation-example".into() },
        }
    }
    streams {
        /// Which history there is, what is on the clipboard included.
        HistoryChanged {
            name: "clipboard.history.changed", state: HistoryState, handler: history_changed,
            example: HistoryState::Readable(examples::revision()),
        }
        /// Whether anything is recorded, whoever has switched it.
        CaptureChanged {
            name: "clipboard.capture.changed", state: CaptureState, handler: capture_changed,
            example: examples::capture(),
        }
        /// One operation that was begun on this connection, from how it is now to its end.
        /// The part is its `id`.
        Operation {
            name: "clipboard.operation", part: String,
            part_example: "operation-example".into(), state: OperationResult,
            refuses: NoOperation, handler: operation,
            example: examples::operation(Status::Started),
        }
    }
}
