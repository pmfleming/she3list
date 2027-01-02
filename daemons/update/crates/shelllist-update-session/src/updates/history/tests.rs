use super::{super::catalog::test_entry, *};
use chrono::TimeZone;
use shelllist_daemon_core::socket::Answer;
use shelllist_daemon_tokio::frames::refusal;
use shelllist_update_status::{ComponentResult, Lane, Stored as _};

/// What the caller gets.
fn answer(catalog: Catalog, params: HistoryParams) -> Answer<HistoryPage, NoHistory> {
    page_at(catalog, params, Local::now()).map_err(refusal)
}
pub(crate) fn page(catalog: Catalog, params: HistoryParams) -> HistoryPage {
    page_at(catalog, params, Local::now()).unwrap()
}
fn page_at(catalog: Catalog, params: HistoryParams, now: DateTime<Local>) -> Result<HistoryPage> {
    let hash = catalog.fingerprint()?;
    Question::new(params, now)?.page(&catalog, hash)
}
fn broken(field: FieldName, rule: Rule) -> Refused<NoHistory> {
    Refused::Invalid { field, rule }
}
const CHANGED: Refused<NoHistory> = Refused::Said(NoHistory::Changed);

fn of(entries: Vec<Entry>) -> Catalog {
    Catalog {
        available: true,
        entries,
        ..Default::default()
    }
}

#[test]
fn journal_boot_identity_matches_journald_encoding() {
    let bare = "9f818b0ba892455dae13e2b94d51f454";
    for recorded in [
        "9f818b0b-a892-455d-ae13-e2b94d51f454",
        "9F818B0BA892455DAE13E2B94D51F454",
    ] {
        assert_eq!(journal_boot_id(recorded).unwrap(), bare);
    }
    for invalid in [
        "",
        "abc",
        "9f818b0b-a892-455d-ae13-e2b94d51f45z",
        &"a".repeat(41),
    ] {
        assert!(journal_boot_id(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn continuation_pages_survive_new_runs_with_the_revision_and_total_they_started() {
    let catalog = |ids: &[(&str, u64)]| {
        let entries = ids.iter().map(|(id, at)| test_entry(id, *at, "tool", None));
        Arc::new(of(entries.collect()))
    };
    let paged = |current: &Arc<Catalog>, cursor: Option<String>| {
        let params = HistoryParams {
            limit: Some(2),
            cursor,
            ..Default::default()
        };
        Question::new(params, Local::now())
            .and_then(|it| it.page_pinned(Arc::clone(current)))
            .map_err(refusal::<NoHistory>)
    };
    // Unique identities: the pin store is process-wide.
    let first = catalog(&[("pin-c", 30), ("pin-b", 20), ("pin-a", 10)]);
    let page1 = paged(&first, None).unwrap();
    // A new run is recorded before the client asks for older entries.
    let newer = catalog(&[("pin-d", 40), ("pin-c", 30), ("pin-b", 20), ("pin-a", 10)]);
    let page2 = paged(&newer, page1.cursor.clone()).unwrap();
    assert!(page1.cursor.is_some());
    assert_eq!(page2.revision, page1.revision);
    assert_eq!(page2.total, 3, "total of the version paged");
    assert_eq!(page2.entries[0].record.job.id, "pin-a");
    assert_eq!(page2.cursor, None);
    // A fresh first page sees the new run under a new revision.
    let fresh = paged(&newer, None).unwrap();
    assert_ne!(fresh.revision, page1.revision);
    assert_eq!(fresh.total, 4);
    // Unknown/expired versions still fence as stale.
    let unknown = format!("{}{}", "0".repeat(32), ":2");
    assert_eq!(paged(&newer, Some(unknown)), Err(CHANGED));
}

fn catalog() -> Catalog {
    let outcomes = [
        Outcome::Failed,
        Outcome::Current,
        Outcome::Partial,
        Outcome::Staged,
        Outcome::Blocked,
        Outcome::Current,
        Outcome::Running,
        Outcome::Interrupted,
    ];
    let entries = outcomes.iter().enumerate().rev().map(|(index, outcome)| {
        let (day, minute) = (20 + (index / 4) as u32, index as u32);
        let at = Local
            .with_ymd_and_hms(2026, 10, day, 12, minute, 0)
            .unwrap();
        let mut entry = test_entry(&format!("run-{index}"), at.timestamp() as u64, "", None);
        entry.run.record.components.clear();
        entry.run.record.lane = [Lane::System, Lane::AiTools][index % 2];
        entry.run.outcome = *outcome;
        entry.run.title = "Opaque title".into();
        entry
    });
    of(entries.collect())
}

#[test]
fn filters_dates_and_retention_anchors_apply_before_pagination() {
    let asked = |lane, outcome, query: &str| HistoryParams {
        lane,
        outcome,
        query: query.into(),
        ..Default::default()
    };
    let system = Some(Lane::System);
    let problems = Some(OutcomeFilter::Problems);
    let one = HistoryParams {
        run_id: Some("run-1".into()),
        ..asked(system, problems.clone(), "missing")
    };
    for (params, total) in [
        (asked(system, problems.clone(), ""), 3),
        (asked(system, problems, "2026-10-21"), 1),
        (
            asked(None, Some(OutcomeFilter::Is(Outcome::Current)), ""),
            2,
        ),
        // Outcome codes are searchable independently of the opaque title/phase.
        (asked(None, None, "BLOCKED"), 1),
        (asked(None, None, "since:2026-10-20 before:2026-10-21"), 4),
        (asked(None, None, "opaque 2026-10-21"), 4),
        (one, 1),
    ] {
        let page = answer(catalog(), params.clone()).unwrap();
        assert_eq!(page.total, total, "{params:?}");
    }
    let anchored = HistoryParams {
        limit: Some(2),
        anchor_ids: vec!["run-1".into(), "missing".into()],
        ..Default::default()
    };
    let first = answer(catalog(), anchored.clone()).unwrap();
    assert_eq!(first.retain_through, 7);
    let next = HistoryParams {
        cursor: first.cursor,
        ..anchored
    };
    let second = answer(catalog(), next.clone()).unwrap();
    assert_eq!(second.entries[0].record.job.id, "run-5");
    assert_eq!(second.retain_through, 7);
    let another = HistoryParams {
        lane: system,
        ..next.clone()
    };
    assert_eq!(answer(catalog(), another), Err(CHANGED));
    let mut changed = catalog();
    changed.entries.remove(0);
    assert_eq!(answer(changed, next), Err(CHANGED));
}

#[test]
fn what_a_part_says_is_searched_and_an_unknown_word_finds_nothing() {
    let part = |before: Option<&str>| ComponentResult {
        name: "Codex".into(),
        before: before.map(Into::into),
        after: Some("2.0-RC".into()),
        changed: true,
        phase: "activated".into(),
        error: None,
        incident: Some("codex:build:b".into()),
    };
    let found = |query: &str| {
        let mut entry = test_entry("run", 10, "", None);
        entry.run.record.components = vec![part(Some("1.9")), part(None)];
        let query = query.into();
        let params = HistoryParams {
            query,
            ..Default::default()
        };
        answer(of(vec![entry]), params).unwrap().total == 1
    };
    for query in ["codex", "1.9", "2.0-rc", "BUILD:B", "codex activated 1.9"] {
        assert!(found(query), "{query}");
    }
    assert!(!found("codex 3.0"));
}

#[test]
fn filtering_failures_does_not_hide_their_later_recovery() {
    let failed = test_entry("run-0", 10, "pi", Some("build failed"));
    let mut catalog = of(vec![test_entry("run-1", 11, "pi", None), failed]);
    super::super::catalog::annotate(&mut catalog.entries);
    let problems = HistoryParams {
        outcome: Some(OutcomeFilter::Problems),
        ..Default::default()
    };
    let page = answer(catalog, problems).unwrap();
    assert_eq!(page.total, 1);
    let issue = &page.entries[0].issues[0];
    assert_eq!(issue.recovered_run_id.as_deref(), Some("run-1"));
}

#[test]
fn byte_limited_pages_make_progress_even_for_one_oversized_entry() {
    use shelllist_daemon_core::api::Call as _;
    for (count, title_bytes, expected) in [(8, 70_000, 1), (8, 140_000, 1), (1000, 1024, 50)] {
        let entry = |id| {
            let mut entry = test_entry(&format!("run-{id}"), 1_790_000_000, "test", None);
            entry.run.title = "x".repeat(title_bytes);
            entry
        };
        let page = answer(
            of((0..count).map(entry).collect()),
            HistoryParams::default(),
        );
        let page = page.unwrap();
        assert_eq!(page.total, count);
        assert_eq!(page.entries.len(), expected);
        let cursor = page.cursor.as_ref().unwrap();
        assert!(cursor.ends_with(&format!(":{expected}")));
        let written = update_api::session::History::write_answer(&Ok(page)).unwrap();
        assert!(written.length() < update_api::session::History::MOST_ANSWER);
    }
}

#[tokio::test]
async fn a_question_that_breaks_a_rule_is_refused_before_anything_is_read() {
    let many = |ids: &[&str]| HistoryParams {
        anchor_ids: ids.iter().map(|&it| it.into()).collect(),
        ..Default::default()
    };
    let asked = |query: &str| HistoryParams {
        query: query.into(),
        ..Default::default()
    };
    let limit = |limit| HistoryParams {
        limit: Some(limit),
        ..Default::default()
    };
    let run = HistoryParams {
        run_id: Some("../outside".into()),
        ..Default::default()
    };
    let query = || field_name!("query");
    let count = |most| Rule::Length { least: 0, most };
    let range = || {
        let (least, most) = (1, 100);
        broken(field_name!("limit"), Rule::Range { least, most })
    };
    for (params, refused) in [
        (asked(&"x".repeat(513)), broken(query(), count(512))),
        (asked("before:not-a-date"), broken(query(), Rule::Form)),
        (asked("on:2025-02-29"), broken(query(), Rule::Form)),
        (limit(101), range()),
        (limit(0), range()),
        (run, broken(field_name!("run_id"), Rule::Form)),
        (
            many(&["a", "b", "c"]),
            broken(field_name!("anchor_ids"), count(2)),
        ),
        (
            many(&["../bad"]),
            broken(field_name!("anchor_ids"), Rule::Form),
        ),
    ] {
        let untouched = || -> Arc<Catalog> { panic!("invalid query performed I/O") };
        let answer = query_with(params.clone(), untouched).await;
        assert_eq!(answer.map_err(refusal), Err(refused), "{params:?}");
    }
    let old = HistoryParams {
        cursor: Some("old:0".into()),
        ..Default::default()
    };
    assert_eq!(answer(Catalog::default(), old), Err(CHANGED));
    let empty = query_with(HistoryParams::default(), Default::default).await;
    let empty = empty.unwrap();
    assert!(!empty.available);
    assert!(empty.entries.is_empty());
}

#[test]
fn cursor_boundaries_and_relative_dates_are_fenced() {
    let now = Local.with_ymd_and_hms(2026, 10, 20, 12, 0, 0).unwrap();
    let today = |cursor| HistoryParams {
        query: "today".into(),
        cursor,
        ..Default::default()
    };
    let asked = |cursor: String, now| {
        let page = page_at(Catalog::default(), today(Some(cursor)), now);
        page.map_err(refusal::<NoHistory>)
    };
    let first = page_at(Catalog::default(), today(None), now).unwrap();
    let revision = first.revision;
    let wrong = || Err(broken(field_name!("cursor"), Rule::Form));
    for offset in ["-1", "overflow", "1", "184467440737095516160"] {
        assert_eq!(asked(format!("{revision}:{offset}"), now), wrong());
    }
    assert_eq!(asked("no-offset".into(), now), wrong());
    assert_eq!(
        asked(format!("{revision}:{}", "0".repeat(100)), now),
        wrong()
    );
    assert!(asked(format!("{revision}:0"), now).is_ok());
    let tomorrow = now + chrono::Duration::days(1);
    assert_eq!(asked(format!("{revision}:0"), tomorrow), Err(CHANGED));
}

/// A history that cannot be read is no empty one.
#[test]
fn a_broken_store_is_an_error_beside_the_runs_of_the_other_source() {
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join(shelllist_update_store::FILE_NAME);
    let run = test_entry("valid", time::unix_ms() / 1000, "pi", None)
        .run
        .record;
    assert!(run.encode().is_ok());
    let store = shelllist_update_store::Store::open(&database, true, true).unwrap();
    store.publish(&run).unwrap();
    drop(store);
    let catalog = load_catalog(&Ledger::of(root.path()), None);
    assert!(catalog.available && catalog.error().is_none());
    assert_eq!(catalog.entries[0].job().id, "valid");
    for side in ["", "-wal", "-shm", "-tshm"] {
        let _ = std::fs::write(format!("{}{side}", database.display()), b"broken");
    }
    let catalog = load_catalog(&Ledger::of(root.path()), None);
    assert!(catalog.entries.is_empty());
    assert!(catalog.error().unwrap().starts_with("Update history: "));
}
