//! The largest messages, against the limits that the api promises for them, and a reader that
//! does not take its answers.
use std::fmt::Debug;

use anyhow::{Result, ensure};
use clip_api::{
    ClipDaemon, MAX_CONTENT_BYTES, MAX_FILES, MAX_QUERY_LIMIT, MAX_TEXT_BYTES, MOST_PAGE_BYTES,
    clipboard::{
        Action, CaptureChanged, Details, EditBegin, EditCommit, HistoryChanged, HistoryQuery,
        HistoryRevision, Interactive, Operation, OperationStatus, Publish, SetPaused,
        UpdateSettings,
    },
    model::{
        CaptureState, EntryDetails, EntryKind, EntrySummary, HistoryState,
        OperationStatus as Status,
    },
    params::{
        ActionParams, EditCommitParams, EntryAction, EntryParams, InteractiveScreenshot,
        OperationParams, PauseParams, PublishParams, QueryParams, ScreenshotMode, SettingsUpdate,
    },
    refusals::{NoOperation, NotPublished},
};
use shelllist_daemon_core::{
    api::{Call as _, WatchOf},
    socket::{Ended, Event, Refused, Secret},
};
use tokio::time::{Duration, Instant, sleep, timeout};

use crate::support::{
    Peer, Session, Slow, copied, history, no,
    peer::{PATIENCE, Watching},
    until,
};

/// The whole content of the clipboard, and not a byte more.
const MOST: usize = MAX_CONTENT_BYTES;

async fn allow_the_largest(peer: &mut Peer) -> Result<()> {
    let most = SettingsUpdate {
        max_entry_bytes: Some(MOST as u64),
        ..SettingsUpdate::default()
    };
    let settings = peer.call::<UpdateSettings>(&most).await?.map_err(no)?;
    ensure!(settings.settings.max_entry_bytes == MOST as u64);
    Ok(())
}

fn content(bytes: usize) -> PublishParams {
    PublishParams {
        // As long as one may be.
        mime: format!("application/{}", "x".repeat(255 - "application/".len())),
        bytes: Secret::new(vec![0xff; bytes].into()),
    }
}

/// It goes through the socket to the clipboard, and from there into the history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_largest_content_is_published_and_a_byte_more_is_not() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    allow_the_largest(&mut peer).await?;
    let published = peer.call::<Publish>(&content(MOST)).await?.map_err(no)?;
    assert_eq!(published.status, Status::Completed);
    let types = session.screen.pastable().unwrap();
    assert_eq!(types, [content(0).mime]);

    // Refused by the limit of the clipboard, which the settings cannot raise.
    let refused = peer.call::<Publish>(&content(MOST + 1)).await?;
    let most = MOST as u64;
    assert_eq!(refused, Err(Refused::Said(NotPublished::TooLarge { most })));
    // Nobody even sends what is larger than any message.
    assert!(peer.call::<Publish>(&content(MOST + 4096)).await.is_err());
    assert_eq!(session.screen.published(), 1);
    // The connection is as good as before.
    peer.call::<HistoryRevision>(&()).await?.map_err(no)?;
    session.shutdown().await
}

/// What a program with a text of 64 MiB copies is stored, and only its start is ever sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_largest_entry_is_told_by_its_start() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    allow_the_largest(&mut peer).await?;
    let text = vec![b'x'; MOST].leak();
    let entry = copied(&session, &mut peer, "text/plain", text).await?;
    assert_eq!(entry.byte_size, MOST as u64);
    let params = EntryParams {
        entry_id: entry.id,
        revision: Some(entry.revision),
    };
    let details = peer.call::<Details>(&params).await?.map_err(no)?;
    assert!(details.preview_truncated);
    assert!(details.text.unwrap().reveal_secret().len() <= MAX_TEXT_BYTES);
    session.shutdown().await
}

/// A text of the most that can be edited goes both ways, in letters of four bytes.
#[tokio::test]
async fn the_largest_text_is_edited_whole() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let text = "🦀".repeat(MAX_TEXT_BYTES / 4).leak();
    let entry = copied(&session, &mut peer, "text/plain", text.as_bytes()).await?;
    let params = EntryParams {
        entry_id: entry.id,
        revision: Some(entry.revision),
    };
    let edit = peer.call::<EditBegin>(&params).await?.map_err(no)?;
    assert_eq!(edit.value.reveal_secret(), text);
    let value = "é".repeat(MAX_TEXT_BYTES / 2);
    let commit = EditCommitParams {
        edit_id: edit.id,
        value: Secret::new(value.clone()),
        paste_session_id: None,
    };
    let committed = peer.call::<EditCommit>(&commit).await?.map_err(no)?;
    assert_eq!(committed.entry.text.unwrap().reveal_secret(), &value);
    session.shutdown().await
}
/// An address writes some bytes as three, and its last part is the name once more: what says so
/// must fit, as the edit is done by then.
#[tokio::test]
async fn the_longest_lists_of_files_are_told_and_edited() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let one = |start: &str| start.to_owned() + &"{".repeat(MAX_TEXT_BYTES - start.len());
    let many = |start: &str| {
        let line = one(start)[..MAX_TEXT_BYTES / MAX_FILES - 1].to_owned() + "\n";
        line.repeat(MAX_FILES)
    };
    let check = |told: EntryDetails, text: &str, files: usize| {
        assert_eq!(told.text.unwrap().reveal_secret(), text);
        assert_eq!(told.files.len(), files);
        assert!(
            told.files
                .iter()
                .all(|file| file.uri.reveal_secret().ends_with("%7B"))
        );
    };
    for (text, files) in [
        (one("file:///"), 1),
        (many("file:///"), MAX_FILES),
        (one("a:/"), 1),
        (many("a:/"), MAX_FILES),
    ] {
        let list = text.clone().leak().as_bytes();
        let entry = copied(&session, &mut peer, "text/uri-list", list).await?;
        let params = EntryParams {
            entry_id: entry.id,
            revision: None,
        };
        check(
            peer.call::<Details>(&params).await?.map_err(no)?,
            &text,
            files,
        );
        // In a plain text only the addresses of files are addresses.
        if !text.starts_with("file:") {
            continue;
        }
        let entry = copied(&session, &mut peer, "text/plain", b"made up").await?;
        let params = EntryParams {
            entry_id: entry.id,
            revision: None,
        };
        let edit = peer.call::<EditBegin>(&params).await?.map_err(no)?;
        let commit = EditCommitParams {
            edit_id: edit.id,
            value: Secret::new(text.clone()),
            paste_session_id: None,
        };
        let committed = peer.call::<EditCommit>(&commit).await?.map_err(no)?;
        assert!(committed.publication.published, "{committed:?}");
        check(committed.entry, &text, files);
    }
    session.shutdown().await
}

/// Two hundred entries with the longest names, types and previews there are.
#[tokio::test]
async fn the_largest_page_fits() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let mime: &str = format!("text/x-{}", "y".repeat(89)).leak();
    // The daemon records what is there when it looks, so each has to be seen.
    for n in 0..=MAX_QUERY_LIMIT {
        let text = format!("{n:03} {}", "🦀".repeat(200)).leak();
        copied(&session, &mut peer, mime, text.as_bytes()).await?;
    }
    let page = history(&mut peer).await?;
    assert_eq!(page.entries.len(), MAX_QUERY_LIMIT);
    assert!(page.next.is_some() && page.current.is_some());
    for entry in &page.entries {
        assert_eq!(entry.kind, EntryKind::Text);
        assert!(entry.preview.len() > 240 && entry.preview.len() <= 256);
    }
    let length = HistoryQuery::write_answer(&Ok(page))?.length() as usize;
    assert!(length > 60_000, "{length}: no large page");
    assert!(length <= MOST_PAGE_BYTES, "{length}");
    assert!(MOST_PAGE_BYTES as u32 <= HistoryQuery::MOST_ANSWER);
    session.shutdown().await
}

/// Somebody who reads too slowly is told how much they have missed, and then how it is.
/// Everybody else hears each change meanwhile.
async fn a_slow_reader_misses<W: WatchOf<ClipDaemon, Part = ()>>(
    mut change: impl AsyncFnMut(&mut Peer, &mut Watching<W>, &EntrySummary, usize) -> Result<W::State>,
) -> Result<()>
where
    W::State: Debug + PartialEq,
    W::Refused: Debug + PartialEq,
{
    let (mut session, mut healthy) = Session::recording().await?;
    let text = "🦀".repeat(MAX_TEXT_BYTES / 4).leak();
    let entry = copied(&session, &mut healthy, "text/plain", text.as_bytes()).await?;
    let (reader, mut slow) = Slow::peer(&session).await?;
    let mut theirs = slow.watch::<W>(&()).await?;
    theirs.state().await?;
    let mut ours = healthy.watch::<W>(&()).await?;
    let mut now = ours.state().await?;
    reader.reads_only(0);
    // More than lies between the two, and than they read before the end.
    let params = EntryParams {
        entry_id: entry.id.clone(),
        revision: None,
    };
    let mut asked = Vec::new();
    for _ in 0..8 {
        asked.push(slow.ask::<Details>(&params).await?);
    }
    // More than may wait for somebody.
    let mut read = Instant::now();
    for count in 0..20 {
        // An answer now and then, or the daemon would take them for somebody who hangs: it
        // gives each of them 5 seconds.
        if read.elapsed() > Duration::from_secs(2) {
            reader.reads_only(MAX_TEXT_BYTES as u64);
            read = Instant::now();
        }
        now = change(&mut healthy, &mut ours, &entry, count).await?;
    }
    reader.reads_everything();
    for mut asked in asked {
        asked.answer().await?.map_err(no)?;
    }
    while let event = theirs.next().await?
        && !matches!(event, Ok(Event::Missed(1..)))
    {
        // What they had been sent before it was too much.
        assert!(matches!(event, Ok(Event::State(_))), "{event:?}");
    }
    assert_eq!(theirs.next().await?, Ok(Event::State(now)));
    session.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_reader_misses_events_and_then_has_the_whole_state() -> Result<()> {
    a_slow_reader_misses::<CaptureChanged>(async |healthy, ours, _, count| {
        let private_mode = count % 2 == 0;
        let wanted = PauseParams {
            paused: true,
            private_mode,
        };
        healthy.call::<SetPaused>(&wanted).await?.map_err(no)?;
        let is = |it: &CaptureState| it.verified && it.private_mode == private_mode;
        ours.until(|it| it.paused == Some(true) && is(it)).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_reader_misses_changes_of_the_history_and_then_has_the_last() -> Result<()> {
    let mut revision = None;
    a_slow_reader_misses::<HistoryChanged>(async |healthy, ours, entry, count| {
        let action = [EntryAction::Favorite, EntryAction::Unfavorite][count % 2];
        let seen = revision.unwrap_or(entry.revision);
        let favorite = ActionParams::of(&entry.id, seen, action);
        healthy.call::<Action>(&favorite).await?.map_err(no)?;
        let newer =
            |it: &HistoryState| matches!(it, HistoryState::Readable(it) if it.revision > seen);
        let now = ours.until(newer).await?;
        if let HistoryState::Readable(now) = &now {
            // That of the history is that of its newest change.
            revision = Some(now.revision);
        }
        Ok(now)
    })
    .await
}

/// An operation has too few states for anybody to miss one: how it ended is told to whoever
/// reads too slowly as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_reader_misses_nothing_of_an_operation() -> Result<()> {
    let (mut session, mut healthy) = Session::recording().await?;
    let text = "🦀".repeat(MAX_TEXT_BYTES / 4).leak();
    let entry = copied(&session, &mut healthy, "text/plain", text.as_bytes()).await?;
    let (reader, mut slow) = Slow::peer(&session).await?;
    let region = InteractiveScreenshot {
        mode: ScreenshotMode::Region,
        annotate: false,
    };
    let begun = slow.call::<Interactive>(&region).await?.map_err(no)?;
    let mut steps = slow.watch::<Operation>(&begun.id).await?;
    assert_eq!(steps.state().await?.status, Status::Started);
    reader.reads_only(0);
    let params = EntryParams {
        entry_id: entry.id,
        revision: None,
    };
    let mut asked = Vec::new();
    for _ in 0..8 {
        asked.push(slow.ask::<Details>(&params).await?);
    }
    let before = history(&mut healthy).await?.total;
    session.choose(true)?;
    until("the picture is there", async || {
        Ok((history(&mut healthy).await?.total > before).then_some(()))
    })
    .await?;
    reader.reads_everything();
    for mut asked in asked {
        asked.answer().await?.map_err(no)?;
    }
    let last = steps.next().await?;
    let is_last = matches!(&last, Ok(Event::State(it)) if it.status == Status::Completed);
    assert!(is_last, "{last:?}");
    assert_eq!(steps.end().await?, Ended::Finished);
    session.shutdown().await
}

/// A shell that hangs keeps nobody waiting, and what it has begun ends with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reader_that_hangs_ends_alone() -> Result<()> {
    let (mut session, mut healthy) = Session::recording().await?;
    let text = "🦀".repeat(MAX_TEXT_BYTES / 4).leak();
    let entry = copied(&session, &mut healthy, "text/plain", text.as_bytes()).await?;
    let mut changes = healthy.watch::<HistoryChanged>(&()).await?;
    changes.state().await?;
    let mut hanging = session.peer().await?;
    hanging.watch::<HistoryChanged>(&()).await?.state().await?;
    let region = InteractiveScreenshot {
        mode: ScreenshotMode::Region,
        annotate: false,
    };
    let theirs = hanging.call::<Interactive>(&region).await?.map_err(no)?;
    hanging.hang();
    let params = EntryParams {
        entry_id: entry.id,
        revision: None,
    };
    for _ in 0..8 {
        hanging.ask::<Details>(&params).await?;
    }
    // Everybody else is answered and told meanwhile, until the daemon gives up on it: then
    // the one place for a picture is free again.
    let mut reads = 0;
    let own = timeout(PATIENCE, async {
        loop {
            healthy.call::<HistoryRevision>(&()).await?.map_err(no)?;
            reads += 1;
            if let Ok(own) = healthy.call::<Interactive>(&region).await? {
                return anyhow::Ok(own);
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    ensure!(reads > 1, "nothing was waited for");
    copied(&session, &mut healthy, "text/plain", b"something else").await?;
    changes.state().await?;
    let status = |id: &str| OperationParams {
        operation_id: id.into(),
    };
    let refused = healthy.call::<OperationStatus>(&status(&theirs.id)).await?;
    assert_eq!(refused, Err(Refused::Said(NoOperation::NotKnown)));
    let mine = healthy.call::<OperationStatus>(&status(&own.id)).await?;
    assert_eq!(mine.map_err(no)?.status, Status::Started);
    let query = QueryParams::default();
    until("the page is whole", async || {
        let page = healthy.call::<HistoryQuery>(&query).await?.map_err(no)?;
        Ok((page.total == 2).then_some(()))
    })
    .await?;
    session.shutdown().await
}
