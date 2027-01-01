//! What recording costs, and how large a day is. The data is made up:
//!
//! ```text
//! cargo test --profile store -p app-daemon --lib measure_recording -- --ignored --nocapture
//! ```
use super::{History, now_milliseconds};
use crate::{model::ResourceUsage, persistence::testing::Fixture, rates::Rate};
use std::{fs, sync::Arc, time::Instant};

const APPLICATIONS: u64 = 40;
const HOUR: u64 = 3_600_000;

/// An application with a window that computes, reads a little and has no graphics.
fn usage(application: u64, pass: u64, seconds: f64) -> ResourceUsage {
    let changing = (application * 7 + pass) % 40;
    let mut usage = ResourceUsage::default();
    usage.measurement.coverage = 1.0;
    usage.compute.cpu_percent = changing as f64 * 1.6;
    usage.compute.cpu_percent_of_machine = changing as f64 / 10.0;
    usage.compute.memory_bytes = 300_000_000 + changing * 409_600;
    usage.compute.memory_rss_bytes = 390_000_000 + changing * 409_600;
    usage.compute.memory_pss_bytes = 300_000_000 + changing * 409_600;
    usage.compute.memory_private_bytes = 280_000_000 + changing * 409_600;
    usage.compute.process_count = 7;
    usage.compute.thread_count = 91;
    usage.storage.logical_read_bytes = (51_234.0 * seconds) as u64;
    usage.storage.logical_write_bytes = (9_876.0 * seconds) as u64;
    usage.storage.read_operations = (120.0 * seconds) as u64;
    usage.storage.write_operations = (33.0 * seconds) as u64;
    usage.storage.open_file_disk_bytes = 1_234_567;
    usage.storage.referenced_file_disk_bytes = 234_567_890;
    usage.network.network_connection_count = 3;
    usage.energy.energy_mwh = 0.0117 * seconds;
    usage.energy.energy_source = "rapl".into();
    usage.energy.energy_confidence = "low".into();
    usage
}

/// Bytes this process has written, and its processor time in ticks of 10 ms.
fn spent() -> (u64, u64) {
    let io = fs::read_to_string("/proc/self/io").unwrap();
    let written = io.lines().find_map(|line| line.strip_prefix("wchar: "));
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<_> = stat.rsplit(')').next().unwrap().split(' ').collect();
    let ticks = |index: usize| fields[index].parse::<u64>().unwrap();
    (written.unwrap().parse().unwrap(), ticks(12) + ticks(13))
}

async fn hours(name: &str, step_ms: u64, hours: u64, rate: Rate) {
    let fixture = Fixture::new().await;
    let mut history = History::new(Arc::clone(&fixture.storage));
    // Passes do not begin with the minute.
    let end = now_milliseconds();
    let mut time = end - hours * HOUR;
    let seconds = step_ms as f64 / 1000.0;
    let (bytes, ticks) = spent();
    let (began, mut pass) = (Instant::now(), 0);
    while time < end {
        time += step_ms;
        pass += 1;
        let samples: Vec<_> = (0..APPLICATIONS)
            .map(|it| {
                (
                    format!("org.example.App{it:02}.desktop"),
                    usage(it, pass, seconds),
                )
            })
            .collect();
        let samples = samples.iter().map(|(id, usage)| (id.as_str(), usage));
        history
            .record_batch(time, seconds, rate, samples)
            .await
            .unwrap();
    }
    let (bytes_after, ticks_after) = spent();
    let writes = fixture.counts().committed;
    let rows = "SELECT COUNT(*) FROM apphistory__resource_points";
    let rows = fixture.sql(rows).await[0].integer(0).unwrap();
    let directory = fixture.close().await;
    let file = directory.path().join("she3list.apphistory.db");
    println!(
        "{name}, for each hour: {:.1} MB written, {:.2} s of processor time, {} transactions, {} points; file after {hours} h: {:.1} MB ({:?})",
        (bytes_after - bytes) as f64 / 1e6 / hours as f64,
        (ticks_after - ticks) as f64 / 100.0 / hours as f64,
        writes / hours,
        rows as u64 / hours,
        file.metadata().unwrap().len() as f64 / 1e6,
        began.elapsed(),
    );
}

#[tokio::test]
#[ignore = "measures"]
async fn measure_recording_slowly() {
    hours("nobody looks", 60_000, 1, Rate::Background).await;
}

#[tokio::test]
#[ignore = "measures"]
async fn measure_recording_quickly() {
    hours("somebody looks", 2_000, 1, Rate::Watched).await;
}

#[tokio::test]
#[ignore = "measures"]
async fn measure_recording_a_day() {
    hours("nobody looks", 60_000, 23, Rate::Background).await;
}
