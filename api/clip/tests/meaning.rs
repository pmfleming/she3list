//! What the types say beyond their fields.
use std::{ffi::OsString, os::unix::ffi::OsStringExt as _, path::PathBuf};

use clip_api::{
    ClipDaemon, LEFT_AFTER_DELETING, LEFT_AFTER_EDITING, MAX_CONTENT_BYTES, MAX_DELETE_ENTRIES,
    MAX_FILES, MAX_QUERY_LIMIT, MAX_TEXT_BYTES,
    clipboard::{
        Action, DeleteEntries, Details, EditCommit, HistoryQuery, HistorySearch, Method, Publish,
        PublishFiles, PublishSensitive, PublishText, Stream,
    },
    examples,
    model::{Edit, EntryDetails, FilePreview, History, OperationResult, OperationStatus, Search},
    params::{
        DeleteEntriesParams, EditCommitParams, EntryTarget, FilePath, FileSelection,
        FileSelectionOperation, Page, PublishParams, PublishTextParams, QueryParams, SearchParams,
        SensitiveTextParams,
    },
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch},
    socket::{CannotWrite, Secret},
};

const MADE_UP: &str = "a made-up passphrase";

fn secret() -> Secret<String> {
    Secret::new(MADE_UP.into())
}

/// Content of the clipboard must not reach a log by way of `{:?}`.
#[test]
fn no_debug_text_has_what_was_copied() {
    let mut entry = examples::entry();
    entry.preview = MADE_UP.into();
    let file = FilePreview {
        display_name: secret(),
        uri: secret(),
        ..examples::details().files.remove(0)
    };
    let details = EntryDetails {
        entry: entry.clone(),
        text: Some(secret()),
        files: vec![file],
        ..examples::details()
    };
    let query = MADE_UP.to_owned();
    let search = SearchParams {
        query: query.clone(),
        ..SearchParams::default()
    };
    let query = QueryParams {
        query,
        ..QueryParams::default()
    };
    let edit = EditCommitParams {
        edit_id: "edit".into(),
        value: secret(),
        paste_session_id: None,
    };
    let bytes = PublishParams {
        mime: "text/plain".into(),
        bytes: Secret::new(MADE_UP.as_bytes().to_vec().into()),
    };
    let begun = Edit {
        value: secret(),
        ..examples::edit()
    };
    let files = FileSelection {
        operation: FileSelectionOperation::Copy,
        paths: vec![FilePath::new(MADE_UP)],
    };
    // For a picture that was copied as a file this is the person's own path.
    let made = OperationResult {
        path: Some(FilePath::new(MADE_UP)),
        ..examples::operation(OperationStatus::Completed)
    };
    for said in [
        format!("{entry:?}"),
        format!("{details:?}"),
        format!("{search:?}"),
        format!("{query:?}"),
        format!("{edit:?}"),
        format!("{bytes:?}"),
        format!("{:?}", PublishTextParams { text: secret() }),
        format!("{begun:?}"),
        format!("{files:?}"),
        format!("{made:?}"),
    ] {
        assert!(!said.contains(MADE_UP), "{said}");
        assert!(said.contains("<20 bytes>"), "{said}");
    }
    // Of a password not even the length.
    let password = SensitiveTextParams {
        text: secret(),
        expiry_seconds: 30,
    };
    let said = format!("{password:?}");
    assert_eq!(said, "SensitiveTextParams { expiry_seconds: 30, .. }");
    assert_eq!(
        PublishSensitive::NAME,
        "clipboard.selection.publishSensitive"
    );
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    for method in Method::ALL {
        let policy = method
            .policy()
            .unwrap_or_else(|| panic!("{}", method.name()));
        let expected = match method {
            Method::Action | Method::Interactive => ExecutionMode::Operation,
            Method::SessionWait
            | Method::HistoryQuery
            | Method::HistorySearch
            | Method::HistoryRevision
            | Method::Details
            | Method::Thumbnail
            | Method::GetSettings
            | Method::OperationStatus => ExecutionMode::Read,
            _ => ExecutionMode::Effect,
        };
        assert_eq!(policy.execution, expected, "{}", method.name());
        let goes_on = expected == ExecutionMode::Operation;
        assert_eq!(method.then(), goes_on.then_some(Stream::Operation));
    }
    assert_eq!(<Action as CallThen>::Then::NAME, "clipboard.operation");
}

#[test]
fn an_operation_is_over_in_every_way_but_one() {
    use OperationStatus::{Cancelled, Completed, Failed, PastePrepared, Started, Unknown};
    assert!(!Started.is_over());
    for over in [PastePrepared, Completed, Failed, Cancelled, Unknown] {
        assert!(over.is_over(), "{over:?}");
    }
}

#[test]
fn the_socket_is_that_of_the_clip_daemon() {
    assert_eq!(ClipDaemon::SOCKET, "clip-daemon");
    assert_eq!(ClipDaemon::OPENING.name.as_str(), "clip-api");
}

/// A window says them before it asks the daemon to delete or to save.
#[test]
fn whoever_deletes_or_edits_can_say_what_is_left() {
    for left in [LEFT_AFTER_DELETING, LEFT_AFTER_EDITING] {
        assert!(left.contains("database file"), "{left}");
        assert!(left.ends_with("only a wipe of the whole history leaves nothing."));
    }
}

/// The longest that the daemon gives: a preview has 256 bytes, a type 255, a name 128.
#[test]
fn the_largest_page_fits_its_limit() {
    let mut entry = examples::entry();
    entry.id = "i".repeat(128);
    entry.mime = "m".repeat(255);
    entry.preview = "p".repeat(256);
    (entry.revision, entry.byte_size) = (u64::MAX, u64::MAX);
    let entries = vec![entry.clone(); MAX_QUERY_LIMIT];
    let current = Some(entry);
    let page = History {
        entries: entries.clone(),
        current: current.clone(),
        next: Some(Page::After(examples::cursor())),
        ..examples::history()
    };
    let written = HistoryQuery::write_answer(&Ok(page.clone())).unwrap();
    assert!(written.length() > 120 * 1024, "{}", written.length());
    assert_eq!(HistoryQuery::read_answer(&written).unwrap(), Ok(page));
    let search = Search {
        entries,
        current,
        ..examples::search()
    };
    HistorySearch::write_answer(&Ok(search)).unwrap();
}

/// A text of 256 KiB that names 100 files. An address writes some bytes as three (`{` is
/// `%7B`), and its last part is the name once more.
#[test]
fn the_largest_text_fits_its_limit() {
    let long = "%7B".repeat(MAX_TEXT_BYTES / MAX_FILES);
    let file = || FilePreview {
        display_name: Secret::new(long.clone()),
        uri: Secret::new(long.clone()),
        ..examples::details().files.remove(0)
    };
    let details = || EntryDetails {
        text: Some(Secret::new("x".repeat(MAX_TEXT_BYTES))),
        files: std::iter::repeat_with(file).take(MAX_FILES).collect(),
        ..examples::details()
    };
    let written = Details::write_answer(&Ok(details())).unwrap();
    assert!(written.length() as usize > 6 * MAX_TEXT_BYTES);
    let read = Details::read_answer(&written).unwrap().unwrap();
    assert_eq!(read.text.unwrap().reveal_secret().len(), MAX_TEXT_BYTES);
    let mut committed = examples::committed();
    committed.entry = details();
    EditCommit::write_answer(&Ok(committed)).unwrap();
    let commit = EditCommitParams {
        edit_id: "e".repeat(128),
        value: Secret::new("x".repeat(MAX_TEXT_BYTES)),
        paste_session_id: Some("s".repeat(128)),
    };
    EditCommit::write_params(&commit).unwrap();
}

/// The longest paths that the system takes, of any bytes.
#[test]
fn the_most_files_fit_into_a_request_as_they_are() {
    let path = PathBuf::from(OsString::from_vec([b"/", [0xff; 4094].as_slice()].concat()));
    let files = FileSelection {
        operation: FileSelectionOperation::Cut,
        paths: vec![FilePath::new(path.clone()); MAX_FILES],
    };
    let written = PublishFiles::write_params(&files).unwrap();
    let read = PublishFiles::read_params(&written).unwrap();
    assert_eq!(read, files);
    assert_eq!(read.paths[0].reveal_secret(), path);
}

fn content(size: usize) -> PublishParams {
    PublishParams {
        mime: "m".repeat(255),
        bytes: Secret::new(vec![0xff; size].into()),
    }
}

#[test]
fn the_largest_content_fits_its_limit() {
    let written = Publish::write_params(&content(MAX_CONTENT_BYTES)).unwrap();
    assert!(written.length() as usize > MAX_CONTENT_BYTES);
    let read = Publish::read_params(&written).unwrap();
    assert_eq!(read.bytes.reveal_secret().as_ref().len(), MAX_CONTENT_BYTES);
}

#[test]
fn a_content_above_the_limit_is_not_written() {
    let error = Publish::write_params(&content(MAX_CONTENT_BYTES + 1024)).unwrap_err();
    assert_eq!(error, CannotWrite::TooLarge);
}

#[test]
fn the_largest_text_to_publish_fits_its_limit() {
    let text = PublishTextParams {
        text: Secret::new("x".repeat(MAX_CONTENT_BYTES)),
    };
    PublishText::write_params(&text).unwrap();
}

#[test]
fn as_many_entries_as_may_be_deleted_at_once_fit_into_one_request() {
    let entry = EntryTarget {
        opaque_id: "i".repeat(128),
        expected_revision: u64::MAX,
    };
    let entries = vec![entry; MAX_DELETE_ENTRIES];
    DeleteEntries::write_params(&DeleteEntriesParams { entries }).unwrap();
}
