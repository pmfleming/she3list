use super::{
    BATCH_BUCKETS, Bucket, ENERGY_RETENTION_MILLISECONDS, EnergyHistoryPoint, History,
    RETENTION_MILLISECONDS, now_milliseconds, storage, summary,
};
use crate::{
    model::{HistoricalResourceUsage, ResourceAvailability, ResourceHistoryPoint, ResourceUsage},
    persistence::testing::{Fault, Faults, Fixture, LONG, config},
    rates::{ENERGY_POINT_MS, Rate, WATCHED_POINT_MS},
};
use std::{sync::Arc, time::Duration};

fn point(timestamp_ms: u64) -> ResourceHistoryPoint {
    ResourceHistoryPoint {
        timestamp_ms,
        duration_ms: WATCHED_POINT_MS,
        resources: HistoricalResourceUsage {
            availability: Some(ResourceAvailability {
                cpu: true,
                memory: true,
                ..Default::default()
            }),
            coverage: 1.0,
            sample_count: 3,
            ..Default::default()
        },
    }
}

fn usage() -> ResourceUsage {
    let mut usage = ResourceUsage::default();
    usage.energy.energy_mwh = 1.0;
    usage.energy.energy_source = "rapl".into();
    usage.energy.energy_confidence = "high".into();
    usage
}

async fn history() -> (Fixture, History) {
    let fixture = Fixture::new().await;
    let history = History::new(Arc::clone(&fixture.storage));
    (fixture, history)
}

async fn rows(fixture: &Fixture, sql: &'static str) -> i64 {
    fixture.sql(sql).await[0].integer(0).unwrap()
}

async fn points(fixture: &Fixture) -> i64 {
    rows(fixture, "SELECT COUNT(*) FROM apphistory__resource_points").await
}

fn written(fixture: &Fixture) -> u64 {
    fixture.counts().committed
}

#[tokio::test]
async fn append_is_incremental_idle_flush_does_not_write_and_restart_does_not_load_points()
-> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let end = now_milliseconds() / WATCHED_POINT_MS * WATCHED_POINT_MS;
    let earlier = (0..1000).map(|i| point(end - (1000 - i) * WATCHED_POINT_MS));
    store.insert_points("app".into(), earlier).await?;
    let before = written(&fixture);
    assert_eq!(before, 2, "1000 points are two transactions");
    store.insert_points("app".into(), [point(end)]).await?;
    assert_eq!(written(&fixture), before + 1);
    store.flush(false).await?;
    store.flush(false).await?;
    assert_eq!(written(&fixture), before + 1);
    let page = store.query_window("app", None, Some(end), None, 1).await?;
    assert!(page.has_more);
    assert_eq!(page.points[0].resources.metric_availability.0.len(), 48);
    let cursor = page.next_cursor;
    drop(store); // Completed buckets were committed without a periodic/final save.
    let fixture = Fixture::again(fixture.close().await).await;
    let mut reopened = History::new(Arc::clone(&fixture.storage));
    assert_eq!(points(&fixture).await, 1001);
    let next = reopened
        .query_window("app", None, Some(end), cursor.as_deref(), 1)
        .await?;
    assert!(next.points[0].timestamp_ms > page.points[0].timestamp_ms);
    assert_eq!(next.summary, page.summary);
    Ok(())
}

#[tokio::test]
async fn a_failed_write_loses_nothing_and_its_retry_does_not_double_count() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let t = (now_milliseconds() / ENERGY_POINT_MS + 2) * ENERGY_POINT_MS;
    store.record("app", t + 1000, 1.0, &usage()).await?;
    fixture.faults.once(Fault::Write);
    assert!(store.flush(true).await.is_err());
    for table in [
        "SELECT COUNT(*) FROM apphistory__resource_points",
        "SELECT COUNT(*) FROM apphistory__energy_points",
        "SELECT COUNT(*) FROM apphistory__cursor_epochs",
    ] {
        assert_eq!(rows(&fixture, table).await, 0);
    }
    store.flush(true).await?;
    store.flush(true).await?;
    drop(store);
    let fixture = Fixture::again(fixture.close().await).await;
    let mut store = History::new(Arc::clone(&fixture.storage));
    let page = store.query_window("app", None, None, None, 10).await?;
    assert_eq!(page.points.len(), 1);
    let totals = store.energy_totals(t, t + 60_000).await?;
    assert_eq!(totals[0].energy_mwh, 1.0);
    Ok(())
}

/// Whether it was stored or not, it is there once afterwards.
#[tokio::test]
async fn a_write_with_an_unknown_outcome_is_neither_lost_nor_counted_twice() -> anyhow::Result<()> {
    for fault in [Fault::CommitUnheard, Fault::CommitLost] {
        let (fixture, mut store) = history().await;
        let t = (now_milliseconds() / 60_000 + 2) * 60_000;
        // The minute already has a row, and a piece of a bucket is there to be merged.
        store.record("app", t + 1000, 1.0, &usage()).await?;
        store.flush(true).await?;
        store.record("app", t + 2000, 1.0, &usage()).await?;
        let opening = fixture.storage.ready().unwrap().opening();
        fixture.faults.once(fault);
        assert!(store.flush(true).await.is_err(), "{fault:?}");
        fixture.ready().await;
        assert!(fixture.storage.ready().unwrap().opening() > opening);
        store.flush(true).await?;
        store.flush(true).await?;
        let page = store.query_window("app", None, None, None, 10).await?;
        let found: Vec<_> = page
            .points
            .iter()
            .map(|p| (p.timestamp_ms - t, p.duration_ms, p.resources.energy_mwh))
            .collect();
        assert_eq!(found, [(2000, 2000, 2.0)], "{fault:?}");
        let totals = store.energy_totals(t, t + 60_000).await?;
        assert_eq!(totals[0].energy_mwh, 2.0, "{fault:?}");
    }
    Ok(())
}

/// A caller of the socket can go away at any point of a write.
#[tokio::test]
async fn a_dropped_write_is_finished_by_the_next_one() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let t = (now_milliseconds() / 60_000 + 2) * 60_000;
    store.record("app", t + 1000, 1.0, &usage()).await?;
    store.flush(true).await?;
    for (step, wait) in [0, 0, 0, 1, 2, 5].into_iter().enumerate() {
        let at = t + 2000 + step as u64 * 1000;
        store.record("app", at, 1.0, &usage()).await?;
        let wait = Duration::from_millis(wait);
        let _ = tokio::time::timeout(wait, store.flush(true)).await;
    }
    store.flush(true).await?;
    let page = store.query_window("app", None, None, None, 10).await?;
    let energy: f64 = page.points.iter().map(|p| p.resources.energy_mwh).sum();
    assert_eq!((page.points.len(), energy), (1, 7.0));
    let totals = store.energy_totals(t, t + 60_000).await?;
    assert_eq!(totals[0].energy_mwh, 7.0);
    drop(fixture);
    Ok(())
}

/// The daemon was held up for hours while the machine was awake: one pass covers all of
/// that time for every application.
#[tokio::test]
async fn a_gap_of_hours_is_stored_in_small_transactions() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let hours = 6_u32;
    let end = now_milliseconds() / 60_000 * 60_000;
    let mut usage = usage();
    usage.storage.disk_read_bytes = 1_000_003;
    usage.measurement.coverage = 1.0;
    let apps = ["one", "two", "three"];
    let samples = apps.map(|id| (id, &usage));
    let seconds = f64::from(hours * 3600);
    store
        .record_batch(end, seconds, Rate::Watched, samples)
        .await?;
    let buckets = u64::from(hours) * 240;
    let expected = (buckets * 3).div_ceil(BATCH_BUCKETS as u64);
    assert_eq!(written(&fixture), expected);
    for id in apps {
        let page = store.query_window(id, None, None, None, 10_000).await?;
        assert_eq!(page.points.len() as u64, buckets);
        let bytes: u64 = page
            .points
            .iter()
            .map(|p| p.resources.storage.disk_read_bytes)
            .sum();
        assert_eq!(bytes, 1_000_003, "nothing is lost between two transactions");
    }
    Ok(())
}

/// The third of five transactions fails. What was stored before it stays, and the rest
/// follows without a second copy of anything.
#[tokio::test]
async fn a_gap_whose_middle_fails_is_completed_later() -> anyhow::Result<()> {
    for fault in [Fault::Write, Fault::CommitUnheard, Fault::CommitLost] {
        let (fixture, mut store) = history().await;
        let end = now_milliseconds() / 60_000 * 60_000;
        // A bucket that is half full when the gap begins.
        let start = end - 10 * 3_600_000;
        store.record("app", start + 5000, 5.0, &usage()).await?;
        fixture.strike_after(2, fault);
        let mut large = usage();
        large.storage.disk_read_bytes = 7_000_001;
        large.energy.energy_mwh = 50.0;
        let seconds = (end - start - 5000) as f64 / 1000.0;
        let first = store.record("app", end, seconds, &large).await;
        assert!(first.is_err(), "{fault:?}");
        fixture.ready().await;
        assert_eq!(written(&fixture), 2, "{fault:?}");
        let there = points(&fixture).await;
        assert!(there > BATCH_BUCKETS as i64, "{fault:?}: {there}");
        store.flush(true).await?;
        assert_eq!(
            written(&fixture),
            if fault == Fault::CommitUnheard { 4 } else { 5 }
        );
        let page = store.query_window("app", None, None, None, 10_000).await?;
        assert_eq!(page.points.len(), 10 * 240, "{fault:?}");
        let bytes: u64 = page
            .points
            .iter()
            .map(|p| p.resources.storage.disk_read_bytes)
            .sum();
        assert_eq!(bytes, 7_000_001, "{fault:?}");
        let totals = store.energy_totals(start, end + 60_000).await?;
        assert_eq!(totals[0].energy_mwh, 51.0, "{fault:?}");
    }
    Ok(())
}

#[tokio::test]
async fn without_the_database_nothing_is_recorded_and_the_history_goes_on_afterwards()
-> anyhow::Result<()> {
    let faults = Faults::default();
    faults.always(Fault::Open);
    let fixture = Fixture::with(Arc::new(tempfile::tempdir()?), faults);
    fixture.storage.opened(LONG).await;
    let mut store = History::new(Arc::clone(&fixture.storage));
    let t = now_milliseconds() / 60_000 * 60_000 - 600_000;
    store.record("app", t + 15_000, 15.0, &usage()).await?;
    store.flush(true).await?;
    for error in [
        store
            .query_window("app", None, None, None, 10)
            .await
            .unwrap_err(),
        store.energy_totals(t, t + 60_000).await.unwrap_err(),
    ] {
        let error = error.to_string();
        assert!(
            error.starts_with("resource history unavailable: "),
            "{error}"
        );
    }
    // The database comes back while the daemon runs.
    fixture.faults.clear();
    fixture.ready().await;
    store.record("app", t + 60_000, 15.0, &usage()).await?;
    store.flush(true).await?;
    let page = store.query_window("app", None, None, None, 10).await?;
    let times: Vec<_> = page.points.iter().map(|p| p.timestamp_ms - t).collect();
    assert_eq!(times, [60_000], "a gap, and not a line drawn through it");
    Ok(())
}

#[tokio::test]
async fn retention_deletes_resource_and_energy_rows_that_are_too_old() -> anyhow::Result<()> {
    let directory = Arc::new(tempfile::tempdir()?);
    let mut config = config(directory.path());
    // Look for old rows after every write.
    config.sweep_interval = Duration::ZERO;
    let fixture = Fixture::history(config, directory);
    fixture.ready().await;
    let mut store = History::new(Arc::clone(&fixture.storage));
    let now = now_milliseconds();
    let energy = |timestamp_ms| {
        let point = EnergyHistoryPoint {
            timestamp_ms,
            energy_mwh: 1.0,
            energy_source: "rapl".into(),
            energy_confidence: "high".into(),
        };
        Bucket::Energy("app".into(), point)
    };
    store.finished.extend([
        energy(now - ENERGY_RETENTION_MILLISECONDS - 1),
        energy(now - ENERGY_RETENTION_MILLISECONDS + 60_000),
        Bucket::Resources(
            "gone".into(),
            Box::new(point(now - RETENTION_MILLISECONDS - 1)),
            Rate::Watched,
        ),
        Bucket::Resources(
            "app".into(),
            Box::new(point(now - RETENTION_MILLISECONDS - 1)),
            Rate::Watched,
        ),
        Bucket::Resources(
            "app".into(),
            Box::new(point(now - RETENTION_MILLISECONDS + 60_000)),
            Rate::Watched,
        ),
    ]);
    // What is too old is not shown, whether it was deleted already or not.
    let page = store.query_window("app", None, None, None, 10).await?;
    assert_eq!(page.points.len(), 1);
    assert_eq!(store.energy_totals(0, now).await?[0].energy_mwh, 1.0);
    tokio::time::timeout(LONG, async {
        while points(&fixture).await != 1
            || rows(&fixture, "SELECT COUNT(*) FROM apphistory__energy_points").await != 1
            || rows(&fixture, "SELECT COUNT(*) FROM apphistory__cursor_epochs").await != 1
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn sql_summaries_match_reference_without_decoding_unpaged_payloads() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let t = now_milliseconds() / 15_000 * 15_000;
    let points: Vec<_> = (0..100)
        .map(|i| {
            let mut p = point(t - (100 - i) * 15_000);
            p.resources.compute.cpu_percent_of_machine = (i % 7) as f64;
            p.resources.peaks.cpu_percent_of_machine = 10.0;
            p.resources.availability.as_mut().unwrap().cpu = i % 3 != 0;
            p
        })
        .collect();
    store.insert_points("app".into(), points.clone()).await?;
    let epoch = fixture
        .sql("SELECT epoch FROM apphistory__cursor_epochs")
        .await;
    let epoch = epoch[0].text(0).unwrap();
    for (start, end) in [
        (t - 1_500_000, t),
        (t - 1_499_500, t - 900_001),
        (t - 400_000, t - 400_000),
    ] {
        let selected: Vec<_> = points
            .iter()
            .filter(|p| {
                p.timestamp_ms >= start
                    && (p.timestamp_ms <= end || p.timestamp_ms - p.duration_ms < end)
            })
            .collect();
        let expected = summary::summarize(selected, start, end, epoch);
        let mut actual = store
            .query_window("app", Some(start), Some(end), None, 1)
            .await?
            .summary;
        // SQL's weighted sum and the reference's online mean differ by a few ULPs.
        for (name, stats) in &mut actual.metrics {
            if let (Some(actual), Some(expected)) = (stats.mean, expected.metrics[name].mean) {
                assert!((actual - expected).abs() <= 1e-10);
                stats.mean = Some(expected);
            }
        }
        assert_eq!(actual, expected);
    }
    // The summary uses typed columns, not 100 JSON decodes. A bad payload outside
    // this page does not erase history; fetching that row reports the corruption.
    fixture
        .put(
            "UPDATE apphistory__resource_points SET payload='bad json' WHERE timestamp_ms=\
             (SELECT MAX(timestamp_ms) FROM apphistory__resource_points)",
        )
        .await;
    let query = store.query_window("app", None, None, None, 1).await;
    assert!(query.is_ok());
    let last = Some(points[99].timestamp_ms);
    assert!(
        store
            .query_window("app", last, None, None, 1)
            .await
            .is_err()
    );
    assert_eq!(self::points(&fixture).await, 100);
    Ok(())
}

/// Nonfinite JSON numbers cannot round-trip as f64; summaries do not decode them.
#[tokio::test]
async fn energy_summaries_count_only_measured_power() -> anyhow::Result<()> {
    async fn summarize(
        points: &[&ResourceHistoryPoint],
        start: u64,
        end: u64,
    ) -> anyhow::Result<summary::HistorySummary> {
        let (fixture, mut store) = history().await;
        let points = points.iter().copied().cloned();
        store.insert_points("energy".into(), points).await?;
        let statement = summary::statement("energy", start, start, end)?;
        let rows = fixture.storage.read(vec![statement]).await?;
        summary::from_row(&rows[0][0], start, end, "test")
    }
    let t = now_milliseconds() / 15_000 * 15_000;
    let mut first = point(t + 1000);
    first.duration_ms = 1000;
    first.resources.availability.as_mut().unwrap().energy = true;
    first.resources.energy_source = "rapl".into();
    first.resources.energy_confidence = "high".into();
    first.resources.average_power_watts = 3.6;
    let mut second = first.clone();
    second.timestamp_ms = t + 3000;
    second.resources.energy_confidence = "low".into();
    let summary = summarize(&[&first, &second], t + 500, t + 2500).await?;
    let power = &summary.metrics["average_power_watts"];
    assert_eq!(power.observed_total, Some(1.0));
    assert_eq!(power.total_unit.as_deref(), Some("mWh"));
    assert_eq!(summary.energy_confidence, "low");
    second.resources.energy_source = "battery".into();
    let summary = summarize(&[&first, &second], t + 500, t + 2500).await?;
    let power = &summary.metrics["average_power_watts"];
    assert_eq!(power.observed_total, Some(0.5));
    assert_eq!(summary.energy_confidence, "high");
    for power in [f64::NAN, f64::INFINITY, -1.0] {
        first.resources.average_power_watts = power;
        let summary = summarize(&[&first], t, t + 1000).await?;
        assert_eq!(summary.energy_confidence, "unknown");
        let power = &summary.metrics["average_power_watts"];
        assert_eq!(power.observed_total, None);
    }
    first.resources.average_power_watts = 0.0;
    let summary = summarize(&[&first], t, t + 1000).await?;
    let power = &summary.metrics["average_power_watts"];
    assert_eq!(power.observed_total, Some(0.0));
    Ok(())
}

/// The store lets nobody ask the engine for its plan, so this asks the engine itself,
/// after the store has closed the file.
#[tokio::test]
async fn range_queries_use_indexes() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let end = now_milliseconds();
    store.insert_points("app".into(), [point(end)]).await?;
    drop(store);
    let directory = fixture.close().await;
    let path = directory.path().join("she3list.apphistory.db");
    let path = path.to_str().unwrap();
    let database = turso::Builder::new_local(path).build().await?;
    let connection = database.connect()?;
    let page = storage::page_statement("app", 1, 100, 10)?;
    for (sql, expected) in [
        (page.sql.as_ref(), "INDEX"),
        (
            "SELECT rowid FROM apphistory__resource_points WHERE timestamp_ms < ?1 ORDER BY timestamp_ms LIMIT ?2",
            "apphistory__resource_points_by_time",
        ),
        (
            "SELECT rowid FROM apphistory__energy_points WHERE timestamp_ms < ?1 ORDER BY timestamp_ms LIMIT ?2",
            "apphistory__energy_points_by_time",
        ),
    ] {
        let mut rows = connection
            .query(format!("EXPLAIN QUERY PLAN {sql}"), ())
            .await?;
        let mut details = String::new();
        while let Some(row) = rows.next().await? {
            details.push_str(&row.get::<String>(3)?);
        }
        assert!(details.contains(expected), "{details}");
        assert!(!details.contains("SCAN app__"), "{details}");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "measures, see docs/move-to-the-project-store.md"]
async fn measure_the_history_after_a_day_held_up() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let end = now_milliseconds() / 60_000 * 60_000;
    let mut usage = usage();
    usage.measurement.coverage = 1.0;
    usage.storage.disk_read_bytes = 9_000_000_003;
    usage.energy.energy_mwh = 50.0;
    let apps: Vec<_> = (0..10)
        .map(|index| format!("org.example.App{index}.desktop"))
        .collect();
    let samples = || apps.iter().map(|id| (id.as_str(), &usage));
    store
        .record_batch(end - 86_400_000, 15.0, Rate::Watched, samples())
        .await?;
    store
        .record_batch(end, 86_400.0, Rate::Watched, samples())
        .await?;
    fixture.storage.print_times("a day of ten applications");
    for pass in 1..=20 {
        store
            .record_batch(end + pass * 15_000, 15.0, Rate::Watched, samples())
            .await?;
    }
    fixture.storage.print_times("an ordinary pass");
    for table in ["resource", "energy"] {
        let rows = match table {
            "resource" => {
                fixture
                    .sql("SELECT count(*),avg(length(payload)) FROM apphistory__resource_points")
                    .await
            }
            _ => {
                fixture
                    .sql("SELECT count(*) FROM apphistory__energy_points")
                    .await
            }
        };
        println!("{table}: rows, mean bytes: {rows:?}");
    }
    Ok(())
}

/// A batch says what the rows are, with what was stored before in them. When the person
/// has started empty meanwhile, that must not come back.
#[tokio::test]
async fn a_batch_for_a_database_that_is_gone_brings_nothing_of_it_back() -> anyhow::Result<()> {
    let (fixture, mut store) = history().await;
    let t = (now_milliseconds() / 60_000 + 2) * 60_000;
    store.record("app", t + 1000, 1.0, &usage()).await?;
    store.flush(true).await?;
    let epoch = "SELECT epoch FROM apphistory__cursor_epochs";
    let old = fixture.sql(epoch).await[0].text(0).map(str::to_owned);
    store.record("app", t + 2000, 1.0, &usage()).await?;
    fixture.faults.once(Fault::Write);
    assert!(store.flush(true).await.is_err());
    fixture.start_empty().await;
    store.flush(true).await?;
    let page = store.query_window("app", None, None, None, 10).await?;
    let found: Vec<_> = page
        .points
        .iter()
        .map(|p| (p.timestamp_ms - t, p.duration_ms, p.resources.energy_mwh))
        .collect();
    assert_eq!(found, [(2000, 1000, 1.0)]);
    let totals = store.energy_totals(t, t + 60_000).await?;
    assert_eq!(totals[0].energy_mwh, 1.0);
    assert_ne!(fixture.sql(epoch).await[0].text(0), old.as_deref());
    Ok(())
}

/// A batch that cannot be stored so far, and the full minute that it begins with.
async fn failing(give_up_after: Duration) -> anyhow::Result<(Fixture, History, u64)> {
    let (fixture, mut store) = history().await;
    store.give_up_after = give_up_after;
    let t = (now_milliseconds() / 60_000 - 5) * 60_000;
    store.record("app", t + 1000, 1.0, &usage()).await?;
    Ok((fixture, store, t))
}

async fn fails(fixture: &Fixture, store: &mut History) {
    fixture.faults.once(Fault::Write);
    assert!(store.flush(true).await.is_err());
}

async fn stored(store: &mut History) -> anyhow::Result<Vec<u64>> {
    store.flush(true).await?;
    let page = store.query_window("app", None, None, None, 10).await?;
    Ok(page.points.iter().map(|point| point.timestamp_ms).collect())
}

/// One batch that the database never takes does not keep everything after it away. Twice
/// may be anything, however long it took.
#[tokio::test]
async fn a_batch_that_fails_three_times_over_long_is_given_up() -> anyhow::Result<()> {
    let (fixture, mut store, t) = failing(Duration::ZERO).await?;
    fails(&fixture, &mut store).await;
    fails(&fixture, &mut store).await;
    assert!(store.sending.is_some());
    fails(&fixture, &mut store).await;
    assert!(store.sending.is_none());
    store.record("app", t + 61_000, 1.0, &usage()).await?;
    assert_eq!(stored(&mut store).await?, [t + 61_000]);
    Ok(())
}

/// Several questions in a row fail in a moment, and so does a trouble that passes.
#[tokio::test]
async fn a_batch_that_fails_often_but_not_for_long_is_kept() -> anyhow::Result<()> {
    let (fixture, mut store, t) = failing(super::GIVE_UP_AFTER).await?;
    for _ in 0..3 {
        fails(&fixture, &mut store).await;
    }
    assert_eq!(stored(&mut store).await?, [t + 1000]);
    Ok(())
}

/// What failed in one database says nothing about the next one.
#[tokio::test]
async fn failures_do_not_outlast_the_database_they_were_in() -> anyhow::Result<()> {
    let (fixture, mut store, t) = failing(Duration::ZERO).await?;
    fails(&fixture, &mut store).await;
    fails(&fixture, &mut store).await;
    fixture.start_empty().await;
    fails(&fixture, &mut store).await;
    assert_eq!(stored(&mut store).await?, [t + 1000]);
    Ok(())
}
