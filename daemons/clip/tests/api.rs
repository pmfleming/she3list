//! What the methods promise, whoever brings the call. The history is made up; what belongs to
//! the socket is in `session.rs`.
use std::sync::Arc;

use clip_api::{
    MAX_DELETE_ENTRIES, WIPE,
    model::{
        EntryKind, EntrySummary, History, OperationKind, OperationResult, OperationStatus,
        SessionState,
    },
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryAction,
        EntryParams, EntryTarget, FilePath, FileSelection, FileSelectionOperation, Page,
        PublishParams, PublishTextParams, QueryParams, ScreenshotRegion, SensitiveTextParams,
        SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
    refusals::{
        NoEntry, NoPage, NoSession, NoThumbnail, NotActed, NotDeleted, NotEditable, NotSwitched,
        NotWiped,
    },
};
use clip_daemon::{
    api::ApiService, backend::ClipboardBackend, capture::CaptureControl, fake::FakeBackend,
    model::EntryDetails,
};
use shelllist_daemon_core::socket::{Answer, Refused, Rule, Secret};

const ME: &str = "me";

fn entry(id: &str, kind: EntryKind, text: Option<&str>) -> EntryDetails {
    let image = kind == EntryKind::Image;
    EntryDetails {
        entry: EntrySummary {
            id: id.into(),
            revision: 1,
            kind,
            mime: if image { "image/png" } else { "text/plain" }.into(),
            byte_size: 4,
            favorite: false,
            current: false,
            preview: text.unwrap_or("binary").into(),
        },
        text: text.map(|it| Secret::new(it.to_owned())),
        files: vec![],
        files_left_out: 0,
        image: None,
        preview_truncated: false,
    }
}

fn with(entries: Vec<EntryDetails>) -> ApiService {
    ApiService::new(Arc::new(FakeBackend::with_entries(entries)))
}

async fn history(api: &ApiService) -> History {
    let page = api.history_query(QueryParams::default(), ME).await;
    page.unwrap()
}

/// The field that a method does not take as it is, and the rule that it breaks.
#[track_caller]
fn invalid<T, E>(answer: Answer<T, E>) -> (String, Rule) {
    match answer {
        Err(Refused::Invalid { field, rule }) => (field.as_str().to_owned(), rule),
        Err(_) => panic!("refused for another reason"),
        Ok(_) => panic!("not refused"),
    }
}

#[track_caller]
fn said<T, E>(answer: Answer<T, E>) -> E {
    match answer {
        Err(Refused::Said(why)) => why,
        Err(_) => panic!("refused for another reason"),
        Ok(_) => panic!("not refused"),
    }
}

fn target(id: &str, revision: u64) -> EntryTarget {
    EntryTarget {
        opaque_id: id.into(),
        expected_revision: revision,
    }
}

/// Recording that nobody can switch.
struct FailedFence;
#[async_trait::async_trait]
impl CaptureControl for FailedFence {
    async fn set_paused(&self, _: bool, _: u64) -> Result<(), String> {
        Err("uncertain capture submission".into())
    }
    async fn is_paused(&self) -> Result<bool, String> {
        Err("uncertain".into())
    }
}

#[tokio::test]
async fn a_wipe_needs_recording_to_stop_before_anything_is_deleted() {
    let entries = vec![entry("keep", EntryKind::Text, Some("keep"))];
    let backend = Arc::new(FakeBackend::with_entries(entries));
    let api = ApiService::with_capture(backend, None, Arc::new(FailedFence));
    let before = history(&api).await;
    let wipe = WipeParams {
        challenge_id: api.wipe_prepare(ME).await.id,
        response: WIPE.into(),
    };
    let refused = api.wipe_commit(wipe, ME).await.unwrap_err();
    // Nobody has a word for it, so the sentence is in the journal.
    assert!(matches!(refused, Refused::Failed { .. }), "{refused:?}");
    assert_eq!(history(&api).await, before);
}

#[tokio::test]
async fn recording_that_does_not_follow_is_told_from_settings_that_are_not_saved() {
    let api = ApiService::with_capture(
        Arc::new(FakeBackend::default()),
        None,
        Arc::new(FailedFence),
    );
    let pause = clip_api::params::PauseParams {
        paused: true,
        private_mode: true,
    };
    assert_eq!(said(api.set_paused(pause).await), NotSwitched::NotFollowed);
    let capture = api.get_settings().await.unwrap().capture;
    assert!(capture.desired_paused && capture.desired_private_mode);
    assert!(!capture.verified && !capture.private_mode);
    assert_eq!(capture.paused, None);
    assert!(capture.error.is_some());
}

#[tokio::test]
async fn pages_are_bound_to_a_revision_and_to_their_caller() {
    let mut pinned = entry("three", EntryKind::Text, Some("Café three"));
    pinned.entry.favorite = true;
    let backend = Arc::new(FakeBackend::with_entries(vec![
        entry("one", EntryKind::Text, Some("Café one")),
        entry("two", EntryKind::Text, Some("Café two")),
        pinned,
    ]));
    let api = ApiService::new(backend.clone());
    let plain = history(&api).await;
    for query in ["", " \t\n", "\u{2003}"] {
        let query = query.into();
        let blank = QueryParams {
            query,
            ..QueryParams::default()
        };
        let blank = api.history_query(blank, ME).await.unwrap();
        assert_eq!(blank.entries, plain.entries);
    }
    let ask = |page| QueryParams {
        query: "café".into(),
        generation: 9,
        page,
        limit: 2,
    };
    let first = api.history_query(ask(Page::First), ME).await.unwrap();
    let ids =
        |page: &History| -> Vec<String> { page.entries.iter().map(|it| it.id.clone()).collect() };
    assert_eq!((first.total, first.generation), (3, 9));
    assert_eq!(ids(&first), ["three", "one"]);
    let next = first.next.unwrap();
    assert!(matches!(next, Page::After(_)), "{next:?}");
    let second = api.history_query(ask(next), ME).await.unwrap();
    assert_eq!(ids(&second), ["two"]);
    assert_eq!(second.next, None);
    let foreign = api.history_query(ask(next), "another").await;
    assert_eq!(said(foreign), NoPage::CursorOver);
    let changed = backend.replace("one", 1, "text/plain", Secret::new("changed".into()));
    changed.await.unwrap();
    let over = api.history_query(ask(next), ME).await;
    assert_eq!(said(over), NoPage::CursorOver);
    let again = api.history_query(ask(Page::First), ME).await.unwrap();
    assert_eq!(again.total, 2);
}

#[tokio::test]
async fn bulk_delete_looks_at_the_whole_selection_before_it_removes_anything() {
    let entries = ["one", "two", "three"].map(|id| entry(id, EntryKind::Text, Some(id)));
    let api = with(entries.into());
    let before = history(&api).await;
    let delete = async |entries| api.delete_entries(DeleteEntriesParams { entries }).await;
    let (least, most) = (1, MAX_DELETE_ENTRIES as u32);
    let length = Rule::Length { least, most };
    for (entries, field, rule) in [
        (vec![], "entries", length.clone()),
        (vec![target("two", 1); 2], "entries", Rule::Repeated),
        (
            vec![target("two", 1); MAX_DELETE_ENTRIES + 1],
            "entries",
            length,
        ),
        (vec![target("", 1)], "entries.opaque_id", Rule::Empty),
    ] {
        assert_eq!(invalid(delete(entries).await), (field.into(), rule));
        assert_eq!(history(&api).await, before);
    }
    for (second, why) in [
        (target("two", 99), NoEntry::Changed),
        (target("missing", 1), NoEntry::Gone),
    ] {
        let refused = delete(vec![target("one", 1), second]).await;
        assert_eq!(said(refused), NotDeleted::Entry(why));
        assert_eq!(history(&api).await, before);
    }
    let page = QueryParams {
        generation: 10,
        page: Page::At(1),
        limit: 1,
        ..QueryParams::default()
    };
    let page = api.history_query(page, ME).await.unwrap();
    assert_eq!((page.entries.len(), page.offset), (1, 1));
    assert_eq!(page.entries[0].id, "two");
    assert_eq!(page.next, Some(Page::At(2)));
    let deleted = delete(vec![target("one", 1), target("three", 1)]).await;
    assert_eq!(deleted.unwrap().kind, OperationKind::DeleteMany);
    let remaining = history(&api).await;
    assert_eq!(remaining.entries.len(), 1);
    assert_eq!(remaining.entries[0].id, "two");
    assert_eq!(remaining.next, None);
}

#[tokio::test]
async fn what_breaks_a_rule_is_refused_by_the_name_of_its_field() {
    let api = with(vec![]);
    let empty = history(&api).await;
    assert_eq!((empty.entries.len(), empty.total), (0, 0));

    let query = |query: String, limit| QueryParams {
        query,
        limit,
        ..QueryParams::default()
    };
    for (params, field) in [
        (query(String::new(), 0), "limit"),
        (query(String::new(), 201), "limit"),
        (query("x".repeat(4097), 1), "query"),
        // In bytes and not in letters.
        (query("é".repeat(2049), 1), "query"),
    ] {
        assert_eq!(invalid(api.history_query(params, ME).await).0, field);
    }

    let text = |text: &str| PublishTextParams {
        text: Secret::new(text.into()),
    };
    let refused = invalid(api.publish_text(text("")).await);
    assert_eq!(refused, ("text".into(), Rule::Empty));
    let content = |mime: &str, bytes: &[u8]| PublishParams {
        mime: mime.into(),
        bytes: Secret::new(bytes.to_vec().into()),
    };
    let refused = invalid(api.publish(content("image/png", b"")).await);
    assert_eq!(refused, ("bytes".into(), Rule::Empty));
    for mime in ["", "no-mime", "text/plain\nimage/png"] {
        let refused = invalid(api.publish(content(mime, b"made up")).await);
        assert_eq!(refused, ("mime".into(), Rule::Form));
    }

    let none = SettingsUpdate {
        max_entries: Some(0),
        ..SettingsUpdate::default()
    };
    assert_eq!(invalid(api.update_settings(none).await).0, "max_entries");

    for (width, height, field) in [
        (0, 720, "width"),
        (16385, 1, "width"),
        (1, 16385, "height"),
        (16384, 16384, "width"),
    ] {
        let region = ScreenshotRegion {
            x: 0,
            y: 0,
            width,
            height,
        };
        assert_eq!(invalid(api.screenshot(region).await).0, field);
    }

    let files = |paths: &[&str]| FileSelection {
        operation: FileSelectionOperation::Copy,
        paths: paths.iter().map(FilePath::new).collect(),
    };
    let length = Rule::Length {
        least: 1,
        most: 100,
    };
    for (paths, rule) in [
        (["relative.txt"].as_slice(), Rule::Form),
        (&["/tmp/one", "two"], Rule::Form),
        (&[], length.clone()),
        (&["/tmp/file"; 101], length),
    ] {
        let refused = invalid(api.publish_files(files(paths)).await);
        assert_eq!(refused, ("paths".into(), rule));
    }

    let unnamed = EntryParams {
        entry_id: String::new(),
        revision: None,
    };
    let refused = invalid(api.details(unnamed).await);
    assert_eq!(refused, ("entry_id".into(), Rule::Empty));
    assert_eq!(invalid(api.operation_status("", ME)).0, "operation_id");
}

#[tokio::test]
async fn a_secret_is_never_published_like_anything_else() {
    let api = with(vec![entry("keep", EntryKind::Text, Some("keep"))]);
    let before = history(&api).await;
    let secret = |text: &str, expiry_seconds| SensitiveTextParams {
        text: Secret::new(text.into()),
        expiry_seconds,
    };
    // This backend cannot do it, and nothing else is done instead.
    let refused = api.publish_sensitive(secret("001234", 0)).await;
    assert!(
        matches!(refused, Err(Refused::Failed { .. })),
        "{refused:?}"
    );
    for (params, field) in [
        (secret("001234", 5), "expiry_seconds"),
        (secret("001234", 301), "expiry_seconds"),
        (secret("", 30), "text"),
        (secret(&"1".repeat(257), 30), "text"),
    ] {
        assert_eq!(invalid(api.publish_sensitive(params).await).0, field);
    }
    assert_eq!(history(&api).await, before);
}

#[tokio::test]
async fn what_is_published_says_what_it_was() {
    let api = with(vec![]);
    let text = PublishTextParams {
        text: Secret::new("clipboard text".into()),
    };
    let picture = PublishParams {
        mime: "image/png".into(),
        bytes: Secret::new(vec![1, 2, 3, 4].into()),
    };
    let files = FileSelection {
        operation: FileSelectionOperation::Cut,
        paths: ["/tmp/one.txt", "/tmp/two.txt"].map(FilePath::new).into(),
    };
    let region = ScreenshotRegion {
        x: -1280,
        y: 0,
        width: 1280,
        height: 720,
    };
    let done = |result: OperationResult| {
        assert_eq!(result.status, OperationStatus::Completed);
        result.kind
    };
    let published = api.publish_text(text).await.unwrap();
    assert_eq!(done(published), OperationKind::Publish);
    let published = api.publish(picture).await.unwrap();
    assert_eq!(done(published), OperationKind::Publish);
    let published = api.publish_files(files).await.unwrap();
    assert_eq!(done(published), OperationKind::PublishFiles);
    let taken = api.screenshot(region).await.unwrap();
    assert_eq!(done(taken), OperationKind::Screenshot);
}

#[tokio::test]
async fn the_history_is_wiped_only_with_the_word_and_only_once() {
    let api = with(vec![entry("one", EntryKind::Text, Some("one"))]);
    let challenge = api.wipe_prepare(ME).await;
    assert_eq!(challenge.confirmation, WIPE);
    let commit = async |response: &str| {
        let wipe = WipeParams {
            challenge_id: challenge.id.clone(),
            response: response.into(),
        };
        api.wipe_commit(wipe, ME).await
    };
    let wrong = invalid(commit("NO").await);
    assert_eq!(wrong, ("response".into(), Rule::Form));
    assert_eq!(history(&api).await.total, 1);
    // A wrong word does not use it up.
    assert_eq!(commit(WIPE).await.unwrap().kind, OperationKind::Wipe);
    assert_eq!(history(&api).await.total, 0);
    assert_eq!(said(commit(WIPE).await), NotWiped::ChallengeOver);
}

#[tokio::test]
async fn an_edit_is_saved_and_published_once() {
    let api = with(vec![
        entry("text", EntryKind::Text, Some("old")),
        entry("binary", EntryKind::Binary, None),
        truncated(),
    ]);
    let of = |id: &str, revision| EntryParams {
        entry_id: id.into(),
        revision: Some(revision),
    };
    let begun = api.edit_begin(of("text", 1), ME).await.unwrap();
    assert_eq!(begun.value.reveal_secret(), "old");
    let commit = EditCommitParams {
        edit_id: begun.id,
        value: Secret::new("new".into()),
        paste_session_id: None,
    };
    let committed = api.edit_commit(commit, ME).await.unwrap();
    assert!(committed.publication.published);
    assert_eq!(committed.paste, None);
    for details in [committed.entry, api.details(of("text", 2)).await.unwrap()] {
        assert_eq!(details.text.unwrap().reveal_secret(), "new");
    }
    for id in ["binary", "truncated"] {
        let refused = api.edit_begin(of(id, 1), ME).await;
        assert_eq!(said(refused), NotEditable::NotForThis);
    }
    let edit_id = api.edit_begin(of("text", 2), ME).await.unwrap().id;
    for cancelled in [true, false] {
        let edit_id = edit_id.clone();
        let cancel = EditCancelParams { edit_id };
        assert_eq!(api.edit_cancel(cancel, ME).await, cancelled);
    }
}

/// Only the start of it is here.
fn truncated() -> EntryDetails {
    let mut truncated = entry("truncated", EntryKind::Link, Some("https://example.test"));
    truncated.preview_truncated = true;
    truncated
}

#[tokio::test]
async fn an_action_is_only_done_with_what_it_is_for() {
    let api = with(vec![
        truncated(),
        entry("text", EntryKind::Text, Some("old")),
        entry("link", EntryKind::Link, Some("not a URL")),
        entry("image", EntryKind::Image, None),
        entry("binary", EntryKind::Binary, None),
    ]);
    use EntryAction::{Copy, ImageAsFile, OpenFile, OpenUrl, Paste};
    let not = NotActed::NotForThis;
    for (id, action, revision, why) in [
        ("binary", Paste, 1, not),
        ("text", ImageAsFile, 1, not),
        ("text", OpenFile, 1, not),
        ("text", OpenUrl, 1, not),
        ("link", OpenUrl, 1, not),
        ("truncated", OpenUrl, 1, not),
        ("text", Copy, 2, NotActed::Entry(NoEntry::Changed)),
        ("missing", Copy, 1, NotActed::Entry(NoEntry::Gone)),
    ] {
        let acted = api.action(ActionParams::of(id, revision, action), ME);
        assert_eq!(said(acted.await), why, "{id} {action:?}");
    }
    let nowhere = api.action(ActionParams::of("image", 1, ImageAsFile), ME);
    let nowhere = invalid(nowhere.await);
    assert_eq!(nowhere, ("session_id".into(), Rule::Missing));
    let thumbnail = ThumbnailParams {
        entry_id: "image".into(),
        revision: Some(1),
        edge: None,
    };
    let none = said(api.thumbnail(thumbnail).await);
    assert_eq!(none, NoThumbnail::Entry(NoEntry::Gone));
}

#[tokio::test]
async fn a_session_pastes_until_it_is_ended() {
    let api = with(vec![entry("image", EntryKind::Image, None)]);
    let session = api.session_begin(ME).await;
    assert_eq!(session.state, SessionState::Active);
    let params = || SessionParams {
        session_id: session.id.clone(),
    };
    for action in [EntryAction::Paste, EntryAction::ImageAsFile] {
        let paste = ActionParams {
            session_id: Some(session.id.clone()),
            ..ActionParams::of("image", 1, action)
        };
        let pasted = api.action(paste, ME).await.unwrap();
        assert_eq!(pasted.kind, OperationKind::Entry(action));
        // Where the test runs there may be no window to paste into.
        let expected = if session.target_available {
            OperationStatus::PastePrepared
        } else {
            OperationStatus::Completed
        };
        assert_eq!(pasted.status, expected);
    }
    let ended = api.session_end(params(), ME).await;
    assert_eq!(ended.state, SessionState::Ended);
    let hidden = said(api.session_hidden(params(), ME).await);
    assert_eq!(hidden, NoSession::NotKnown);
    let paste = ActionParams {
        session_id: Some(session.id.clone()),
        ..ActionParams::of("image", 1, EntryAction::Paste)
    };
    assert_eq!(said(api.action(paste, ME).await), NotActed::NoSession);
}
