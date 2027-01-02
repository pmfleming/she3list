//! Every method and every stream of the declaration, once.
use anyhow::Result;
use clip_api::{
    WIPE,
    clipboard::{
        Action, CancelOperation, CaptureChanged, DeleteEntries, Details, EditBegin, EditCancel,
        EditCommit, GetSettings, HistoryChanged, HistoryQuery, HistoryRevision, HistorySearch,
        Interactive, Method, Operation, OperationStatus, Publish, PublishFiles, PublishSensitive,
        PublishText, Screenshot, SessionBegin, SessionEnd, SessionHidden, SessionWait, SetPaused,
        Stream, Thumbnail, UpdateSettings, WipeCommit, WipePrepare,
    },
    model::{EntryKind, HistoryState, OperationKind, OperationStatus as Status, SessionState},
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryAction,
        EntryParams, EntryTarget, OperationParams, PauseParams, QueryParams, SearchParams,
        SessionParams, ThumbnailParams, WipeParams,
    },
    refusals::NotCancelled,
};
use shelllist_daemon_core::{
    api::Call as _,
    socket::{Ended, Refused, Secret},
};

use crate::support::{Session, copied, no, png, until};

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_handler() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ident, $params:expr) => {{
            served.push($method::NAME);
            peer.call::<$method>(&$params).await?.map_err(no)?
        }};
    }
    let mut captures = session.peer().await?;
    let mut captures = captures.watch::<CaptureChanged>(&()).await?;
    assert_eq!(captures.state().await?.paused, Some(true));
    let on = PauseParams {
        paused: false,
        private_mode: false,
    };
    assert!(!ask!(SetPaused, on).paused);
    captures.until(|it| it.paused == Some(false)).await?;

    let text = copied(&session, &mut peer, "text/plain", b"made-up text").await?;
    let image = copied(&session, &mut peer, "image/png", png().leak()).await?;
    assert_eq!((text.kind, image.kind), (EntryKind::Text, EntryKind::Image));
    let of = |id: &str| EntryParams {
        entry_id: id.into(),
        revision: None,
    };
    let page = ask!(HistoryQuery, QueryParams::default());
    assert_eq!(
        (page.total, page.current.unwrap().id),
        (2, image.id.clone())
    );
    let search = SearchParams {
        query: "MADE".into(),
        ..SearchParams::default()
    };
    // What is found in time comes first, and the rest to whoever asks again.
    served.push(HistorySearch::NAME);
    let found = until("the search is over", async || {
        let found = peer.call::<HistorySearch>(&search).await?.map_err(no)?;
        Ok(found.complete.then_some(found))
    });
    assert_eq!(found.await?.entries[0].id, text.id);
    let revision = ask!(HistoryRevision, ());
    assert_eq!(
        (revision.revision, revision.seal),
        (page.revision, page.seal)
    );
    let details = ask!(Details, of(&text.id));
    assert_eq!(details.text.unwrap().reveal_secret(), "made-up text");
    let thumbnail = ThumbnailParams {
        entry_id: image.id.clone(),
        revision: None,
        edge: Some(64),
    };
    let thumbnail = ask!(Thumbnail, thumbnail);
    assert!(thumbnail.path.reveal_secret().is_file());

    let edit = ask!(EditBegin, of(&text.id));
    assert_eq!(edit.value.reveal_secret(), "made-up text");
    let commit = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new("another text".into()),
        paste_session_id: None,
    };
    let committed = ask!(EditCommit, commit);
    assert!(committed.publication.published, "{committed:?}");
    let edit_id = peer.call::<EditBegin>(&of(&text.id)).await?.map_err(no)?.id;
    assert!(ask!(EditCancel, EditCancelParams { edit_id }));

    let window = ask!(SessionBegin, ());
    assert!(window.target_available);
    let window = SessionParams {
        session_id: window.id,
    };
    let details = peer.call::<Details>(&of(&text.id)).await?.map_err(no)?;
    let paste = ActionParams {
        session_id: Some(window.session_id.clone()),
        ..ActionParams::of(&text.id, details.entry.revision, EntryAction::Paste)
    };
    let pasted = ask!(Action, paste);
    assert_eq!(pasted.kind, OperationKind::Entry(EntryAction::Paste));
    assert_eq!(pasted.status, Status::PastePrepared);
    assert!(session.effects().is_empty(), "before the window is hidden");
    assert_eq!(ask!(SessionHidden, window).state, SessionState::Hidden);
    assert_eq!(ask!(SessionWait, window).state, SessionState::Finished);
    assert_eq!(session.effects(), ["paste"]);
    assert_eq!(ask!(SessionEnd, window).state, SessionState::Ended);

    let taken = ask!(Screenshot, Screenshot::example());
    assert_eq!(taken.status, Status::Completed);
    let mut asked = peer.ask::<Interactive>(&Interactive::example()).await?;
    served.push(Interactive::NAME);
    let begun = asked.answer().await?.map_err(no)?;
    assert_eq!(begun.status, Status::Started);
    let which = OperationParams {
        operation_id: begun.id.clone(),
    };
    assert_eq!(ask!(OperationStatus, which).id, begun.id);
    session.choose(true)?;
    let mut steps = asked.then();
    let done = steps.until(|it| it.status.is_over()).await?;
    assert_eq!(done.status, Status::Completed, "{done:?}");
    assert!(done.revision > begun.revision);
    assert_eq!(steps.end().await?, Ended::Finished);
    served.push(CancelOperation::NAME);
    let late = peer.call::<CancelOperation>(&which).await?;
    assert_eq!(late, Err(Refused::Said(NotCancelled::TooLate)));

    for (published, kind) in [
        (ask!(Publish, Publish::example()), OperationKind::Publish),
        (
            ask!(PublishText, PublishText::example()),
            OperationKind::Publish,
        ),
        (
            ask!(PublishSensitive, PublishSensitive::example()),
            OperationKind::PublishSensitive,
        ),
        (
            ask!(PublishFiles, PublishFiles::example()),
            OperationKind::PublishFiles,
        ),
    ] {
        assert_eq!(
            (published.kind, published.status),
            (kind, Status::Completed)
        );
    }
    until("the files can be pasted", async || {
        let types = session.screen.pastable().unwrap_or_default();
        Ok(types.contains(&"text/uri-list".into()).then_some(()))
    })
    .await?;

    let change = UpdateSettings::example();
    let updated = ask!(UpdateSettings, change);
    assert_eq!(Some(updated.settings.max_entries), change.max_entries);
    let settings = ask!(GetSettings, ());
    assert_eq!(settings.history, Some(updated.settings));
    assert_eq!(settings.capture.paused, Some(false));

    let image = peer.call::<Details>(&of(&image.id)).await?.map_err(no)?;
    let delete = DeleteEntriesParams {
        entries: vec![EntryTarget {
            opaque_id: image.entry.id,
            expected_revision: image.entry.revision,
        }],
    };
    assert_eq!(ask!(DeleteEntries, delete).kind, OperationKind::DeleteMany);

    let mut histories = peer.watch::<HistoryChanged>(&()).await?;
    let HistoryState::Readable(before) = histories.state().await? else {
        anyhow::bail!("no history");
    };
    let challenge = ask!(WipePrepare, ());
    let wipe = WipeParams {
        challenge_id: challenge.id,
        response: WIPE.into(),
    };
    let wiped = ask!(WipeCommit, wipe);
    assert_eq!((wiped.status, wiped.warning), (Status::Completed, None));
    histories
        .until(|it| matches!(it, HistoryState::Readable(it) if it.seal.revision > before.seal.revision))
        .await?;
    let mut steps = peer.watch::<Operation>(&begun.id).await?;
    assert_eq!(steps.state().await?, done);
    assert_eq!(steps.end().await?, Ended::Finished);

    let mut declared: Vec<_> = Method::ALL.iter().map(|it| it.name()).collect();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);
    assert_eq!(Stream::ALL.len(), 3);
    session.shutdown().await
}
