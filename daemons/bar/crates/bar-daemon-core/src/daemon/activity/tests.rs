//! The daemon over a real socket in a folder of the test. Its stores are in that folder too, and
//! nothing asks for a forecast.
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Result, anyhow, ensure};
use bar_api::activity::{
    Refresh,
    agenda::{
        Capabilities, Create, CreateItem, Delete, DeleteItem, Get, GetItem, ItemKind, ItemPatch,
        List, ListRequest, MarkDays, Marker, MarkersRequest, NewItem, NotChanged, NotRead, Patch,
        PatchItem, ReadReceipt, Receipt, TaskDetails,
    },
};
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};

use super::*;

use super::super::peer::PATIENCE;
use shelllist_daemon_core::socket::Refused;

type Peer = super::super::peer::Peer<api::ActivityDaemon>;

struct Bench {
    folder: tempfile::TempDir,
    daemon: Arc<ActivityDaemon>,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<()>>,
}

impl Bench {
    /// In a folder that may have files already.
    async fn start(folder: tempfile::TempDir) -> Result<Self> {
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700))?;
        let listener = FrameListener::bind(folder.path(), api::ActivityDaemon::SOCKET).await?;
        let state = StateStore::for_component(Component::Activity);
        let activity = ActivityService::in_dir(state.clone(), folder.path()).await;
        let daemon = Arc::new(ActivityDaemon::new(state, activity));
        let (stop, stopped) = oneshot::channel();
        let limits = FrameLimits::default();
        let serving = tokio::spawn(listener.serve(Arc::clone(&daemon), limits, async {
            let _ = stopped.await;
        }));
        Ok(Self {
            folder,
            daemon,
            stop,
            serving,
        })
    }

    async fn peer(&self) -> Result<Peer> {
        let socket = format!("{}.sock", api::ActivityDaemon::SOCKET);
        let socket: PathBuf = self.folder.path().join(socket);
        Peer::open(api::ActivityDaemon, &socket).await
    }

    async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.serving.await??;
        timeout(PATIENCE, self.daemon.end()).await?
    }
}

fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow!("refused: {refused:?}")
}

fn task(name: &str, title: &str) -> Create {
    Create {
        request_id: name.into(),
        item: NewItem::new(ItemKind::Task, title),
    }
}

/// Who began it may be gone: what the store has taken is told to everybody, and the daemon does
/// not go away before.
#[tokio::test]
async fn a_change_is_made_and_told_also_when_its_caller_is_gone() -> Result<()> {
    let bench = Bench::start(tempfile::tempdir()?).await?;
    let mut peer = bench.peer().await?;
    let mut states = peer.watch::<ActivityChanged>(&()).await?;
    states.state().await?;
    let begin = async |name: &str| {
        let activity = Arc::clone(&bench.daemon.activity);
        let new = task(name, "Committed after the caller left");
        let change = async move { activity.agenda_create(new.request_id, new.item).await };
        let mut waiting = std::pin::pin!(bench.daemon.work.change::<_, NotChanged>(change));
        assert!(futures::poll!(waiting.as_mut()).is_pending());
        // It is dropped before its task has run even once.
    };
    begin("first").await;
    states.until(|it| it.incomplete_todo_count == 1).await?;
    let receipt = |name: &str| Receipt {
        request_id: name.into(),
    };
    let receipt = peer.call::<ReadReceipt>(&receipt("first")).await?;
    let made = receipt.map_err(no)?.context("no receipt")?;
    let list = peer.call::<List>(&ListRequest::default()).await?;
    let ids: Vec<_> = list
        .map_err(no)?
        .items
        .into_iter()
        .map(|it| it.id)
        .collect();
    assert_eq!(ids, [made.item.context("no item")?.id]);

    begin("second").await;
    let state = bench.daemon.state.clone();
    drop((peer, states));
    bench.stop().await?;
    assert_eq!(state.read(|it| it.activity.incomplete_todo_count).await, 2);
    Ok(())
}

/// A calendar that is a file can be read and not changed. When it changes by itself, what was
/// shown before is not mixed with it, and when it cannot be read any more, it stays as it was.
#[tokio::test]
async fn a_calendar_file_is_read_only_and_survives_its_own_errors() -> Result<()> {
    const TRIP: &str = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:trip\nSUMMARY:Trip\n\
        DTSTART;VALUE=DATE:20261231\nDTEND;VALUE=DATE:20270102\nEND:VEVENT\nEND:VCALENDAR\n";
    let folder = tempfile::tempdir()?;
    let calendar = folder.path().join("calendar.ics");
    fs::write(&calendar, TRIP)?;
    let config = folder.path().join("config.json");
    let source = serde_json::json!({
        "id": "travel", "name": "旅行".repeat(2000), "kind": "ics-file", "path": calendar,
    });
    let sources = serde_json::json!({"calendar_sources": [source]});
    fs::write(&config, sources.to_string())?;
    let bench = Bench::start(folder).await?;
    let mut peer = bench.peer().await?;
    let mut panel = bench.peer().await?;
    let mut states = panel.watch::<ActivityChanged>(&()).await?;
    let mut refresh = async |peer: &mut Peer| -> Result<ActivityState> {
        let asked = peer.call::<Refresh>(&()).await?.map_err(no)?;
        assert!(asked.syncing, "it says that it is at work");
        states.until(|it| it.syncing).await?;
        Ok(states.until(|it| !it.syncing).await?.state)
    };
    let before = refresh(&mut peer).await?;

    let new_year = || ListRequest {
        day: Some("2027-01-01".into()),
        ..ListRequest::default()
    };
    let read = peer.call::<List>(&new_year()).await?.map_err(no)?;
    assert_eq!(read.diagnostics, api::agenda::SourceDiagnostics::default());
    let trip = read.items[0].clone();
    // The end of a calendar file is the day after, and is made the last one just once.
    assert_eq!(trip.schedule.end_date.as_deref(), Some("2027-01-01"));
    assert_eq!(trip.capabilities, Capabilities::default());
    assert_eq!(trip.source_uid.as_deref(), Some("trip"));
    let days = MarkersRequest {
        from_date: "2026-12-30".into(),
        to_date: "2027-01-02".into(),
    };
    let marked = peer.call::<MarkDays>(&days).await?.map_err(no)?;
    let expected = [
        ("2026-12-30", false),
        ("2026-12-31", true),
        ("2027-01-01", true),
        ("2027-01-02", false),
    ];
    let expected = expected.map(|(date, event)| Marker {
        date: date.into(),
        event,
        task: false,
    });
    assert_eq!(marked.days, expected);
    let not_there = Refused::Said(NotChanged::NotFound);
    let patch = Patch {
        request_id: "patch".into(),
        id: trip.id.clone(),
        expected_revision: 1,
        patch: ItemPatch {
            title: Some("Do not write".into()),
            ..ItemPatch::default()
        },
    };
    let refused = peer.call::<PatchItem>(&patch).await?;
    assert_eq!(refused.err(), Some(not_there.clone()));
    let delete = Delete {
        request_id: "delete".into(),
        id: trip.id.clone(),
        expected_revision: 1,
    };
    let refused = peer.call::<DeleteItem>(&delete).await?;
    assert_eq!(refused.err(), Some(not_there));
    assert_eq!(refresh(&mut peer).await?.agenda, before.agenda);

    // The file changes, and a page of before has no next one any more.
    let local = peer
        .call::<CreateItem>(&task("local", "Unscheduled"))
        .await?;
    let local = local.map_err(no)?;
    let one = |cursor| ListRequest {
        limit: Some(1),
        cursor,
        ..ListRequest::default()
    };
    let page = peer.call::<List>(&one(None)).await?.map_err(no)?;
    assert!(page.next_cursor.is_some());
    let moved = TRIP
        .replace("SUMMARY:Trip", "SUMMARY:Changed trip")
        .replace("20270102", "20270103")
        .replace("20261231", "20270101");
    fs::write(&calendar, &moved)?;
    refresh(&mut peer).await?;
    let changed = peer.call::<List>(&new_year()).await?.map_err(no)?;
    let accepted = changed.items[0].clone();
    assert_eq!((&*accepted.title, &accepted.id), ("Changed trip", &trip.id));
    assert!(changed.catalog_revision > page.catalog_revision);
    assert!(accepted.revision > trip.revision);
    let get = |id: &str| Get { id: id.into() };
    let item = peer.call::<GetItem>(&get(&trip.id)).await?.map_err(no)?;
    let first = item.item.schedule.start_date;
    assert_eq!(first.as_deref(), Some("2027-01-01"));
    let stale = peer.call::<List>(&one(page.next_cursor)).await?;
    assert_eq!(stale.err(), Some(Refused::Said(NotRead::Changed)));
    let receipt = Receipt {
        request_id: "local".into(),
    };
    let kept = peer.call::<ReadReceipt>(&receipt).await?.map_err(no)?;
    assert_eq!(
        kept.as_ref(),
        Some(&local),
        "a receipt is never written anew"
    );

    // It cannot be read any more. What was read stays, and everything says so.
    let forever = moved.replace("trip\n", "trip\nRRULE:FREQ=DAILY\n");
    fs::write(&calendar, forever)?;
    let state = refresh(&mut peer).await?;
    let error = state.sources[0].error.clone().context("no error")?;
    assert!(
        error.contains("unsupported iCalendar recurrence"),
        "{error}"
    );
    let read = peer.call::<List>(&new_year()).await?.map_err(no)?;
    assert_eq!(read.items, [accepted]);
    assert_eq!(read.catalog_revision, changed.catalog_revision);
    assert_eq!(read.diagnostics.failing_source_count, 1);
    let error = read.diagnostics.source_error.clone().context("no error")?;
    assert!(error.len() <= 1024 && error.contains("旅行"), "{error}");
    let marked = peer.call::<MarkDays>(&days).await?.map_err(no)?;
    assert_eq!(marked.diagnostics, read.diagnostics);
    assert!(marked.days[2].event);

    // The items of the daemon itself are changed as before.
    let item = local.item.context("no item")?;
    let done = Patch {
        request_id: "done".into(),
        id: item.id.clone(),
        expected_revision: item.revision,
        patch: ItemPatch {
            task: Some(TaskDetails {
                completed: true,
                ..TaskDetails::default()
            }),
            ..ItemPatch::default()
        },
    };
    let done = peer.call::<PatchItem>(&done).await?.map_err(no)?;
    assert!(
        done.item
            .and_then(|it| it.task)
            .is_some_and(|it| it.completed)
    );

    fs::write(&config, "{}")?;
    refresh(&mut peer).await?;
    let read = peer.call::<List>(&new_year()).await?.map_err(no)?;
    assert_eq!(read.items, []);
    let gone = peer.call::<GetItem>(&get(&trip.id)).await?;
    assert_eq!(gone.err(), Some(Refused::Said(NotRead::NotFound)));
    drop((peer, panel));
    bench.stop().await
}

async fn bus() -> Result<(tokio::process::Child, String)> {
    let config = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = config.join("../../tests/authorization-session.conf");
    let mut bus = tokio::process::Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(config)
        .args(["--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(bus.stdout.take().context("no output")?).lines();
    let address = timeout(Duration::from_secs(3), lines.next_line()).await??;
    Ok((bus, address.context("no address")?))
}

/// The daemon that all of them once were writes the same to-dos. Neither waits for the other
/// one, and neither takes its name away.
#[tokio::test]
async fn the_daemon_and_an_old_one_exclude_each_other() -> Result<()> {
    let (_bus, address) = bus().await?;
    let connect = || zbus::connection::Builder::address(address.as_str()).build();
    let (old, new) = (connect().await?, connect().await?);
    old.request_name(LEGACY_NAME).await?;
    let error = reserve_legacy_name(&new).await.unwrap_err();
    ensure!(error.to_string().contains("legacy bar-daemon"), "{error}");
    let proxy = zbus::fdo::DBusProxy::new(&new).await?;
    let owner = proxy.get_name_owner(LEGACY_NAME.try_into()?).await?;
    assert_eq!(
        Some(owner.as_str()),
        old.unique_name().map(|it| it.as_str())
    );

    old.release_name(LEGACY_NAME).await?;
    reserve_legacy_name(&new).await?;
    let asked = old.request_name_with_flags(LEGACY_NAME, RequestNameFlags::DO_NOT_QUEUE);
    assert!(matches!(asked.await, Err(zbus::Error::NameTaken)));
    Ok(())
}
