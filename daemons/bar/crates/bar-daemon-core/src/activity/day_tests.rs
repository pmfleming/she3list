use std::collections::HashMap;

use bar_api::activity::calendar::{ActivityRange, QueryRange as Asked};
use chrono::Days;
use shelllist_daemon_core::api::Call as _;

use super::QueryRange;
use crate::activity::{
    agenda::Catalog,
    agenda_projection::{Projection, date},
    agenda_store::model::{
        Capabilities, EventDetails, ItemKind, Record, Schedule, TaskDetails, validate,
    },
};

const START: &str = "2026-01-01";
const DAYS: u64 = 370;

/// An item on the days from one to another, counted from the start of the range.
fn item(id: String, kind: ItemKind, (first, last): (u64, u64)) -> Record {
    let day = |n| {
        let day = date(START).unwrap() + Days::new(n);
        Some(day.to_string())
    };
    Record {
        id,
        kind,
        source_id: "local".into(),
        source_uid: None,
        revision: 1,
        title: "Plan".into(),
        notes: String::new(),
        links: Vec::new(),
        created_unix_ms: 1,
        modified_unix_ms: 1,
        capabilities: Capabilities::default(),
        schedule: Schedule {
            start_date: day(first),
            end_date: day(last),
            ..Schedule::default()
        },
        event: (kind == ItemKind::Event).then(EventDetails::default),
        task: (kind == ItemKind::Task).then(TaskDetails::default),
    }
}

fn read(items: Vec<Record>) -> ActivityRange {
    let projection = Projection {
        today: date(START).unwrap(),
        zone: chrono_tz::UTC,
    };
    let from = projection.midnight(projection.today).unwrap();
    let to = from + i64::try_from(DAYS).unwrap() * 86_400_000;
    let range = QueryRange::new(from, to, &projection.zone).unwrap();
    let catalog = Catalog::new(items, &projection);
    range.read(&catalog, &HashMap::new(), &projection).unwrap()
}

/// As many entries as there may be, each on every day, or as large as one may be.
#[test]
fn the_most_items_fit_an_answer_which_says_how_many_it_leaves_out() {
    let lasting = |n| item(format!("todo-{n:05}"), ItemKind::Task, (0, DAYS - 1));
    let large = |n: u64| {
        let day = n % DAYS;
        let mut item = item(format!("event-{n:05}"), ItemKind::Event, (day, day));
        item.title = "t".repeat(4096);
        item.event.as_mut().unwrap().location = "l".repeat(8192);
        validate(&item).unwrap();
        item
    };
    for (name, items) in [
        ("lasting", (0..20_000).map(lasting).collect::<Vec<_>>()),
        ("large", (0..3_000).map(large).collect()),
    ] {
        let all = items.len();
        let range = read(items);
        assert_eq!(range.busy_dates.len(), 370, "{name}: none looks free");
        let answer = Asked::write_answer(&Ok(range.clone()));
        let answer = answer.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(answer.length() > Asked::MOST_ANSWER / 2, "{name}");
        let shown = range.events.len() + range.todos.len();
        assert_eq!(shown + range.left_out as usize, all, "{name}");
    }
}

/// Whoever asks for the days after the last one that is whole gets the rest.
#[test]
fn what_is_left_out_comes_after_what_is_there() {
    let large = |n: u64| {
        let mut item = item(format!("event-{n:05}"), ItemKind::Event, (n / 8, n / 8));
        item.title = "t".repeat(4096);
        item.event.as_mut().unwrap().location = "l".repeat(8192);
        item
    };
    let range = read((0..2_000).rev().map(large).collect());
    assert!(range.left_out > 0);
    let there: Vec<_> = range.events.iter().map(|event| event.id.clone()).collect();
    let first: Vec<_> = (0..there.len()).map(|n| format!("event-{n:05}")).collect();
    assert_eq!(there, first);
    let named = range.days.values().map(|day| day.event_ids.len());
    assert_eq!(named.sum::<usize>(), there.len());
}

#[test]
fn an_ordinary_range_is_whole() {
    let items = vec![
        item("two-days".into(), ItemKind::Event, (1, 2)),
        item("todo".into(), ItemKind::Task, (2, 2)),
    ];
    let range = read(items);
    assert_eq!(range.left_out, 0);
    assert_eq!(range.busy_dates, ["2026-01-02", "2026-01-03"]);
    assert_eq!(range.days["2026-01-02"].event_ids, ["two-days"]);
    assert_eq!(range.days["2026-01-03"].event_ids, ["two-days"]);
    assert_eq!(range.days["2026-01-03"].todo_ids, ["todo"]);
}
