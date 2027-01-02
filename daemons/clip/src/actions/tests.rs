use std::{sync::Arc, time::Instant};

use clip_api::{
    model::{Committed, Edit},
    params::{
        ActionParams, EditCancelParams, EditCommitParams, EntryAction, EntryParams, SettingsUpdate,
    },
    refusals::{NoEntry, NotActed, NotSaved},
};
use shelllist_daemon_core::socket::{Answer, Refused, Secret};

use super::{ClipboardService, MAX_TEXT_BYTES, validate_settings};
use crate::{
    backend::ClipboardBackend,
    fake::{FakeBackend, text_entry},
    model::{EntryDetails, EntryKind, OperationResult},
};

/// The connection that asks, and another one.
const MINE: &str = ":1.1";
const THEIRS: &str = ":1.2";

fn entry() -> EntryDetails {
    let mut entry = text_entry("https://example.test");
    entry.entry.id = "entry".into();
    entry.entry.kind = EntryKind::Link;
    entry
}

async fn begin_edit(service: &ClipboardService, owner: &str) -> String {
    let params = EntryParams {
        entry_id: "entry".into(),
        revision: Some(1),
    };
    let edit: Edit = service.begin_edit(params, owner).await.unwrap();
    edit.id
}

async fn commit(
    service: &ClipboardService,
    (id, value, session): (&str, &str, Option<&str>),
    limit: u64,
    owner: &str,
) -> Answer<Committed, NotSaved> {
    let params = EditCommitParams {
        edit_id: id.into(),
        value: Secret::new(value.into()),
        paste_session_id: session.map(Into::into),
    };
    service.commit_edit(params, limit, owner).await
}

async fn cancel(service: &ClipboardService, id: &str, owner: &str) -> bool {
    let edit_id = id.into();
    service
        .cancel_edit(&EditCancelParams { edit_id }, owner)
        .await
}

async fn paste(
    service: &ClipboardService,
    action: EntryAction,
    session: &str,
    owner: &str,
) -> Answer<OperationResult, NotActed> {
    let params = ActionParams {
        session_id: Some(session.into()),
        ..ActionParams::of("entry", 1, action)
    };
    service.action(params, 1024, owner).await
}

#[tokio::test]
async fn edits_and_paste_authority_are_owner_scoped_single_use_and_require_publication() {
    for published in [true, false] {
        let backend = FakeBackend::with_entries(vec![entry()]);
        let backend = Arc::new(if published {
            backend
        } else {
            backend.with_failed_publication()
        });
        let service = ClipboardService::new(backend.clone());
        let session = service.sessions.test_target_owned(MINE).await;
        let id = begin_edit(&service, MINE).await;

        let foreign = commit(&service, (&id, "foreign", None), 1024, THEIRS).await;
        assert_eq!(foreign.unwrap_err(), Refused::Said(NotSaved::NoEdit));
        assert!(!cancel(&service, &id, THEIRS).await);
        let foreign = paste(&service, EntryAction::Paste, &session, THEIRS).await;
        assert_eq!(foreign.unwrap_err(), Refused::Said(NotActed::NoSession));
        let unchanged = backend.details("entry", 1024).await.unwrap();
        assert_eq!(
            unchanged.text.unwrap().reveal_secret(),
            "https://example.test"
        );
        assert!(!unchanged.entry.current);
        assert!(!service.sessions.test_is_armed(&session).await);

        // An owned edit must not be committed into a different owner's session.
        let peer = service.sessions.test_target_owned(THEIRS).await;
        let refused = commit(&service, (&id, "replacement", Some(&peer)), 1024, MINE).await;
        assert_eq!(refused.unwrap_err(), Refused::Said(NotSaved::NoSession));
        let mine = (id.as_str(), "replacement", Some(session.as_str()));
        let committed = commit(&service, mine, 1024, MINE).await.unwrap();
        let text = committed.entry.text.unwrap();
        assert_eq!(text.reveal_secret(), "replacement");
        assert_eq!(committed.publication.published, published);
        assert!(!committed.publication.message.is_empty());
        assert_eq!(committed.paste.unwrap().prepared, published);
        let again = commit(&service, mine, 1024, MINE).await;
        assert_eq!(again.unwrap_err(), Refused::Said(NotSaved::NoEdit));
        assert!(!service.sessions.test_is_armed(&peer).await);
        assert_eq!(service.sessions.test_is_armed(&session).await, published);

        service.release_owner(MINE).await;
        let sessions = &service.sessions;
        assert!(sessions.validate_paste(&session, MINE).await.is_err());
        assert!(sessions.validate_paste(&peer, THEIRS).await.unwrap());
    }
}

#[tokio::test]
async fn releasing_an_owner_preserves_the_edits_of_the_others() {
    let backend = FakeBackend::with_entries(vec![entry()]);
    let service = ClipboardService::new(Arc::new(backend));
    let mine = begin_edit(&service, MINE).await;
    let theirs = begin_edit(&service, THEIRS).await;
    service.release_owner(MINE).await;
    service.release_owner(MINE).await;
    assert!(!cancel(&service, &mine, MINE).await);
    assert!(cancel(&service, &theirs, THEIRS).await);
}

#[tokio::test]
async fn failed_publication_never_arms_a_targeted_paste() {
    let mut entry = entry();
    entry.entry.kind = EntryKind::Image;
    let backend = FakeBackend::with_entries(vec![entry]).with_failed_publication();
    let service = ClipboardService::new(Arc::new(backend));
    let session = service.sessions.test_target_owned(MINE).await;
    for action in [EntryAction::Paste, EntryAction::ImageAsFile] {
        let failed = paste(&service, action, &session, MINE).await;
        assert!(matches!(failed, Err(Refused::Failed { .. })), "{failed:?}");
        assert!(!service.sessions.test_is_armed(&session).await);
    }
}

#[tokio::test]
async fn an_edit_that_is_refused_changes_nothing_and_is_over() {
    let oversized = "a".repeat(MAX_TEXT_BYTES + 1);
    let most = MAX_TEXT_BYTES as u64;
    let changed = NotSaved::Entry(NoEntry::Changed);
    for (case, value, limit, why) in [
        ("session", "stale value", 1024, NotSaved::NoSession),
        ("revision", "stale value", 1024, changed),
        ("expiry", "stale value", 1024, NotSaved::NoEdit),
        (
            "own limit",
            "stale value",
            2,
            NotSaved::TooLarge { most: 2 },
        ),
        (
            "hard limit",
            &oversized,
            u64::MAX,
            NotSaved::TooLarge { most },
        ),
    ] {
        let backend = Arc::new(FakeBackend::with_entries(vec![entry()]));
        let service = ClipboardService::new(backend.clone());
        let id = begin_edit(&service, MINE).await;
        if case == "revision" {
            let other = backend.replace(
                "entry",
                1,
                "text/plain",
                Secret::new("concurrent value".into()),
            );
            other.await.unwrap();
        }
        if case == "expiry" {
            let mut edits = service.edits.lock().await;
            edits.get_mut(&id).unwrap().expires = Instant::now();
        }
        let now = async || {
            let details = backend.details("entry", 1024).await.unwrap();
            (details.entry, details.text.unwrap().reveal_secret().clone())
        };
        let expected = now().await;
        let session = (case == "session").then_some("expired");
        let refused = commit(&service, (&id, value, session), limit, MINE).await;
        assert_eq!(refused.unwrap_err(), Refused::Said(why), "{case}");
        assert_eq!(now().await, expected);
        // Paste authority is validated before consuming the edit. Once an
        // owned edit is consumed, validation failures must not allow replay.
        let retry = commit(&service, (&id, "retry", None), 1024, MINE).await;
        if case == "session" {
            let text = retry.unwrap().entry.text.unwrap();
            assert_eq!(text.reveal_secret(), "retry");
        } else {
            assert_eq!(retry.unwrap_err(), Refused::Said(NotSaved::NoEdit));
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
    // What the daemon tells systemd of itself is not theirs to say, in a scope or not.
    for scoped in [true, false] {
        let launched = super::launch_command("xdg-open", &["/tmp/a b"], scoped);
        let mut changed = launched.as_std().get_envs();
        assert!(changed.any(|it| it == ("NOTIFY_SOCKET".as_ref(), None)));
    }
}

#[test]
fn settings_out_of_range_are_refused_by_name() {
    use crate::settings::{MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_FAVORITES};
    let entries = |it| SettingsUpdate {
        max_entries: Some(it),
        ..SettingsUpdate::default()
    };
    let favorites = |it| SettingsUpdate {
        max_favorites: Some(it),
        ..SettingsUpdate::default()
    };
    let bytes = |it| SettingsUpdate {
        max_entry_bytes: Some(it),
        ..SettingsUpdate::default()
    };
    let field = |update| validate_settings(&update).map_err(|it| it.field.as_str().to_owned());
    for it in [MAX_ENTRIES.start(), MAX_ENTRIES.end()] {
        assert_eq!(field(entries(*it)), Ok(()));
    }
    for it in [0, MAX_ENTRIES.end() + 1, u32::MAX] {
        assert_eq!(field(entries(it)), Err("max_entries".into()));
    }
    for it in [0, MAX_FAVORITES.end() + 1] {
        assert_eq!(field(favorites(it)), Err("max_favorites".into()));
    }
    for it in [
        MAX_ENTRY_BYTES.start() - 1,
        MAX_ENTRY_BYTES.end() + 1,
        u64::MAX,
    ] {
        assert_eq!(field(bytes(it)), Err("max_entry_bytes".into()));
    }
    assert_eq!(field(SettingsUpdate::default()), Ok(()));
}
