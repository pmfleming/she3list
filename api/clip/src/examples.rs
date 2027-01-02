//! Made-up values with every optional part present.
use shelllist_daemon_core::socket::Secret;

use crate::{
    model::{
        CaptureState, Challenge, Committed, Edit, EntryDetails, EntryKind, EntrySummary,
        EntryThumbnail, FilePreview, History, HistoryRevision, HistorySettings, ImageMetadata,
        OperationKind, OperationResult, OperationStatus, Paste, Publication, Seal, Search, Session,
        SessionState, Settings, UpdatedSettings,
    },
    params::{
        Cursor, EntryAction, EntryParams, FilePath, FileSelectionOperation, Page, SessionParams,
    },
};

pub fn session_params() -> SessionParams {
    SessionParams {
        session_id: "session-example".into(),
    }
}

pub fn session() -> Session {
    Session {
        id: "session-example".into(),
        target_available: true,
        expires_in_ms: 300_000,
        state: SessionState::Active,
    }
}

pub fn entry_params() -> EntryParams {
    EntryParams {
        entry_id: "entry-example".into(),
        revision: Some(1),
    }
}

pub fn entry() -> EntrySummary {
    EntrySummary {
        id: "entry-example".into(),
        revision: 1,
        kind: EntryKind::Files,
        mime: "text/uri-list".into(),
        byte_size: 21,
        favorite: true,
        current: true,
        preview: "file:///home/a/b.png".into(),
    }
}

pub fn details() -> EntryDetails {
    EntryDetails {
        entry: entry(),
        text: Some(Secret::new("file:///home/a/b.png\n".into())),
        files: vec![FilePreview {
            display_name: Secret::new("b.png".into()),
            uri: Secret::new("file:///home/a/b.png".into()),
            exists: true,
            operation: FileSelectionOperation::Cut,
        }],
        files_left_out: 0,
        image: Some(ImageMetadata {
            width: 640,
            height: 480,
        }),
        preview_truncated: true,
    }
}

pub fn thumbnail() -> EntryThumbnail {
    EntryThumbnail {
        entry_id: "entry-example".into(),
        revision: 1,
        path: FilePath::new("/home/a/.cache/clip-daemon/thumbnails/entry-example-1-512.png"),
        width: 512,
        height: 384,
    }
}

pub fn cursor() -> Cursor {
    Cursor {
        revision: u64::MAX,
        offset: 200,
        expires: 120,
        question: 7,
    }
}

pub fn seal() -> Seal {
    Seal {
        epoch: "epoch-example".into(),
        revision: 3,
    }
}

pub fn history() -> History {
    History {
        total: 201,
        revision: u64::MAX,
        generation: 1,
        offset: 0,
        entries: vec![entry()],
        current: Some(entry()),
        next: Some(Page::After(cursor())),
        seal: seal(),
    }
}

pub fn search() -> Search {
    Search {
        generation: 1,
        revision: u64::MAX,
        offset: 0,
        entries: vec![entry()],
        current: Some(entry()),
        found: 1,
        searched: 64,
        entries_total: 201,
        complete: false,
        seal: seal(),
    }
}

pub fn revision() -> HistoryRevision {
    HistoryRevision {
        revision: u64::MAX,
        seal: seal(),
    }
}

pub fn operation(status: OperationStatus) -> OperationResult {
    OperationResult {
        id: "operation-example".into(),
        kind: OperationKind::Entry(EntryAction::ImageAsFile),
        status,
        message: "Image file copied".into(),
        path: Some(FilePath::new("/home/a/Pictures/b.png")),
        warning: Some("A copy is left".into()),
        revision: 2,
    }
}

pub fn edit() -> Edit {
    Edit {
        id: "edit-example".into(),
        entry_id: "entry-example".into(),
        revision: 1,
        mime: "text/plain".into(),
        value: Secret::new("made up".into()),
        max_bytes: crate::MAX_TEXT_BYTES,
        expires_in_ms: 60_000,
    }
}

pub fn committed() -> Committed {
    Committed {
        entry: details(),
        publication: Publication {
            published: true,
            message: "Replacement published to the clipboard".into(),
        },
        paste: Some(Paste {
            session_id: "session-example".into(),
            prepared: true,
            message: "Paste prepared; hide the picker".into(),
        }),
    }
}

pub fn capture() -> CaptureState {
    CaptureState {
        desired_paused: true,
        desired_private_mode: true,
        paused: Some(true),
        private_mode: true,
        verified: true,
        error: Some("made up".into()),
        last_dropped: Some("made up too".into()),
    }
}

pub fn history_settings() -> HistorySettings {
    HistorySettings {
        max_entries: 1000,
        max_favorites: 100,
        max_entry_bytes: 16 * 1024 * 1024,
        max_total_bytes: 1024 * 1024 * 1024,
        collapse_self_echoes: true,
    }
}

pub fn settings() -> Settings {
    Settings {
        history: Some(history_settings()),
        excess: 5,
        error: Some("made up".into()),
        capture: capture(),
        load_error: Some("made up".into()),
    }
}

pub fn updated_settings() -> UpdatedSettings {
    UpdatedSettings {
        settings: history_settings(),
        message: Some("The new limits removed 2 entries.".into()),
    }
}

pub fn challenge() -> Challenge {
    Challenge {
        id: "challenge-example".into(),
        confirmation: crate::WIPE.into(),
        expires_in_ms: 30_000,
    }
}
