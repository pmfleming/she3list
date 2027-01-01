//! The history at two rates: fine while somebody watches, and coarse otherwise.
use super::{History, HistoryPage, now_milliseconds};
use crate::{
    model::ResourceUsage,
    persistence::testing::Fixture,
    rates::{BACKGROUND_POINT_MS, Rate, WATCHED_POINT_MS},
};
use std::sync::Arc;

const APP: &str = "app";

/// An application that reads a thousand bytes, uses a mWh and has the same memory in
/// every second.
fn steady(milliseconds: u64) -> ResourceUsage {
    let mut usage = ResourceUsage::default();
    usage.measurement.coverage = 1.0;
    usage.measurement.memory_source = "pss".into();
    usage.compute.cpu_percent = 10.0;
    usage.compute.cpu_percent_of_machine = 10.0;
    usage.compute.memory_bytes = 4096;
    usage.storage.logical_read_bytes = milliseconds;
    usage.energy.energy_mwh = milliseconds as f64 / 1e3;
    usage.energy.energy_source = "rapl".into();
    usage.energy.energy_confidence = "high".into();
    usage
}

struct Recorder {
    fixture: Fixture,
    history: History,
    began: u64,
    time: u64,
}

impl Recorder {
    /// It begins in the past, at a minute and `after` milliseconds.
    async fn new(after: u64) -> Self {
        let fixture = Fixture::new().await;
        let history = History::new(Arc::clone(&fixture.storage));
        let minute = now_milliseconds() / BACKGROUND_POINT_MS * BACKGROUND_POINT_MS;
        let began = minute - 7_200_000 + after;
        Self {
            fixture,
            history,
            began,
            time: began,
        }
    }

    async fn pass(&mut self, milliseconds: u64, rate: Rate) {
        self.measured(milliseconds, milliseconds, rate).await;
    }

    /// So much later by the clock on the wall, and so long by the other one, which the
    /// sampler measures with.
    async fn measured(&mut self, later: u64, milliseconds: u64, rate: Rate) {
        self.time += later;
        let usage = steady(milliseconds);
        let seconds = milliseconds as f64 / 1000.0;
        let samples = [(APP, &usage)];
        let recorded = self
            .history
            .record_batch(self.time, seconds, rate, samples)
            .await;
        recorded.unwrap();
    }

    async fn ask(&mut self) -> HistoryPage {
        let asked = self.history.query_window(APP, None, None, None, 10_000);
        asked.await.unwrap()
    }

    /// Ends of the points, in seconds after the full minute of the beginning.
    async fn ends(&mut self) -> Vec<u64> {
        let minute = self.began / BACKGROUND_POINT_MS * BACKGROUND_POINT_MS;
        let page = self.ask().await;
        let ends = page.points.iter().map(|point| point.timestamp_ms - minute);
        ends.map(|end| end / 1000).collect()
    }

    /// Of all of it. A minute is counted at its end, which is ahead of the last pass.
    async fn energy(&mut self) -> f64 {
        let end = self.time + BACKGROUND_POINT_MS;
        let totals = self.history.energy_totals(0, end).await.unwrap();
        totals[0].energy_mwh
    }

    /// Everything that was recorded is there once, and each point keeps to its bucket.
    async fn check(&mut self) {
        let page = self.ask().await;
        let mut end = self.began;
        let mut read = 0;
        for point in &page.points {
            assert_eq!(
                point.timestamp_ms - point.duration_ms,
                end,
                "no gap, no overlap"
            );
            let bucket = if point.duration_ms > WATCHED_POINT_MS {
                BACKGROUND_POINT_MS
            } else {
                WATCHED_POINT_MS
            };
            assert_eq!(end / bucket, (point.timestamp_ms - 1) / bucket, "{point:?}");
            end = point.timestamp_ms;
            read += point.resources.storage.logical_read_bytes;
        }
        assert_eq!(end, self.time);
        let lasted = self.time - self.began;
        assert_eq!(read, lasted, "bytes are split and lost nowhere");
        let cpu = &page.summary.metrics["cpu_percent_of_machine"];
        assert_eq!(cpu.observed_ms, lasted);
        assert!((cpu.mean.unwrap() - 10.0).abs() < 1e-9, "{cpu:?}");
        let energy = self.energy().await;
        // Each minute is rounded to a ten-thousandth.
        let slack = 0.0001 * (lasted / BACKGROUND_POINT_MS + 2) as f64;
        assert!((energy - lasted as f64 / 1e3).abs() < slack, "{energy}");
    }
}

#[tokio::test]
async fn unwatched_minutes_are_one_point_each_and_stored_together() {
    let mut recorder = Recorder::new(7_000).await;
    for _ in 0..4 {
        recorder.pass(60_000, Rate::Background).await;
    }
    assert_eq!(recorder.fixture.counts().committed, 0, "nothing is old yet");
    for _ in 0..6 {
        recorder.pass(60_000, Rate::Background).await;
    }
    assert_eq!(recorder.fixture.counts().committed, 2);
    // Whoever asks sees what waits too.
    let ends: Vec<u64> = (1..=10).map(|minute| minute * 60).chain([607]).collect();
    assert_eq!(recorder.ends().await, ends);
    recorder.check().await;
}

#[tokio::test]
async fn what_waits_is_stored_when_somebody_begins_to_watch_and_at_the_end() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(60_000, Rate::Background).await;
    assert_eq!(recorder.fixture.counts().committed, 0);
    recorder.pass(2_000, Rate::Watched).await;
    assert_eq!(recorder.fixture.counts().committed, 1);
    recorder.pass(118_000, Rate::Background).await;
    let before = recorder.fixture.counts().committed;
    recorder.history.flush(true).await.unwrap();
    assert_eq!(recorder.fixture.counts().committed, before + 1);
}

#[tokio::test]
async fn the_rate_changes_without_a_gap_or_a_second_point_for_the_same_time() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(60_000, Rate::Background).await;
    recorder.pass(40_000, Rate::Background).await;
    // The panel is there for 40 s, and the last pass belongs to nobody.
    for _ in 0..20 {
        recorder.pass(2_000, Rate::Watched).await;
    }
    recorder.pass(60_000, Rate::Background).await;
    recorder.pass(60_000, Rate::Background).await;
    let ends = [60, 100, 105, 120, 135, 150, 165, 180, 240, 260];
    assert_eq!(recorder.ends().await, ends);
    recorder.check().await;
}

#[tokio::test]
async fn a_question_in_an_unwatched_minute_leaves_it_one_point() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(40_000, Rate::Background).await;
    // It lies in the past, so the question takes the minute for complete.
    assert_eq!(recorder.ends().await, [40]);
    recorder.pass(60_000, Rate::Background).await;
    assert_eq!(recorder.ends().await, [60, 100]);
    // The piece that somebody watched is not joined to the coarse one before it.
    recorder.pass(2_000, Rate::Watched).await;
    assert_eq!(recorder.ends().await, [60, 100, 102]);
    recorder.check().await;
}

#[tokio::test]
async fn pages_and_windows_do_not_expect_even_distances() {
    let mut recorder = Recorder::new(0).await;
    for round in 0..3 {
        recorder.pass(60_000, Rate::Background).await;
        recorder.pass(50_000 + round, Rate::Background).await;
        for _ in 0..12 {
            recorder.pass(2_000, Rate::Watched).await;
        }
    }
    let whole = recorder.ask().await.points;
    assert!(whole.len() > 15, "{}", whole.len());
    let (mut pages, mut cursor) = (Vec::new(), None);
    loop {
        let asked = recorder
            .history
            .query_window(APP, None, None, cursor.as_deref(), 2);
        let page = asked.await.unwrap();
        pages.extend(page.points);
        cursor = page.next_cursor;
        if !page.has_more {
            break;
        }
    }
    assert_eq!(pages, whole);
    // A window that begins and ends in the middle of coarse points.
    let (start, end) = (recorder.began + 30_000, recorder.began + 160_000);
    let asked = recorder
        .history
        .query_window(APP, Some(start), Some(end), None, 100);
    let summary = asked.await.unwrap().summary;
    let memory = &summary.metrics["memory_bytes"];
    assert_eq!(memory.observed_ms, end - start);
    assert_eq!((memory.mean, memory.coverage), (Some(4096.0), 1.0));
}

#[tokio::test]
async fn energy_is_the_same_at_either_rate() {
    let mut totals = Vec::new();
    for rate in [Rate::Background, Rate::Watched] {
        let mut recorder = Recorder::new(13_000).await;
        for _ in 0..30 {
            recorder.pass(20_000, rate).await;
        }
        let summary = recorder.ask().await.summary;
        let points = summary.metrics["average_power_watts"].observed_total;
        let energy = recorder.energy().await;
        assert!((points.unwrap() - 600.0).abs() < 0.001, "{points:?}");
        totals.push(energy);
    }
    assert_eq!(totals[0], totals[1]);
    assert!((totals[0] - 600.0).abs() < 0.001, "{totals:?}");
}

/// Any order of rates, lengths of passes and questions.
#[tokio::test]
async fn whatever_the_order_of_the_rates_every_moment_is_kept_once() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for _ in 0..6 {
        let mut recorder = Recorder::new(random(60_000)).await;
        for _ in 0..40 {
            let (length, rate) = match random(3) {
                0 => (random(60_000) + 1, Rate::Background),
                1 => (random(4_000) + 1, Rate::Background),
                _ => (random(4_000) + 1, Rate::Watched),
            };
            recorder.pass(length, rate).await;
            if random(8) == 0 {
                recorder.ask().await;
            }
        }
        recorder.check().await;
    }
}

/// The end of a reading comes from the clock on the wall and its length from another one,
/// so the readings of the real daemon never meet to the millisecond.
#[tokio::test]
async fn readings_that_do_not_quite_meet_are_still_one_point() {
    let mut recorder = Recorder::new(0).await;
    for pass in 0..5 {
        let off = [5, 0, 10][pass % 3];
        recorder
            .measured(60_000, 59_995 + off, Rate::Background)
            .await;
    }
    for pass in 0..60 {
        let off = [0, 10, 5, 8, 2][pass % 5];
        recorder.measured(2_000, 1_995 + off, Rate::Watched).await;
    }
    let minutes = (1..=5).map(|minute| minute * 60);
    let quarters = (1..=8).map(|quarter| 300 + quarter * 15);
    let ends: Vec<u64> = minutes.chain(quarters).collect();
    assert_eq!(recorder.ends().await, ends);
    let page = recorder.ask().await;
    let mut end = recorder.began;
    for point in &page.points {
        assert_eq!(point.timestamp_ms - point.duration_ms, end);
        end = point.timestamp_ms;
    }
    // Every byte of every reading is there.
    let bytes: u64 = page
        .points
        .iter()
        .map(|point| point.resources.storage.logical_read_bytes)
        .sum();
    let measured: u64 = (0..5)
        .map(|pass| 59_995 + [5, 0, 10][pass % 3])
        .sum::<u64>()
        + (0..60)
            .map(|pass| 1_995 + [0, 10, 5, 8, 2][pass % 5])
            .sum::<u64>();
    assert_eq!(bytes, measured);
}

/// Time in which nothing was measured stays a gap.
#[tokio::test]
async fn a_real_gap_is_not_closed() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(10_000, Rate::Watched).await;
    recorder.measured(5_000, 2_000, Rate::Watched).await;
    let page = recorder.ask().await;
    let found: Vec<_> = page
        .points
        .iter()
        .map(|point| (point.timestamp_ms - recorder.began, point.duration_ms))
        .collect();
    assert_eq!(found, [(10_000, 10_000), (15_000, 2_000)]);
}

impl Recorder {
    /// The points in milliseconds after the beginning, and the bytes of each.
    async fn points(&mut self) -> Vec<(u64, u64, u64)> {
        self.history.flush(true).await.unwrap();
        let page = self.ask().await;
        let points = page.points.iter().map(|point| {
            (
                point.timestamp_ms - self.began,
                point.duration_ms,
                point.resources.storage.logical_read_bytes,
            )
        });
        points.collect()
    }
}

/// The clock on the wall was put back by a second between two readings. One second has its
/// figures already, and the later reading counts for the other three.
#[tokio::test]
async fn a_clock_put_back_a_little_makes_no_second_point_for_one_time() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(10_000, Rate::Watched).await;
    recorder.measured(3_000, 4_000, Rate::Watched).await;
    assert_eq!(recorder.points().await, [(13_000, 13_000, 13_000)]);
}

/// A reading that ends before the last one did is not joined to it: it would have a
/// negative length.
#[tokio::test]
async fn a_reading_that_ends_before_the_last_one_keeps_its_own_time() {
    let mut recorder = Recorder::new(0).await;
    recorder.pass(10_000, Rate::Watched).await;
    recorder.time -= 100;
    recorder.measured(0, 300, Rate::Watched).await;
    assert_eq!(
        recorder.points().await,
        [(9_900, 300, 300), (10_000, 10_000, 10_000)]
    );
}
