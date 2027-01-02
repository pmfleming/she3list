use super::{
    agenda::*,
    agenda_projection::{Projection, date},
    agenda_store::model::*,
};
use crate::activity::refusal::refused;
use anyhow::Result;
use bar_api::activity::agenda::{
    List, ListRequest, ListResult, MarkersRequest, NotRead, SourceDiagnostics,
};
use shelllist_daemon_core::{api::Call as _, socket::Refused};
fn record(id: &str, kind: ItemKind, completed: bool, schedule: Schedule) -> Record {
    Record {
        id: id.into(),
        kind,
        source_id: "local".into(),
        source_uid: None,
        revision: 1,
        title: id.into(),
        notes: String::new(),
        links: vec![],
        schedule,
        created_unix_ms: 1,
        modified_unix_ms: 1,
        capabilities: Capabilities {
            write: true,
            delete: true,
            complete: kind == ItemKind::Task,
        },
        event: (kind == ItemKind::Event).then(EventDetails::default),
        task: (kind == ItemKind::Task).then(|| TaskDetails {
            completed,
            ..TaskDetails::default()
        }),
    }
}
fn request(day: Option<&str>) -> ListRequest {
    ListRequest {
        day: day.map(str::to_owned),
        ..ListRequest::default()
    }
}
#[test]
fn all_endpoint_cases_types_and_completion_states_share_list_and_marker_membership() {
    let p = Projection {
        today: date("2026-10-27").unwrap(),
        zone: chrono_tz::UTC,
    };
    for timed in [false, true] {
        for (s, e, expected) in [
            (Some(26), Some(28), vec![26, 27, 28]),
            (None, Some(28), vec![27, 28]),
            (Some(26), None, vec![26, 27]),
            (None, Some(26), vec![]),
            (Some(28), None, vec![]),
            (None, None, vec![]),
        ] {
            let schedule: Schedule = if timed {
                let ms = |n| {
                    date(&format!("2026-10-{n}"))
                        .unwrap()
                        .and_hms_opt(12, 0, 0)
                        .unwrap()
                        .and_utc()
                        .timestamp_millis()
                };
                Schedule {
                    mode: ScheduleMode::Timed,
                    start_unix_ms: s.map(ms),
                    end_unix_ms: e.map(ms),
                    timezone: Some("UTC".into()),
                    ..Schedule::default()
                }
            } else {
                Schedule {
                    start_date: s.map(|n| format!("2026-10-{n}")),
                    end_date: e.map(|n| format!("2026-10-{n}")),
                    ..Schedule::default()
                }
            };
            let records = [
                record("a", ItemKind::Event, false, schedule.clone()),
                record("b", ItemKind::Event, true, schedule.clone()),
                record("c", ItemKind::Task, false, schedule.clone()),
                record("d", ItemKind::Task, true, schedule),
            ];
            let catalog = Catalog::new(records.to_vec(), &p);
            let markers = markers(
                &catalog,
                1,
                &p,
                "UTC",
                MarkersRequest {
                    from_date: "2026-10-25".into(),
                    to_date: "2026-10-29".into(),
                },
            )
            .unwrap();
            for marker in markers.days {
                let n: i32 = marker.date[8..].parse().unwrap();
                let list = list(
                    &catalog,
                    1,
                    "imports",
                    &p,
                    "UTC",
                    request(Some(&marker.date)),
                )
                .unwrap();
                assert_eq!(
                    list.items.len(),
                    if expected.contains(&n) { 4 } else { 0 },
                    "timed={timed} start={s:?} end={e:?} day={n}"
                );
                assert_eq!(marker.event, !list.items.is_empty());
                assert_eq!(marker.task, marker.event);
            }
            assert_eq!(
                list(&catalog, 1, "imports", &p, "UTC", request(None))
                    .unwrap()
                    .items
                    .len(),
                4,
                "list-only records retained"
            );
        }
    }
}
#[test]
fn ordering_search_windows_and_every_cursor_fence() {
    let p = Projection {
        today: date("2026-10-27").unwrap(),
        zone: chrono_tz::UTC,
    };
    let civil = |s: &str, e: &str| Schedule {
        start_date: Some(s.into()),
        end_date: Some(e.into()),
        ..Schedule::default()
    };
    let mut records = vec![
        record("undated", ItemKind::Task, true, Schedule::default()),
        record(
            "past-old",
            ItemKind::Event,
            false,
            civil("2026-10-20", "2026-10-21"),
        ),
        record(
            "past-new",
            ItemKind::Task,
            false,
            civil("2026-10-25", "2026-10-26"),
        ),
        record(
            "future",
            ItemKind::Task,
            true,
            civil("2026-10-28", "2026-10-29"),
        ),
        record(
            "today-z",
            ItemKind::Task,
            true,
            civil("2026-10-27", "2026-10-27"),
        ),
        record(
            "today-a",
            ItemKind::Task,
            false,
            civil("2026-10-27", "2026-10-27"),
        ),
    ];
    records[0].notes = "unique needle".into();
    let catalog = Catalog::new(records.clone(), &p);
    assert_eq!(
        Catalog::new(records.iter().rev().cloned().collect(), &p).items,
        catalog.items
    );
    let all = list(&catalog, 1, "imports", &p, "UTC", request(None)).unwrap();
    assert_eq!(
        all.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        vec![
            "today-a", "today-z", "future", "past-new", "past-old", "undated"
        ]
    );
    let first = list(
        &catalog,
        1,
        "imports",
        &p,
        "UTC",
        ListRequest {
            limit: Some(1),
            ..request(None)
        },
    )
    .unwrap();
    let cursor = first.next_cursor.unwrap();
    let next = || ListRequest {
        cursor: Some(cursor.clone()),
        limit: Some(1),
        ..request(None)
    };
    assert_eq!(
        list(&catalog, 1, "imports", &p, "UTC", next())
            .unwrap()
            .items[0]
            .id,
        "today-z"
    );
    let changed = |answer: Result<ListResult>| {
        let refused = refused::<NotRead>(answer.unwrap_err());
        assert_eq!(refused, Refused::Said(NotRead::Changed));
    };
    changed(list(&catalog, 2, "imports", &p, "UTC", next()));
    changed(list(&catalog, 1, "changed-imports", &p, "UTC", next()));
    changed(list(&catalog, 1, "imports", &p, "Europe/Berlin", next()));
    let tomorrow = Projection {
        today: p.today.succ_opt().unwrap(),
        zone: p.zone,
    };
    changed(list(&catalog, 1, "imports", &tomorrow, "UTC", next()));
    let other = ListRequest {
        query: "needle".into(),
        ..next()
    };
    changed(list(&catalog, 1, "imports", &p, "UTC", other));
    let other = ListRequest {
        day: Some("2026-10-27".into()),
        ..next()
    };
    changed(list(&catalog, 1, "imports", &p, "UTC", other));
    let found = list(
        &catalog,
        1,
        "imports",
        &p,
        "UTC",
        ListRequest {
            query: "UNIQUE needle".into(),
            limit: Some(1),
            ..request(None)
        },
    )
    .unwrap();
    assert_eq!(found.items[0].id, "undated");
    for r in &mut records {
        if let Some(t) = &mut r.task {
            t.completed = !t.completed;
        }
    }
    let toggled = list(
        &Catalog::new(records, &p),
        2,
        "imports",
        &p,
        "UTC",
        request(None),
    )
    .unwrap();
    assert_eq!(
        all.items.iter().map(|i| &i.id).collect::<Vec<_>>(),
        toggled.items.iter().map(|i| &i.id).collect::<Vec<_>>()
    );
    assert!(
        list(
            &catalog,
            1,
            "imports",
            &p,
            "UTC",
            ListRequest {
                limit: Some(101),
                ..request(None)
            }
        )
        .is_err()
    );
    assert!(
        markers(
            &catalog,
            1,
            &p,
            "UTC",
            MarkersRequest {
                from_date: "2026-01-01".into(),
                to_date: "2027-01-06".into(),
            }
        )
        .is_err()
    );
}
#[test]
fn the_longest_page_of_a_list_fits_its_answer_without_the_longer_texts() {
    let p = Projection {
        today: date("2026-10-27").unwrap(),
        zone: chrono_tz::UTC,
    };
    let records = (0..150)
        .map(|n| {
            let mut item = record(
                &format!("id-{n:03}"),
                ItemKind::Event,
                false,
                Schedule::default(),
            );
            item.title = "t".repeat(4096);
            item.notes = "private large notes".repeat(1000);
            let event = item.event.as_mut().unwrap();
            event.location = "l".repeat(8192);
            event.status = "s".repeat(128);
            event.people = vec!["not in summary".into()];
            validate(&item).unwrap();
            item
        })
        .collect();
    let catalog = Catalog::new(records, &p);
    let page = |cursor| {
        let request = ListRequest {
            cursor,
            ..request(None)
        };
        list(&catalog, 1, "imports", &p, "UTC", request).unwrap()
    };
    let mut first = page(None);
    first.diagnostics = SourceDiagnostics {
        failing_source_count: 10_000,
        source_error: Some("{1}".repeat(1024)),
    };
    let answer = List::write_answer(&Ok(first.clone())).unwrap();
    assert!(answer.length() < List::MOST_ANSWER / 4);
    let text = String::from_utf8_lossy(answer.bytes()).into_owned();
    assert!(!text.contains("private large notes") && !text.contains("not in summary"));

    let second = page(first.next_cursor);
    assert_eq!((first.items.len(), second.items.len()), (100, 50));
    assert_eq!(second.next_cursor, None);
    let items = first.items.iter().chain(&second.items);
    let ids: std::collections::HashSet<_> = items.map(|item| &item.id).collect();
    assert_eq!(ids.len(), 150);
}
#[test]
fn source_diagnostics_are_nonfatal_ordered_unicode_bounded_and_redact_input_values() {
    let label = format!("旅行\n{}", "日".repeat(2000));
    let diagnostics = source_diagnostics(
        [
            (
                label.as_str(),
                "unsupported iCalendar recurrence (RRULE): PRIVATE_ICS_CONTENT",
            ),
            ("Second", "parse iCalendar date PRIVATE_ICS_CONTENT"),
        ]
        .into_iter(),
    );
    assert_eq!(diagnostics.failing_source_count, 2);
    let message = diagnostics.source_error.unwrap();
    assert!(message.len() <= 1024);
    assert!(message.starts_with("unsupported iCalendar recurrence"));
    assert!(message.contains("旅行 "));
    assert!(message.contains("unsupported iCalendar recurrence"));
    assert!(!message.contains("PRIVATE_ICS_CONTENT"));
    assert!(!message.contains("Second"));
    assert!(!message.chars().any(char::is_control));
    for max in 0..30 {
        assert!(bounded_diagnostic("日月年\n".repeat(20).as_str(), max).len() <= max);
    }
    let healthy = source_diagnostics(std::iter::empty());
    assert_eq!(healthy, SourceDiagnostics::default());
}

#[test]
fn timed_nearest_order_retains_instant_precision_and_completion_does_not_matter() {
    let p = Projection {
        today: date("2026-10-27").unwrap(),
        zone: chrono_tz::UTC,
    };
    let timed = |start: &str, end: &str| Schedule {
        mode: ScheduleMode::Timed,
        start_unix_ms: Some(
            chrono::DateTime::parse_from_rfc3339(start)
                .unwrap()
                .timestamp_millis(),
        ),
        end_unix_ms: Some(
            chrono::DateTime::parse_from_rfc3339(end)
                .unwrap()
                .timestamp_millis(),
        ),
        timezone: Some("UTC".into()),
        ..Schedule::default()
    };
    let mut records = vec![
        record(
            "a-late",
            ItemKind::Task,
            true,
            timed("2026-10-28T23:00:00Z", "2026-10-28T23:30:00Z"),
        ),
        record(
            "z-early",
            ItemKind::Task,
            false,
            timed("2026-10-28T10:00:00Z", "2026-10-28T11:00:00Z"),
        ),
        record(
            "a-past-old",
            ItemKind::Task,
            false,
            timed("2026-10-26T10:00:00Z", "2026-10-26T11:00:00Z"),
        ),
        record(
            "z-past-new",
            ItemKind::Task,
            true,
            timed("2026-10-26T22:00:00Z", "2026-10-26T23:00:00Z"),
        ),
    ];
    for _ in 0..2 {
        let catalog = Catalog::new(records.clone(), &p);
        let ordered = list(&catalog, 1, "imports", &p, "UTC", request(None)).unwrap();
        assert_eq!(
            ordered
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            vec!["z-early", "a-late", "z-past-new", "a-past-old"]
        );
        for record in &mut records {
            let task = record.task.as_mut().unwrap();
            task.completed = !task.completed;
        }
    }
}
#[test]
fn leap_year_civil_dates_and_timezone_change_reproject_without_writes() {
    let s = Schedule {
        start_date: Some("2024-02-28".into()),
        end_date: Some("2024-03-01".into()),
        ..Schedule::default()
    };
    let p = Projection {
        today: date("2024-02-29").unwrap(),
        zone: chrono_tz::Pacific::Auckland,
    };
    assert!(p.includes(&s, p.today));
    let ms = chrono::DateTime::parse_from_rfc3339("2026-12-31T23:30:00Z")
        .unwrap()
        .timestamp_millis();
    let timed = Schedule {
        mode: ScheduleMode::Timed,
        start_unix_ms: Some(ms),
        end_unix_ms: Some(ms + 30 * 60 * 1000),
        timezone: Some("UTC".into()),
        ..Schedule::default()
    };
    let utc = Projection {
        today: date("2026-12-31").unwrap(),
        zone: chrono_tz::UTC,
    };
    let tokyo = Projection {
        today: date("2027-01-01").unwrap(),
        zone: chrono_tz::Asia::Tokyo,
    };
    assert!(utc.includes(&timed, utc.today));
    assert!(!utc.includes(&timed, tokyo.today));
    assert!(tokyo.includes(&timed, tokyo.today));
    assert!(!tokyo.includes(&s, tokyo.today));
    assert!(date("2026-02-29").is_err());
    assert!(date("2026-2-09").is_err());
}
