//! `activity-daemon` as a process of its own: every method and every stream over its socket, the
//! refusals, and its stores. The time zone, the location service and all folders are made up.
//! It is the one that nobody can keep from asking for a forecast, so whether there is one, or a
//! city that was looked up, is nothing that a test here expects.
#[path = "activity/services.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the made-up location service says what the real one does, as JSON"
)]
pub mod services;

use std::{fs, os::unix::fs::PermissionsExt as _, path::Path, process::Stdio};

use anyhow::{Context as _, Result, ensure};
use bar_api::activity::{
    self, ActivityChanged, ActivityDaemon, ActivityState, Method, Refresh, Snapshot,
    agenda::{self, *},
    calendar::{self, *},
    location::{self, *},
};
use bar_api::published::Published;
use services::Mood;
use shelllist_daemon_core::{
    api::{Call as _, Daemon as _, Watch as _},
    field_name,
    socket::{Answer, Body, Ended, FieldName, Never, NotDone, Refused, Rule, Unknown},
};
use tokio::{process::Child, time::timeout};

use crate::support::{self, Session, falls_behind, no, peer::PATIENCE, terminate};

type Peer = support::peer::Peer<ActivityDaemon>;

const DAEMON: &str = env!("CARGO_BIN_EXE_activity-daemon");

fn start(session: &Session) -> Result<Child> {
    session.start(Path::new(DAEMON))
}

/// The daemon knows the time zone, which it reads after its socket is there.
async fn ready(session: &Session) -> Result<Peer> {
    let mut peer = session.peer(ActivityDaemon).await?;
    let mut states = peer.watch::<TimezoneChanged>(&()).await?;
    states.until(|it| it.available).await?;
    Ok(peer)
}

/// The file of the owner with the calendars and the clocks, before the daemon is started.
fn configure(session: &Session, file: &str) -> Result<()> {
    let folder = session.root.path().join("config/bar-daemon");
    fs::create_dir_all(&folder)?;
    Ok(fs::write(folder.join("activity.json"), file)?)
}

fn place(name: &str, timezone: &str) -> Place {
    Place {
        name: name.into(),
        country: "Portugal".into(),
        region: String::new(),
        timezone: timezone.into(),
        latitude: 41.15,
        longitude: -8.61,
    }
}

fn porto() -> Place {
    place("Porto", "Europe/Lisbon")
}

fn control(name: &str, revision: u64) -> ControlRequest {
    ControlRequest {
        request_id: name.into(),
        revision,
    }
}

fn manual(name: &str, revision: u64) -> ManualRequest {
    ManualRequest {
        request_id: name.into(),
        revision,
        place: porto(),
    }
}

fn day(date: &str) -> Schedule {
    Schedule {
        start_date: Some(date.into()),
        end_date: Some(date.into()),
        ..Schedule::default()
    }
}

fn create(name: &str, item: NewItem) -> Create {
    Create {
        request_id: name.into(),
        item,
    }
}

fn receipt(name: &str) -> Receipt {
    Receipt {
        request_id: name.into(),
    }
}

fn retitle(name: &str, id: &str, expected_revision: u64) -> Patch {
    Patch {
        request_id: name.into(),
        id: id.into(),
        expected_revision,
        patch: ItemPatch {
            title: Some("Release".into()),
            ..ItemPatch::default()
        },
    }
}

fn january() -> MarkersRequest {
    MarkersRequest {
        from_date: "2026-01-01".into(),
        to_date: "2026-01-31".into(),
    }
}

fn hour() -> TypedSchedule {
    TypedSchedule {
        mode: ScheduleMode::Timed,
        start_text: "2026-01-15T09:00:00+00:00".into(),
        end_text: "2026-01-15T10:00:00+00:00".into(),
        timezone: "Europe/Lisbon".into(),
    }
}

/// The name of the field that is wrong, and the rule.
fn invalid<T, E>(answer: Answer<T, E>) -> Option<(FieldName, Rule)> {
    match answer {
        Err(Refused::Invalid { field, rule }) => Some((field, rule)),
        _ => None,
    }
}

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let authority = services::serve_location(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<ActivityChanged>(&()).await?;
    let agenda = |it: &ActivityState| it.agenda.as_ref().map(|it| it.timezone.clone());
    let timezone = Some("Europe/Lisbon".into());
    states.until(|it| agenda(it) == timezone).await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ty, $params:expr) => {{
            served.push(<$method>::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    let all = ask!(Snapshot, ()).map_err(no)?;
    assert_eq!(all.timezone.timezone, "Europe/Lisbon");
    let today = all.activity.agenda.as_ref().context("no agenda")?;
    assert_eq!(today.timezone, "Europe/Lisbon");
    assert!(all.activity.locations.iter().any(|it| it.home));
    ask!(Refresh, ()).map_err(no)?;

    let schedule = ask!(ReadSchedule, hour()).map_err(no)?;
    let (from, to) = (1_768_467_600_000, 1_768_471_200_000);
    assert_eq!(schedule.start_unix_ms, Some(from));
    assert_eq!(schedule.end_unix_ms, Some(to));
    let task = NewItem {
        notes: "Example".into(),
        schedule,
        ..NewItem::new(ItemKind::Task, "Write release")
    };
    let created = ask!(CreateItem, create("task-1", task)).map_err(no)?;
    let task = created.item.clone().context("no item")?;
    assert_eq!((task.revision, task.notes.as_str()), (1, "Example"));
    let kept = ask!(ReadReceipt, receipt("task-1")).map_err(no)?;
    assert_eq!(kept, Some(created));
    let get = Get {
        id: task.id.clone(),
    };
    assert_eq!(ask!(GetItem, get).map_err(no)?.item, task);
    let found = ask!(List, ListRequest::default()).map_err(no)?;
    assert_eq!(found.items.len(), 1);
    let mut days = ask!(MarkDays, january()).map_err(no)?.days;
    assert_eq!(days.len(), 31);
    days.retain(|day| day.event || day.task);
    assert_eq!(days.len(), 1);
    assert_eq!((days[0].date.as_str(), days[0].task), ("2026-01-15", true));
    let patched = ask!(PatchItem, retitle("patch-1", &task.id, 1)).map_err(no)?;
    let patched = patched.item.context("no item")?;
    assert_eq!((patched.title.as_str(), patched.revision), ("Release", 2));
    assert_eq!(patched.notes, "Example", "what was not sent stays");
    let delete = Delete {
        request_id: "delete-1".into(),
        id: task.id.clone(),
        expected_revision: 2,
    };
    let deleted = ask!(DeleteItem, delete).map_err(no)?;
    assert_eq!(deleted.deleted_id, Some(task.id));

    let todo = CreateTodoRequest {
        title: "Plan".into(),
        due_unix_ms: None,
        // One that is due is on every day from today on.
        due_date: Some("2100-01-15".into()),
        priority: 2,
    };
    let todo = ask!(CreateTodo, todo).map_err(no)?;
    assert_eq!((todo.priority, todo.completed), (2, false));
    let range = RangeRequest {
        from_unix_ms: 4_103_654_400_000,
        to_unix_ms: 4_103_740_800_000,
    };
    let range = ask!(QueryRange, range).map_err(no)?;
    assert_eq!(range.todos.len(), 1);
    assert_eq!(
        range.days["2100-01-15"].todo_ids,
        std::slice::from_ref(&todo.id)
    );
    let done = CompleteTodoRequest {
        id: todo.id.clone(),
        completed: true,
    };
    assert!(ask!(CompleteTodo, done).map_err(no)?.completed);
    ask!(DeleteTodo, TodoRequest { id: todo.id }).map_err(no)?;

    let add = Add {
        place: porto(),
        revision: 1,
    };
    let added = ask!(AddLocation, add).map_err(no)?;
    let rows = &added.activity.locations;
    let row = rows.iter().find(|it| it.id == added.id).context("no row")?;
    assert!(row.removable && row.place == Some(porto()));
    let remove = Remove {
        id: added.id.clone(),
        revision: 2,
    };
    let removed = ask!(RemoveLocation, remove).map_err(no)?;
    let mut rows = removed.activity.locations.iter();
    assert!(rows.all(|it| it.id != added.id));
    let lisbon = Search {
        query: "Lisbon".into(),
    };
    let looked_up = ask!(SearchLocations, lisbon);
    assert!(
        matches!(
            looked_up,
            Ok(_) | Err(Refused::Said(NotSearched::Unreachable))
        ),
        "{looked_up:?}"
    );

    let now = ask!(LocationStatus, ()).map_err(no)?;
    assert_eq!(now, *authority.control());
    let now = ask!(SetManualLocation, manual("1", 1)).map_err(no)?;
    assert!(now.manual && now.effective_place == Some(porto()));
    let now = ask!(ReturnToAutomaticLocation, control("2", 2)).map_err(no)?;
    assert!(!now.manual);
    ask!(DetectLocation, control("3", 3)).map_err(no)?;
    authority.control().paused = true;
    let now = ask!(ResumeLocation, control("4", 4)).map_err(no)?;
    assert!(!now.paused && now.revision == 5);
    let asked = authority.asked();
    let intents: Vec<_> = asked.iter().map(|it| it["intent"].as_str()).collect();
    assert_eq!(intents, [None, None, Some("detect"), Some("resume")]);

    let tables = [
        Method::ALL.iter().map(|it| it.name()).collect::<Vec<_>>(),
        calendar::Method::ALL.iter().map(|it| it.name()).collect(),
        agenda::Method::ALL.iter().map(|it| it.name()).collect(),
        location::Method::ALL.iter().map(|it| it.name()).collect(),
    ];
    let mut declared = tables.concat();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);

    peer.watch::<ActivityChanged>(&()).await?.state().await?;
    peer.watch::<TimezoneChanged>(&()).await?.state().await?;
    let streams = [
        activity::Stream::ALL.iter().map(|it| it.name()).collect(),
        calendar::Stream::ALL.iter().map(|it| it.name()).collect(),
        agenda::Stream::ALL.iter().map(|it| it.name()).collect(),
        location::Stream::ALL
            .iter()
            .map(|it| it.name())
            .collect::<Vec<_>>(),
    ];
    assert_eq!(
        streams.concat(),
        [ActivityChanged::NAME, TimezoneChanged::NAME]
    );
    drop(peer);
    terminate(&mut daemon).await
}

/// Every watch begins with the whole state, what changes follows, and the end is told.
#[tokio::test]
async fn a_watch_begins_with_the_state_and_hears_what_changes() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let authority = services::serve_location(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut panel = session.peer(ActivityDaemon).await?;
    let mut agendas = panel.watch::<ActivityChanged>(&()).await?;
    let first = agendas.until(|it| it.agenda.is_some()).await?;
    assert_eq!(first.incomplete_todo_count, 0);
    let task = NewItem::new(ItemKind::Task, "Plan");
    peer.call::<CreateItem>(&create("1", task))
        .await?
        .map_err(no)?;
    let told = agendas.until(|it| it.incomplete_todo_count == 1).await?;
    assert_eq!(told.publication.epoch, first.publication.epoch);
    assert!(told.publication.revision > first.publication.revision);

    let mut zones = panel.watch::<TimezoneChanged>(&()).await?;
    let at = |revision| {
        move |it: &Published<TimezoneState>| {
            it.location_control
                .as_ref()
                .is_some_and(|it| it.revision == revision)
        }
    };
    zones.until(at(1)).await?;
    let changed = peer.call::<SetManualLocation>(&manual("1", 1)).await?;
    let changed = changed.map_err(no)?;
    let told = zones.until(at(2)).await?;
    assert_eq!(told.location_control.as_ref(), Some(&changed));
    let accepted = told.accepted_location.as_ref().context("no location")?;
    assert_eq!(accepted.source, LocationSource::Manual);
    // And what somebody else does with the location service.
    authority.control().revision = 9;
    services::tell(&session, &authority).await?;
    zones.until(at(9)).await?;
    terminate(&mut daemon).await?;
    assert_eq!(zones.end().await?, Ended::Closing);
    assert_eq!(agendas.end().await?, Ended::Closing);
    Ok(())
}

/// Each says what is wrong, and none of them has done anything.
#[tokio::test]
async fn the_agenda_refuses_with_a_reason() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let task = || NewItem::new(ItemKind::Task, "Plan");
    let first = create("1", task());
    let created = peer.call::<CreateItem>(&first).await?.map_err(no)?;
    let again = peer.call::<CreateItem>(&first).await?.map_err(no)?;
    assert_eq!(again, created, "the same change is made once");
    let task_id = created.item.context("no item")?.id;
    let event = create("2", NewItem::new(ItemKind::Event, "Release"));
    let event = peer.call::<CreateItem>(&event).await?.map_err(no)?;
    let event_id = event.item.context("no item")?.id;

    let said = |why| Some(Refused::Said(why));
    let other = create("1", NewItem::new(ItemKind::Task, "Another"));
    let refused = peer.call::<CreateItem>(&other).await?;
    assert_eq!(refused.err(), said(NotChanged::NameUsed));
    let refused = peer.call::<PatchItem>(&retitle("3", &task_id, 7)).await?;
    assert_eq!(refused.err(), said(NotChanged::Changed));
    let refused = peer.call::<PatchItem>(&retitle("3", "x", 1)).await?;
    assert_eq!(refused.err(), said(NotChanged::NotFound));
    let complete = CompleteTodoRequest {
        id: event_id.clone(),
        completed: true,
    };
    let refused = peer.call::<CompleteTodo>(&complete).await?;
    assert_eq!(refused.err(), said(NotChanged::OtherKind));
    let none = TodoRequest { id: "x".into() };
    let refused = peer.call::<DeleteTodo>(&none);
    assert_eq!(refused.await?.err(), said(NotChanged::NotFound));
    let refused = peer.call::<GetItem>(&Get { id: "x".into() }).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotRead::NotFound)));
    let none = peer.call::<ReadReceipt>(&receipt("3")).await?;
    assert_eq!(
        none.map_err(no)?,
        None,
        "a refused change leaves no receipt"
    );

    // A page of a list that changed meanwhile.
    let one = ListRequest {
        limit: Some(1),
        ..ListRequest::default()
    };
    let page = peer.call::<List>(&one).await?.map_err(no)?;
    let next = ListRequest {
        cursor: page.next_cursor,
        ..one
    };
    let last = peer.call::<List>(&next).await?.map_err(no)?;
    assert_eq!((last.items.len(), last.next_cursor), (1, None));
    peer.call::<CreateItem>(&create("4", task()))
        .await?
        .map_err(no)?;
    let refused = peer.call::<List>(&next).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotRead::Changed)));

    let untitled = create("5", NewItem::new(ItemKind::Task, " "));
    let (field, _) = invalid(peer.call::<CreateItem>(&untitled).await?).context("taken")?;
    assert_eq!(field, field_name!("title"));
    let linked = NewItem {
        links: vec![Link {
            id: "link".into(),
            label: "Notes".into(),
            url: "file:///private".into(),
        }],
        ..task()
    };
    let refused = peer.call::<CreateItem>(&create("5", linked)).await?;
    let expected = Some((field_name!("links.url"), Rule::Form));
    assert_eq!(invalid(refused), expected);
    let backwards = MarkersRequest {
        from_date: "2026-01-31".into(),
        to_date: "2026-01-01".into(),
    };
    assert!(invalid(peer.call::<MarkDays>(&backwards).await?).is_some());
    let wrong = ListRequest {
        day: Some("tomorrow".into()),
        ..ListRequest::default()
    };
    let refused = invalid(peer.call::<List>(&wrong).await?);
    assert_eq!(refused, Some((field_name!("day"), Rule::Form)));
    let backwards = RangeRequest {
        from_unix_ms: 2,
        to_unix_ms: 1,
    };
    assert!(invalid(peer.call::<QueryRange>(&backwards).await?).is_some());
    // The clock is put forward from one to two that night.
    let skipped = TypedSchedule {
        start_text: "2026-03-29T01:30:00+00:00".into(),
        end_text: String::new(),
        ..hour()
    };
    let refused = peer.call::<ReadSchedule>(&skipped).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotATime::NotOnTheClock)));
    let typed = TypedSchedule {
        start_text: "soon".into(),
        ..hour()
    };
    assert!(invalid(peer.call::<ReadSchedule>(&typed).await?).is_some());

    let all = peer.call::<List>(&ListRequest::default()).await?;
    assert_eq!(all.map_err(no)?.items.len(), 3);
    drop(peer);
    terminate(&mut daemon).await
}

#[tokio::test]
async fn cities_are_saved_by_their_revision_and_looked_up_one_at_a_time() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let add = |place, revision| Add { place, revision };
    let remove = |id: &str, revision| Remove {
        id: id.into(),
        revision,
    };
    let refused = peer.call::<AddLocation>(&add(porto(), 9)).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotSaved::Changed)));
    let nowhere = add(place("Nowhere", "Nowhere/Example"), 1);
    let (field, _) = invalid(peer.call::<AddLocation>(&nowhere).await?).context("taken")?;
    assert_eq!(field, field_name!("place.timezone"));
    let refused = peer.call::<RemoveLocation>(&remove("city:x", 1)).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotSaved::NotFound)));
    let home = remove("weather:home", 1);
    let refused = peer.call::<RemoveLocation>(&home).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotSaved::Protected)));
    let state = peer.call::<Snapshot>(&()).await?.map_err(no)?.activity;
    let catalog = state.state.location_catalog.context("no catalog")?;
    assert_eq!((catalog.revision, catalog.writable), (1, true));

    let short = Search { query: "x".into() };
    let refused = invalid(peer.call::<SearchLocations>(&short).await?);
    let rule = Rule::Length {
        least: 2,
        most: 120,
    };
    assert_eq!(refused, Some((field_name!("query"), rule)));
    // Both at once, and only one of them asks the service on the internet.
    let lisbon = Search {
        query: "Lisbon".into(),
    };
    let mut other = session.peer(ActivityDaemon).await?;
    let (one, two) = tokio::join!(
        peer.call::<SearchLocations>(&lisbon),
        other.call::<SearchLocations>(&lisbon)
    );
    let busy = Err(Refused::NotDone(NotDone::Busy));
    let (one, two) = (one? == busy, two? == busy);
    assert!(one != two, "one is busy: {one}, {two}");
    drop((peer, other));
    terminate(&mut daemon).await
}

#[tokio::test]
async fn the_location_service_refuses_in_its_words_and_the_daemon_in_types() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let said = |why| Some(Refused::Said(why));
    let refused = peer.call::<LocationStatus>(&()).await?;
    assert_eq!(refused.err(), said(NotLocated::NotRunning));
    let refused = peer.call::<DetectLocation>(&control("1", 1)).await?;
    assert_eq!(refused.err(), said(NotLocated::NotRunning));

    let authority = services::serve_location(&session).await?;
    authority.is(Mood::Denying);
    let refused = peer.call::<LocationStatus>(&()).await?;
    assert_eq!(refused.err(), said(NotLocated::NotAllowed));
    let refused = peer.call::<DetectLocation>(&control("1", 1)).await?;
    assert_eq!(refused.err(), said(NotLocated::NotAllowed));
    authority.is(Mood::Willing);
    let refused = peer.call::<DetectLocation>(&control("1", 7)).await?;
    assert_eq!(refused.err(), said(NotLocated::Changed));
    authority.control().paused = true;
    let refused = peer.call::<SetManualLocation>(&manual("1", 1)).await?;
    assert_eq!(refused.err(), said(NotLocated::Paused));
    let refused = invalid(peer.call::<DetectLocation>(&control("", 1)).await?);
    assert_eq!(refused, Some((field_name!("request_id"), Rule::Empty)));
    let wrong = ManualRequest {
        place: place("Nowhere", "Nowhere/Example"),
        ..manual("1", 1)
    };
    let refused = peer.call::<SetManualLocation>(&wrong).await?;
    let (field, _) = invalid(refused).context("taken")?;
    assert_eq!(field, field_name!("place.timezone"));
    assert!(authority.asked().is_empty());

    // It went there, and nobody can say what became of it until the state is read again.
    authority.is(Mood::Silent);
    let refused = peer.call::<ResumeLocation>(&control("1", 1)).await?;
    let unconfirmed = Refused::Unknown(Unknown::Unconfirmed);
    assert_eq!(refused.err(), Some(unconfirmed));
    let now = peer.call::<LocationStatus>(&()).await?.map_err(no)?;
    assert_eq!(now.operation_id.as_deref(), Some("1"));
    drop(peer);
    terminate(&mut daemon).await
}

/// What cannot be read stays as it is. Nothing of its content is in an answer.
#[tokio::test]
async fn a_store_that_cannot_be_opened_is_told_and_left_alone() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let folder = session.root.path().join("state/bar-daemon");
    fs::create_dir_all(&folder)?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
    let old = folder.join("todos.json");
    let broken = br#"[{"id": "private-value""#;
    fs::write(&old, broken)?;
    fs::set_permissions(&old, fs::Permissions::from_mode(0o600))?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<ActivityChanged>(&()).await?;
    let state = states.until(|it| it.error.is_some()).await?;
    let error = state.error.as_deref().unwrap_or_default();
    assert!(!error.contains("private-value"), "{error}");
    assert_eq!(state.agenda, None);
    let refused = peer.call::<List>(&ListRequest::default()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotRead::Unavailable)));
    let task = create("1", NewItem::new(ItemKind::Task, "Plan"));
    let refused = peer.call::<CreateItem>(&task).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::Unavailable)));
    let none = TodoRequest { id: "x".into() };
    let refused = peer.call::<DeleteTodo>(&none);
    let unavailable = Refused::Said(NotChanged::Unavailable);
    assert_eq!(refused.await?.err(), Some(unavailable));
    drop(peer);
    terminate(&mut daemon).await?;
    assert_eq!(fs::read(&old)?, broken);
    Ok(())
}

/// Without a time zone nobody knows which day it is.
#[tokio::test]
async fn without_a_time_zone_there_is_no_agenda() -> Result<()> {
    let session = Session::new().await?;
    let mut command = session.command(Path::new(DAEMON));
    command.env("TZ", "Nowhere/Example").arg("daemon");
    let mut daemon = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut peer = session.peer(ActivityDaemon).await?;
    let refused = peer.call::<List>(&ListRequest::default()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotRead::NoTimezone)));
    let refused = peer.call::<MarkDays>(&january()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotRead::NoTimezone)));
    let state = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert!(!state.timezone.available && state.activity.agenda.is_none());
    drop(peer);
    terminate(&mut daemon).await
}

/// What was answered is there after a crash, and the next daemon tells it.
#[tokio::test]
async fn a_change_that_was_answered_survives_a_crash() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let before = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let item = NewItem {
        schedule: day("2026-01-15"),
        ..NewItem::new(ItemKind::Task, "Plan")
    };
    let item = create("1", item);
    let created = peer.call::<CreateItem>(&item).await?.map_err(no)?;
    daemon.kill().await?;
    assert!(peer.call::<Snapshot>(&()).await.is_err());

    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let kept = peer.call::<ReadReceipt>(&receipt("1")).await?;
    assert_eq!(kept.map_err(no)?.as_ref(), Some(&created));
    let again = peer.call::<CreateItem>(&item).await?;
    assert_eq!(again.map_err(no)?, created, "it is not made twice");
    let after = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(after.activity.incomplete_todo_count, 1);
    let (old, new) = (&before.activity.publication, &after.activity.publication);
    assert_ne!(old.epoch, new.epoch);
    drop(peer);
    terminate(&mut daemon).await
}

/// A second daemon of the same session ends, and the first one notices nothing.
#[tokio::test]
async fn a_second_daemon_ends_before_it_touches_anything() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let status = timeout(PATIENCE, start(&session)?.wait()).await??;
    ensure!(!status.success());
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    drop(peer);
    terminate(&mut daemon).await
}

/// Every change of the agenda is a state with all clocks of the world that the owner wrote down.
#[tokio::test]
async fn whoever_falls_behind_hears_what_it_missed_and_then_the_whole_state() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let clock = format!(
        r#"{{"timezone": "Europe/Lisbon", "label": "{}"}}"#,
        "x".repeat(1000)
    );
    let clocks = vec![clock; 100].join(",");
    configure(&session, &format!(r#"{{"world_clocks": [{clocks}]}}"#))?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<ActivityChanged>(&()).await?;
    let read = states.until(|it| it.world_clocks.len() == 100 && it.agenda.is_some());
    read.await?;
    falls_behind::<_, Snapshot, ActivityChanged, _>(&session, ActivityDaemon, async |number| {
        let item = NewItem::new(ItemKind::Task, "Plan");
        let task = create(&number.to_string(), item);
        peer.call::<CreateItem>(&task).await?.map_err(no)?;
        Ok(())
    })
    .await?;
    drop(peer);
    terminate(&mut daemon).await
}

/// A calendar with more than one answer holds: what does not fit is counted.
#[tokio::test]
async fn the_largest_answer_arrives() -> Result<()> {
    const ALL: usize = 1500;
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut calendar = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n");
    let (title, place) = ("t".repeat(4000), "p".repeat(8000));
    for number in 0..ALL {
        let (month, day) = (number % 12 + 1, number % 28 + 1);
        calendar += &format!(
            "BEGIN:VEVENT\r\nUID:{number}\r\nDTSTAMP:20260101T000000Z\r\n\
             DTSTART;VALUE=DATE:2026{month:02}{day:02}\r\nSUMMARY:{title}\r\n\
             LOCATION:{place}\r\nEND:VEVENT\r\n"
        );
    }
    calendar += "END:VCALENDAR\r\n";
    let file = session.root.path().join("calendar.ics");
    fs::write(&file, calendar)?;
    let path = file.display();
    let source = format!(r#"{{"id": "work", "kind": "ics-file", "path": "{path}"}}"#);
    configure(&session, &format!(r#"{{"calendar_sources": [{source}]}}"#))?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<ActivityChanged>(&()).await?;
    let read = states.until(|it| it.event_count > 0 || it.error.is_some());
    let read = read.await?;
    assert_eq!(
        (read.error.as_deref(), &read.sources[0].error),
        (None, &None)
    );
    let year = RangeRequest {
        from_unix_ms: 1_767_225_600_000,
        to_unix_ms: 1_798_761_600_000,
    };
    let answer = peer.call::<QueryRange>(&year).await?;
    let length = QueryRange::write_answer(&answer)?.length();
    assert!(length > QueryRange::MOST_ANSWER / 16 * 15, "{length}");
    let range = answer.map_err(no)?;
    assert!(range.left_out > 0);
    assert_eq!(range.events.len() + range.left_out as usize, ALL);
    drop(peer);
    terminate(&mut daemon).await
}

/// What no typed caller sends is refused, and one that does not read any more harms only itself.
#[tokio::test]
async fn nonsense_is_refused_and_a_caller_that_hangs_harms_nobody() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let most = CreateItem::MOST_PARAMS;
    let long = NewItem::new(ItemKind::Task, "x".repeat(most as usize));
    for (method, body, expected) in [
        (
            CreateItem::NUMBER,
            Body::write(&create("1", long), u32::MAX)?,
            NotDone::TooLarge { most },
        ),
        (u16::MAX, Body::write(&(), 0)?, NotDone::NotServed),
        (
            CreateItem::NUMBER,
            Body::write(&[0xff_u8; 3], 3)?,
            NotDone::Unreadable,
        ),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }
    let mut hanging = session.peer(ActivityDaemon).await?;
    let mut states = hanging.watch::<ActivityChanged>(&()).await?;
    states.state().await?;
    hanging.hang();
    for _ in 0..200 {
        hanging.ask::<Snapshot>(&()).await?;
    }
    let task = create("1", NewItem::new(ItemKind::Task, "Plan"));
    peer.call::<CreateItem>(&task).await?.map_err(no)?;
    drop(peer);
    terminate(&mut daemon).await
}

/// What keeps two writers of the same to-dos apart is the lock of their store, also where the
/// second daemon has a socket of its own. It needs no session bus to start.
#[tokio::test]
async fn only_one_daemon_writes_the_same_agenda() -> Result<()> {
    let session = Session::new().await?;
    services::serve_timezone(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let plan = create("1", NewItem::new(ItemKind::Task, "Plan"));
    peer.call::<CreateItem>(&plan).await?.map_err(no)?;

    let folder = session.root.path().join("run-2");
    fs::create_dir(&folder)?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
    let mut command = session.command(Path::new(DAEMON));
    command
        .arg("daemon")
        .env("XDG_RUNTIME_DIR", &folder)
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut second = command.spawn()?;
    let socket = folder.join(format!("{}.sock", ActivityDaemon::SOCKET));
    let mut other = support::within(async || {
        let peer = support::peer::Peer::open(ActivityDaemon, &socket).await;
        Ok(peer.ok())
    })
    .await?;
    let mut states = other.watch::<TimezoneChanged>(&()).await?;
    states.until(|it| it.available).await?;
    let mut states = other.watch::<ActivityChanged>(&()).await?;
    let state = states.until(|it| it.error.is_some()).await?;
    assert_eq!(state.agenda, None);
    let later = create("2", NewItem::new(ItemKind::Task, "Later"));
    let refused = other.call::<CreateItem>(&later).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotChanged::Unavailable)));

    peer.call::<CreateItem>(&create("3", NewItem::new(ItemKind::Task, "Pack")))
        .await?
        .map_err(no)?;
    let listed = peer.call::<List>(&ListRequest::default()).await?;
    let listed = listed.map_err(no)?;
    let mut titles: Vec<_> = listed.items.iter().map(|it| it.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Pack", "Plan"]);
    drop((peer, other));
    terminate(&mut second).await?;
    terminate(&mut daemon).await
}
