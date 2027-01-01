//! Memory, start time and idle processor time of a build of the daemon, with a day of
//! made-up history and 1500 programs. For a comparison run it with two builds:
//!
//! ```text
//! APP_DAEMON_TEST_BINARY=/path/to/app-daemon cargo test --profile store -p app-daemon \
//!     --test session measure -- --ignored --nocapture
//! ```
use super::{
    socket::Peer,
    support::{Session, call, tool},
};
use anyhow::{Context, Result};
use app_api::model::ResourceHistoryPoint;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const APPLICATIONS: usize = 4;
const POINTS: u64 = 5700;
const STARTS: usize = 7;

#[tokio::test]
#[ignore = "measures a release build for a minute"]
async fn measure_start_memory_and_idle_processor_time() -> Result<()> {
    let mut session = Session::start(true).await?;
    let entries = session.root.path().join("data/applications");
    for index in 0..1500 {
        fs::write(
            entries.join(format!("app-{index:04}.desktop")),
            format!(
                "[Desktop Entry]\nType=Application\nName=Application {index:04}\nComment=Edit documents and media\nKeywords=editor;documents;\nCategories=Development;\nExec=true\n"
            ),
        )?;
    }
    call(&session.proxy().await?, "applications.refresh", json!({})).await?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    session.terminate().await?;
    let state = session.root.path().join("state");
    let before = state.join("app-daemon/resource-history-turso-v1.db");
    let after = state.join("she3list/she3list.apphistory.db");
    if before.exists() {
        seed(
            &before,
            "resource_points",
            "cursor_epochs(target_id,epoch)",
            false,
        )
        .await?;
    } else {
        let epochs = "apphistory__cursor_epochs(target_id,last_ms,epoch)";
        seed(&after, "apphistory__resource_points", epochs, true).await?;
    }

    // One start says little: the same build differs by several megabytes.
    let (mut starts, mut pages) = (Vec::new(), Vec::new());
    let (mut fresh, mut used) = (Vec::new(), Vec::new());
    for start in 0..STARTS {
        if start > 0 {
            session.terminate().await?;
        }
        let began = Instant::now();
        session.start_after_shutdown().await?;
        starts.push(began.elapsed());
        tokio::time::sleep(Duration::from_secs(3)).await;
        let process = process(&session)?;
        fresh.push(memory(&process)?);
        let proxy = session.proxy().await?;
        for round in 0..8 {
            let target = format!("app-{:04}.desktop", round % APPLICATIONS);
            let began = Instant::now();
            let params = json!({"target_id": target, "limit": 1000});
            let reply = call(&proxy, "applications.history", params).await?;
            let points = &reply["data"]["history"]["points"];
            anyhow::ensure!(points.as_array().map(Vec::len) == Some(1000), "{reply}");
            pages.push(began.elapsed());
        }
        used.push(memory(&process)?);
    }
    println!("start until answered: {}", middle(&mut starts));
    println!("a page of 1000 points of 5700: {}", middle(&mut pages));
    println!("anonymous MB, 3 s after the start: {}", middle(&mut fresh));
    println!(
        "anonymous MB, after 8 pages of history: {}",
        middle(&mut used)
    );
    // Asked for something, the daemon measures often for a while. Then it is idle.
    tokio::time::sleep(Duration::from_secs(16)).await;
    let process = process(&session)?;
    let ticks = processor(&process)?;
    tokio::time::sleep(Duration::from_secs(20)).await;
    println!(
        "idle: {} ticks of 10 ms in 20 s",
        processor(&process)? - ticks
    );
    println!("anonymous MB, idle after that: {}", memory(&process)?);
    session.terminate().await?;
    for file in [
        before,
        after,
        state.join("app-daemon/software-catalog-turso-v1.db"),
        state.join("she3list/she3list.app.db"),
    ] {
        if let Ok(data) = file.metadata() {
            let name = file
                .file_name()
                .context("name")?
                .to_string_lossy()
                .into_owned();
            println!("{name}: {} MB", data.len() >> 20);
        }
    }
    Ok(())
}

/// One day of points, written past the daemon, which does not run.
async fn seed(path: &Path, table: &str, epochs: &str, short: bool) -> Result<()> {
    let database = turso::Builder::new_local(path.to_str().context("path")?);
    let database = database.build().await?;
    let connection = database.connect()?;
    connection.execute("BEGIN", ()).await?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let end = now / 15_000 * 15_000;
    let sql = format!(
        "INSERT INTO {table}(target_id,timestamp_ms,start_ms,payload,m0_value,m0_peak,m1_value,m1_peak) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)"
    );
    for application in 0..APPLICATIONS {
        let id = format!("app-{application:04}.desktop");
        for index in 0..POINTS {
            let time = end - (POINTS - index) * 15_000;
            let cpu = (index % 40) as f64 / 10.0;
            let memory = 300_000_000 + index * 4096;
            let payload = payload(&point(time, cpu, memory)?, short)?;
            let memory = memory as f64;
            let values = turso::params![
                id.as_str(),
                time as i64,
                (time - 15_000) as i64,
                payload,
                cpu,
                cpu,
                memory,
                memory
            ];
            connection.execute(sql.as_str(), values).await?;
        }
        let epochs = if short {
            format!("INSERT INTO {epochs} VALUES (?1,{end},?2)")
        } else {
            format!("INSERT INTO {epochs} VALUES (?1,?2)")
        };
        connection.execute(epochs, [id.as_str(), "epoch"]).await?;
    }
    connection.execute("COMMIT", ()).await?;
    Ok(())
}

/// An application with a window that computes, reads a little and has no graphics.
fn point(time: u64, cpu: f64, memory: u64) -> Result<ResourceHistoryPoint> {
    Ok(serde_json::from_value(json!({
        "timestamp_ms": time, "duration_ms": 15_000, "coverage": 1.0, "sample_count": 1,
        "cpu_percent": cpu * 16.0, "cpu_percent_of_machine": cpu, "memory_bytes": memory,
        "memory_rss_bytes": memory + 90_000_000, "memory_pss_bytes": memory,
        "memory_private_bytes": memory - 20_000_000, "process_count": 7, "thread_count": 91,
        "major_faults_per_second": 0.13, "logical_read_bytes": 51_234, "logical_write_bytes": 9_876,
        "logical_read_bytes_per_second": 3415.6, "logical_write_bytes_per_second": 658.4,
        "read_operations": 120, "write_operations": 33, "read_operations_per_second": 8.0,
        "write_operations_per_second": 2.2, "open_file_disk_bytes": 1_234_567,
        "referenced_file_disk_bytes": 234_567_890, "network_connection_count": 3,
        "energy_mwh": 0.7, "average_power_watts": 0.168, "energy_source": "rapl",
        "energy_confidence": "low",
        "availability": {"cpu": true, "memory": true, "storage": true, "energy": true},
        "peaks": {"cpu_percent": cpu * 16.0, "cpu_percent_of_machine": cpu, "memory_bytes": memory}
    }))?)
}

/// As each version of the daemon stores it: `history/payload.rs`.
fn payload(point: &ResourceHistoryPoint, short: bool) -> Result<String> {
    fn shorten(fields: &mut Value) {
        if let Some(fields) = fields.as_object_mut() {
            fields.retain(|name, value| {
                if name != "availability" {
                    shorten(value);
                }
                *value != json!(0)
                    && *value != json!(0.0)
                    && *value != json!({})
                    && *value != json!("")
            });
        }
    }
    let mut value = serde_json::to_value(point)?;
    if short {
        shorten(&mut value);
        return Ok(value.to_string());
    }
    Ok(serde_json::to_string(point)?)
}

fn process(session: &Session) -> Result<PathBuf> {
    Ok(Path::new("/proc").join(session.daemon_pid()?.as_raw_pid().to_string()))
}

fn middle<T: Ord + std::fmt::Debug>(values: &mut [T]) -> String {
    values.sort();
    let (first, last) = (&values[0], &values[values.len() - 1]);
    format!(
        "median {:?}, {first:?} to {last:?}",
        values[values.len() / 2]
    )
}

/// What the process has for itself, in megabytes. The program file is not counted: the
/// builds share it with each other, or not.
fn memory(process: &Path) -> Result<u64> {
    let rollup = fs::read_to_string(process.join("smaps_rollup"))?;
    let line = rollup.lines().find(|line| line.starts_with("Anonymous:"));
    let size = line.and_then(|line| line.split_whitespace().nth(1));
    Ok(size.context("anonymous memory")?.parse::<u64>()? / 1024)
}

fn processor(process: &Path) -> Result<u64> {
    let stat = fs::read_to_string(process.join("stat"))?;
    let fields = stat.rsplit(')').next().context("stat")?;
    let fields: Vec<_> = fields.split_whitespace().collect();
    Ok(fields[11].parse::<u64>()? + fields[12].parse::<u64>()?)
}

/// Forty made-up applications with a window and seven processes each.
struct Busy(Vec<tokio::process::Child>);

const BUSY: usize = 40;

impl Busy {
    async fn start(session: &Session) -> Result<Self> {
        let entries = session.root.path().join("data/applications");
        let (mut processes, mut windows) = (Vec::new(), Vec::new());
        for index in 0..BUSY {
            let entry = format!("[Desktop Entry]\nType=Application\nName=App {index}\nExec=true\n");
            fs::write(entries.join(format!("busy-{index}.desktop")), entry)?;
            // Longer than any measurement: what has ended costs nothing to read.
            let many = "for i in 1 2 3 4 5 6; do sleep 7200 & done; wait";
            let mut command = tokio::process::Command::new(tool("sh")?);
            command
                .args(["-c", many])
                .kill_on_drop(true)
                .process_group(0);
            let process = command.spawn()?;
            let pid = process.id().context("pid")?;
            processes.push(process);
            windows.push(json!({
                "address": format!("0x{:x}", 0x1000 + index), "pid": pid,
                "class": format!("busy-{index}"), "workspace": {"id": 1, "name": "1"}
            }));
        }
        session.compositor.set(&json!(windows).to_string());
        let proxy = session.proxy().await?;
        call(&proxy, "applications.refresh", json!({})).await?;
        Ok(Self(processes))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        for pid in self.0.iter().filter_map(tokio::process::Child::id) {
            if let Some(group) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
        }
    }
}

/// What has been written by the process so far, in bytes.
fn written(process: &Path) -> Result<u64> {
    let io = fs::read_to_string(process.join("io"))?;
    let line = io.lines().find_map(|line| line.strip_prefix("wchar: "));
    Ok(line.context("wchar")?.parse()?)
}

/// What it costs to read the figures while somebody asks. The readings in the background
/// are the same, only rarer.
#[tokio::test]
#[ignore = "measures a release build for a minute"]
async fn measure_reading() -> Result<()> {
    let session = Session::start(true).await?;
    let _busy = Busy::start(&session).await?;
    let proxy = session.proxy().await?;
    let daemon = process(&session)?;
    let question = |limit| {
        let params = json!({"query": "busy", "limit": limit});
        call(&proxy, "applications.query", params)
    };
    question(1).await?;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let (ticks, bytes) = (processor(&daemon)?, written(&daemon)?);
    for _ in 0..4 {
        question(1).await?;
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    let ticks = processor(&daemon)? - ticks;
    let bytes = written(&daemon)? - bytes;
    println!("asked for 40 s: {ticks} ticks of 10 ms, {bytes} bytes written");
    let running = question(100).await?;
    let running = running["data"]["applications"]["applications"].as_array();
    let running = running.context("applications")?.iter();
    let running = running.filter(|it| it["running"] == true).count();
    anyhow::ensure!(running == BUSY, "{running} are running");
    Ok(())
}

/// What is really recorded, by the process with its own clocks.
async fn recorded(watched: bool, lasting: Duration) -> Result<()> {
    let session = Session::start(true).await?;
    let _busy = Busy::start(&session).await?;
    let daemon = process(&session)?;
    let mut peer = Peer::open(&session).await?;
    // The start asked for something, and that counts for 15 s.
    tokio::time::sleep(Duration::from_secs(17)).await;
    if watched {
        let streams = json!({"op": "subscribe", "streams": [app_api::stream::RESOURCES]});
        peer.request(streams).await?;
    }
    let (ticks, bytes) = (processor(&daemon)?, written(&daemon)?);
    let since = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let began = Instant::now();
    let mut readings = 0;
    if !watched {
        // Nothing comes, and waiting for it ends with an error before long.
        tokio::time::sleep(lasting).await;
    }
    while began.elapsed() < lasting {
        let left = lasting.saturating_sub(began.elapsed());
        let event = peer.event(app_api::stream::RESOURCES);
        if let Ok(event) = tokio::time::timeout(left, event).await {
            readings += usize::from(event?["event"] == "changed");
        } else {
            break;
        }
    }
    let seconds = began.elapsed().as_secs_f64();
    let ticks = processor(&daemon)? - ticks;
    // What waits in memory is written before the answer.
    let (mut points, mut first) = (0, Vec::new());
    for index in 0..BUSY {
        let params = json!({"target_id": format!("busy-{index}.desktop"), "since_ms": since, "limit": 10_000});
        let reply = peer.call("applications.history", params).await?;
        let found = reply["data"]["history"]["points"]
            .as_array()
            .context("points")?;
        points += found.len();
        if index == 0 {
            let time = |point: &Value, name: &str| point[name].as_u64().unwrap_or_default();
            first = found
                .iter()
                .map(|it| (time(it, "timestamp_ms"), time(it, "duration_ms")))
                .collect();
        }
    }
    let bytes = written(&daemon)? - bytes;
    let gaps: Vec<_> = first
        .windows(2)
        .map(|two| two[1].0 as i64 - two[1].1 as i64 - two[0].0 as i64)
        .collect();
    let hour = 3600.0 / seconds;
    println!("watched {watched}, {seconds:.0} s, {readings} readings heard of");
    println!(
        "one application: {:?}",
        first.iter().map(|it| it.1).collect::<Vec<_>>()
    );
    println!("between its points: {gaps:?}");
    println!(
        "for an hour: {:.0} points of each, {:.1} MB written, {:.1} s of processor time",
        points as f64 / BUSY as f64 * hour,
        bytes as f64 * hour / 1e6,
        ticks as f64 * hour / 100.0
    );
    Ok(())
}

#[tokio::test]
#[ignore = "measures a release build for a minute"]
async fn measure_recorded_while_watched() -> Result<()> {
    recorded(true, Duration::from_secs(75)).await
}

/// How much is written depends on the size of the file, so this takes longer.
#[tokio::test]
#[ignore = "measures a release build for twenty minutes"]
async fn measure_recorded_while_watched_for_long() -> Result<()> {
    recorded(true, Duration::from_secs(1200)).await
}

#[tokio::test]
#[ignore = "measures a release build for eleven minutes"]
async fn measure_recorded_in_the_background() -> Result<()> {
    recorded(false, Duration::from_secs(660)).await
}

/// How long a panel counts as watching that hangs and reads nothing any more: until the
/// buffer of its connection is full and a write to it has waited too long.
#[tokio::test]
#[ignore = "waits for a full buffer, about six minutes"]
async fn measure_a_watcher_that_hangs() -> Result<()> {
    let session = Session::start(true).await?;
    let files = process(&session)?.join("fd");
    let sockets = || -> Result<BTreeSet<PathBuf>> {
        let links = fs::read_dir(&files)?.filter_map(|file| fs::read_link(file.ok()?.path()).ok());
        Ok(links
            .filter(|it| it.to_string_lossy().starts_with("socket:"))
            .collect())
    };
    let before = sockets()?;
    let mut peer = Peer::open(&session).await?;
    let streams = json!({"op": "subscribe", "streams": [app_api::stream::RESOURCES]});
    peer.request(streams).await?;
    let began = Instant::now();
    let own: BTreeSet<_> = sockets()?.difference(&before).cloned().collect();
    anyhow::ensure!(own.len() == 1, "{own:?}");
    while !sockets()?.is_disjoint(&own) {
        anyhow::ensure!(began.elapsed() < Duration::from_secs(1800), "still open");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let lasted = began.elapsed();
    let mut heard = 0;
    while peer.event(app_api::stream::RESOURCES).await.is_ok() {
        heard += 1;
    }
    println!("between hanging and the end: {lasted:?}, {heard} events in the buffer");
    Ok(())
}
