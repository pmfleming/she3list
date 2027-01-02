//! Every word of every refusal that can be brought about from outside. A history that is
//! damaged is in `in_process.rs`; a question that a newer one has ended needs a slow history,
//! which is in the tests of the daemon itself.
use std::fs;

use anyhow::Result;
use clip_api::{
    WIPE,
    clipboard::{
        Action, CancelOperation, CaptureChanged, DeleteEntries, Details, EditBegin, EditCommit,
        HistoryQuery, HistorySearch, Interactive, Operation, OperationStatus, PublishText,
        SessionBegin, SessionHidden, SessionWait, SetPaused, Thumbnail, UpdateSettings, WipeCommit,
        WipePrepare,
    },
    model::{Edit, EntrySummary, OperationStatus as Status},
    params::{
        ActionParams, DeleteEntriesParams, EditCommitParams, EntryAction, EntryParams, EntryTarget,
        InteractiveScreenshot, OperationParams, Page, PauseParams, PublishTextParams, QueryParams,
        ScreenshotMode, SearchParams, SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
    refusals::{
        NoEntry, NoOperation, NoPage, NoScreenshot, NoSession, NoThumbnail, NotActed, NotCancelled,
        NotDeleted, NotEditable, NotPublished, NotSaved, NotSwitched, NotUpdated, NotWiped,
    },
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Ended, FieldName, Refused, Rule, Secret},
};

use crate::support::{Peer, Session, copied, history, no, png};

/// The least that the settings take.
const LIMIT: u64 = 64 * 1024;

const PAUSE: PauseParams = PauseParams {
    paused: true,
    private_mode: false,
};
const RESUME: PauseParams = PauseParams {
    paused: false,
    private_mode: false,
};

fn of(entry: &EntrySummary) -> EntryParams {
    EntryParams {
        entry_id: entry.id.clone(),
        revision: Some(entry.revision),
    }
}

async fn edit(peer: &mut Peer, entry: &EntrySummary) -> Result<Edit> {
    peer.call::<EditBegin>(&of(entry)).await?.map_err(no)
}

fn commit(edit: &Edit, value: &str, session: Option<&str>) -> EditCommitParams {
    EditCommitParams {
        edit_id: edit.id.clone(),
        value: Secret::new(value.into()),
        paste_session_id: session.map(Into::into),
    }
}

#[tokio::test]
async fn an_entry_that_is_gone_changed_or_of_another_kind_is_said_to_be_so() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let text = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let image = copied(&session, &mut peer, "image/png", png().leak()).await?;
    let gone = EntrySummary {
        id: "gone".into(),
        ..text.clone()
    };
    let changed = EntrySummary {
        revision: text.revision + 7,
        ..text.clone()
    };
    for (entry, why) in [(&gone, NoEntry::Gone), (&changed, NoEntry::Changed)] {
        let refused = peer.call::<Details>(&of(entry)).await?.unwrap_err();
        assert_eq!(refused, Refused::Said(why));
        let thumbnail = ThumbnailParams {
            entry_id: entry.id.clone(),
            revision: Some(entry.revision),
            edge: None,
        };
        let refused = peer.call::<Thumbnail>(&thumbnail).await?;
        assert_eq!(refused, Err(Refused::Said(NoThumbnail::Entry(why))));
        let copy = ActionParams::of(&entry.id, entry.revision, EntryAction::Copy);
        let refused = peer.call::<Action>(&copy).await?;
        assert_eq!(refused, Err(Refused::Said(NotActed::Entry(why))));
        let refused = peer.call::<EditBegin>(&of(entry)).await?.unwrap_err();
        assert_eq!(refused, Refused::Said(NotEditable::Entry(why)));
        let delete = DeleteEntriesParams {
            entries: vec![EntryTarget {
                opaque_id: entry.id.clone(),
                expected_revision: entry.revision,
            }],
        };
        let refused = peer.call::<DeleteEntries>(&delete).await?;
        assert_eq!(refused, Err(Refused::Said(NotDeleted::Entry(why))));
    }
    let thumbnail = ThumbnailParams {
        entry_id: text.id.clone(),
        revision: None,
        edge: None,
    };
    let refused = peer.call::<Thumbnail>(&thumbnail).await?;
    assert_eq!(refused, Err(Refused::Said(NoThumbnail::NoPicture)));
    let refused = peer.call::<EditBegin>(&of(&image)).await?.unwrap_err();
    assert_eq!(refused, Refused::Said(NotEditable::NotForThis));
    let act = |entry: &EntrySummary, action| ActionParams::of(&entry.id, entry.revision, action);
    let refused = peer
        .call::<Action>(&act(&text, EntryAction::OpenUrl))
        .await?;
    assert_eq!(refused, Err(Refused::Said(NotActed::NotForThis)));
    let nowhere = ActionParams {
        session_id: Some("nobody's".into()),
        ..act(&text, EntryAction::Paste)
    };
    let refused = peer.call::<Action>(&nowhere).await?;
    assert_eq!(refused, Err(Refused::Said(NotActed::NoSession)));
    let refused = peer.call::<Action>(&act(&text, EntryAction::Paste)).await?;
    let field = field_name!("session_id");
    let rule = Rule::Missing;
    assert_eq!(refused, Err(Refused::Invalid { field, rule }));
    assert_eq!(session.screen.published(), 0);

    let uri: &[u8] = b"file:///nonexistent/made-up.txt\r\n";
    let files = copied(&session, &mut peer, "text/uri-list", uri).await?;
    let refused = peer
        .call::<Action>(&act(&files, EntryAction::OpenFile))
        .await?;
    assert_eq!(refused, Err(Refused::Said(NotActed::FileGone)));
    assert!(session.effects().is_empty());
    session.shutdown().await
}

#[tokio::test]
async fn what_is_too_large_is_refused_with_the_most_there_is() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let small = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let large = vec![b'x'; LIMIT as usize + 1].leak();
    let large = copied(&session, &mut peer, "text/plain", large).await?;
    let limit = SettingsUpdate {
        max_entry_bytes: Some(LIMIT),
        ..SettingsUpdate::default()
    };
    peer.call::<UpdateSettings>(&limit).await?.map_err(no)?;
    let copy = ActionParams::of(&large.id, large.revision, EntryAction::Copy);
    let refused = peer.call::<Action>(&copy).await?;
    // The limit holds for what there is, and what is there too long ago may be gone.
    if history(&mut peer).await?.total == 2 {
        assert_eq!(
            refused,
            Err(Refused::Said(NotActed::TooLarge { most: LIMIT }))
        );
    } else {
        assert_eq!(refused, Err(Refused::Said(NotActed::Entry(NoEntry::Gone))));
    }
    let value = "x".repeat(LIMIT as usize + 1);
    let publish = PublishTextParams {
        text: Secret::new(value.clone()),
    };
    let refused = peer.call::<PublishText>(&publish).await?;
    assert_eq!(
        refused,
        Err(Refused::Said(NotPublished::TooLarge { most: LIMIT }))
    );
    let edit = edit(&mut peer, &small).await?;
    let refused = peer
        .call::<EditCommit>(&commit(&edit, &value, None))
        .await?;
    let most = Refused::Said(NotSaved::TooLarge { most: LIMIT });
    assert_eq!(refused.unwrap_err(), most);
    session.shutdown().await
}

#[tokio::test]
async fn an_edit_says_why_it_is_not_saved() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let text = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let first = edit(&mut peer, &text).await?;
    let second = edit(&mut peer, &text).await?;
    let nowhere = commit(&first, "new", Some("nobody's"));
    let refused = peer.call::<EditCommit>(&nowhere).await?.unwrap_err();
    assert_eq!(refused, Refused::Said(NotSaved::NoSession));
    // It is still open.
    let saved = peer
        .call::<EditCommit>(&commit(&first, "new", None))
        .await?;
    saved.map_err(no)?;
    for (edit, why) in [
        (&first, NotSaved::NoEdit),
        (&second, NotSaved::Entry(NoEntry::Changed)),
        (&second, NotSaved::NoEdit),
    ] {
        let refused = peer
            .call::<EditCommit>(&commit(edit, "newer", None))
            .await?;
        assert_eq!(refused.unwrap_err(), Refused::Said(why));
    }
    session.shutdown().await
}

#[tokio::test]
async fn a_page_is_over_when_the_history_has_changed() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    copied(&session, &mut peer, "text/plain", b"one").await?;
    copied(&session, &mut peer, "text/plain", b"two").await?;
    let page = |page| QueryParams {
        page,
        limit: 1,
        ..QueryParams::default()
    };
    let first = peer.call::<HistoryQuery>(&page(Page::First)).await?;
    let first = first.map_err(no)?;
    let next = first.next.unwrap();
    let second = peer.call::<HistoryQuery>(&page(next)).await?.map_err(no)?;
    assert_eq!(second.entries[0].preview, "one");
    let mut another = session.peer().await?;
    let over = Err(Refused::Said(NoPage::CursorOver));
    assert_eq!(another.call::<HistoryQuery>(&page(next)).await?, over);
    copied(&session, &mut peer, "text/plain", b"three").await?;
    assert_eq!(peer.call::<HistoryQuery>(&page(next)).await?, over);
    let search = SearchParams {
        revision: Some(first.revision),
        ..SearchParams::default()
    };
    let over = Err(Refused::Said(NoPage::CursorOver));
    assert_eq!(peer.call::<HistorySearch>(&search).await?, over);
    session.shutdown().await
}

#[tokio::test]
async fn what_belongs_to_nobody_or_is_over_is_not_known() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let params = |id: &str| SessionParams {
        session_id: id.into(),
    };
    let not_known = Err(Refused::Said(NoSession::NotKnown));
    let refused = peer.call::<SessionHidden>(&params("nobody's")).await?;
    assert_eq!(refused, not_known);
    let begun = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    // Nothing waits for it before the window is hidden.
    let refused = peer.call::<SessionWait>(&params(&begun.id)).await?;
    assert_eq!(refused, not_known);
    let wipe = WipeParams {
        challenge_id: "nobody's".into(),
        response: WIPE.into(),
    };
    let over = Err(Refused::Said(NotWiped::ChallengeOver));
    assert_eq!(peer.call::<WipeCommit>(&wipe).await?, over);
    let challenge = peer.call::<WipePrepare>(&()).await?.map_err(no)?;
    let wipe = WipeParams {
        challenge_id: challenge.id,
        ..wipe
    };
    let mut another = session.peer().await?;
    assert_eq!(another.call::<WipeCommit>(&wipe).await?, over);

    let which = OperationParams {
        operation_id: "nobody's".into(),
    };
    let refused = peer.call::<OperationStatus>(&which).await?;
    assert_eq!(refused, Err(Refused::Said(NoOperation::NotKnown)));
    let refused = peer.call::<CancelOperation>(&which).await?;
    assert_eq!(refused, Err(Refused::Said(NotCancelled::NotKnown)));
    let mut steps = peer.watch::<Operation>(&which.operation_id).await?;
    let refused = Ended::Refused(Refused::Said(NoOperation::NotKnown));
    assert_eq!(steps.end().await?, refused);
    session.shutdown().await
}

#[tokio::test]
async fn only_one_picture_is_chosen_at_a_time_and_a_choice_can_be_ended() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let region = InteractiveScreenshot {
        mode: ScreenshotMode::Region,
        annotate: false,
    };
    let mut asked = peer.ask::<Interactive>(&region).await?;
    let begun = asked.answer().await?.map_err(no)?;
    let mut steps = asked.then();
    let refused = peer.call::<Interactive>(&region).await?;
    assert_eq!(refused, Err(Refused::Said(NoScreenshot::OneRuns)));
    let which = OperationParams {
        operation_id: begun.id,
    };
    let cancelled = peer.call::<CancelOperation>(&which).await?.map_err(no)?;
    assert_eq!(cancelled.status, Status::Cancelled);
    assert_eq!(steps.until(|it| it.status.is_over()).await?, cancelled);
    assert_eq!(steps.end().await?, Ended::Finished);
    let again = peer.call::<CancelOperation>(&which).await?;
    assert_eq!(again, Err(Refused::Said(NotCancelled::TooLate)));
    // The person gives up themselves.
    session.choose(false)?;
    let mut asked = peer.ask::<Interactive>(&region).await?;
    asked.answer().await?.map_err(no)?;
    let last = asked.then().until(|it| it.status.is_over()).await?;
    assert_eq!(last.status, Status::Cancelled);
    assert_eq!(session.screen.published(), 0);
    session.shutdown().await
}

#[tokio::test]
async fn a_choice_that_is_not_stored_or_not_followed_is_told_apart() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let stored = session.root.path().join("state/clip-daemon/recording");
    let mut captures = peer.watch::<CaptureChanged>(&()).await?;
    assert!(captures.state().await?.verified);
    // A folder where the file should be.
    fs::remove_file(&stored)?;
    fs::create_dir_all(stored.join("made-up"))?;
    let refused = peer.call::<SetPaused>(&PAUSE).await?;
    fs::remove_dir_all(&stored)?;
    assert_eq!(refused, Err(Refused::Said(NotSwitched::NotStored)));
    // It is paused all the same, and nobody says that this is what was chosen.
    let told = captures.until(|it| it.error.is_some()).await?;
    assert!(!told.verified && !told.desired_paused, "{told:?}");

    peer.call::<SetPaused>(&PAUSE).await?.map_err(no)?;
    captures.until(|it| it.paused == Some(true)).await?;
    // Nothing to record from.
    session.screen.end();
    let refused = peer.call::<SetPaused>(&RESUME).await?;
    assert_eq!(refused, Err(Refused::Said(NotSwitched::NotFollowed)));
    let told = captures.until(|it| !it.desired_paused).await?;
    assert!(!told.verified && told.error.is_some(), "{told:?}");
    let change = SettingsUpdate {
        max_entries: Some(7),
        ..SettingsUpdate::default()
    };
    let refused = peer.call::<UpdateSettings>(&change).await?;
    assert_eq!(refused, Err(Refused::Said(NotUpdated::NotFollowed)));
    session.shutdown().await
}

/// The entries are gone, and a copy of a picture of them is not.
#[tokio::test]
async fn a_copy_that_is_left_is_told_from_an_entry_that_is_not_deleted() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let one = copied(&session, &mut peer, "text/plain", b"one").await?;
    let two = copied(&session, &mut peer, "text/plain", b"two").await?;
    // A file where the folder of the pictures should be.
    let thumbnails = session.root.path().join("cache/clip-daemon");
    if thumbnails.exists() {
        fs::remove_dir_all(&thumbnails)?;
    }
    fs::write(&thumbnails, b"made up")?;
    let delete = ActionParams::of(&one.id, one.revision, EntryAction::Delete);
    let refused = peer.call::<Action>(&delete).await?;
    assert_eq!(refused, Err(Refused::Said(NotActed::CopyLeft)));
    assert_eq!(history(&mut peer).await?.total, 1);
    let delete = DeleteEntriesParams {
        entries: vec![EntryTarget {
            opaque_id: two.id,
            expected_revision: two.revision,
        }],
    };
    let refused = peer.call::<DeleteEntries>(&delete).await?;
    assert_eq!(refused, Err(Refused::Said(NotDeleted::CopyLeft)));
    assert_eq!(history(&mut peer).await?.total, 0);
    session.shutdown().await
}

/// The daemon gives shorter names, so nothing that is longer is one of its own.
#[tokio::test]
async fn no_name_of_an_entry_is_empty_or_longer_than_there_is() -> Result<()> {
    fn why<T, E>(answer: Answer<T, E>) -> Option<(FieldName, Rule)> {
        match answer {
            Err(Refused::Invalid { field, rule }) => Some((field, rule)),
            _ => None,
        }
    }
    let (mut session, mut peer) = Session::recording().await?;
    let length = Rule::Length {
        least: 1,
        most: 128,
    };
    for (id, rule) in [
        ("x".repeat(129), Some(length)),
        (String::new(), Some(Rule::Empty)),
        ("x".repeat(128), None),
    ] {
        let named = |field| rule.clone().map(|rule| (field, rule));
        let entry = EntryParams {
            entry_id: id.clone(),
            revision: None,
        };
        let own = named(field_name!("entry_id"));
        assert_eq!(why(peer.call::<Details>(&entry).await?), own);
        assert_eq!(why(peer.call::<EditBegin>(&entry).await?), own);
        let thumbnail = ThumbnailParams {
            entry_id: id.clone(),
            revision: None,
            edge: None,
        };
        assert_eq!(why(peer.call::<Thumbnail>(&thumbnail).await?), own);
        let action = ActionParams::of(&id, 1, EntryAction::Copy);
        assert_eq!(why(peer.call::<Action>(&action).await?), own);
        let entries = vec![EntryTarget {
            opaque_id: id,
            expected_revision: 1,
        }];
        let delete = DeleteEntriesParams { entries };
        let deleted = peer.call::<DeleteEntries>(&delete).await?;
        assert_eq!(why(deleted), named(field_name!("entries.opaque_id")));
    }
    session.shutdown().await
}
