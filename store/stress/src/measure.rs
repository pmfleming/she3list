//! What the two layouts cost, measured the same way.
//!
//! * `--case writes`: how long transactions of different sizes take, with a small
//!   and a large page cache. All combinations take turns, so that whatever else
//!   the machine does falls on all of them;
//! * `--case starts`: how long a start and a snapshot take, by size of the
//!   database;
//! * `--case idle`: what a process with one or three namespaces keeps.
use crate::{
    Options,
    ledger::{LONG_PART, now_ms},
    store_layer,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant},
};
use store::{Files, Ready, Registration, Statement, Store, StoreConfig, sql};

const LAYOUTS: [(Files, &str); 2] = [
    (Files::Shared, "shared"),
    (Files::PerNamespace, "per-namespace"),
];
/// `INSERT`s of so many bytes each.
const ROWS: [(usize, &str); 2] = [(1000, "1000 B"), (LONG_PART, "64 KiB")];
const PATIENCE: Duration = Duration::from_secs(120);

fn config(directory: &Path, files: Files) -> StoreConfig {
    let mut config = store_layer::config(directory, files);
    config.busy_wait = PATIENCE + Duration::from_secs(1);
    config.snapshot_interval = None;
    config
}

fn registration(worker: usize, cache_mib: usize) -> Registration {
    let mut registration = store_layer::registration(worker);
    registration.write_cache_kib = (cache_mib << 10) as u32;
    registration.transaction_limit = PATIENCE;
    registration.queue.bytes = 64 << 20;
    registration
}

/// Statements count towards the size, so it is a little less in rows.
/// New rows, and with them the ones of the transaction before the last go, as
/// in a table that is replaced again and again.
fn statements(tx: i64, mib: usize, length: usize) -> Vec<Statement> {
    let text = format!("{tx:08}").repeat(length / 8);
    let mut all: Vec<Statement> = (0..((mib << 20) / (length + 140)) as i64)
        .map(|part| {
            let insert = "INSERT INTO w0__body(tx,part,payload) VALUES (?1,?2,?3)";
            sql!(insert, tx, part, text.clone())
        })
        .collect();
    all.push(sql!("DELETE FROM w0__body WHERE tx < ?1", tx - 1));
    all
}

async fn ready(store: &Store, worker: usize) -> Ready {
    let namespace = store.namespace(&format!("w{worker}"));
    // A finer look than `ready_within`, whose steps would show in the result.
    let begun = Instant::now();
    loop {
        match namespace.ready() {
            Ok(ready) => return ready,
            Err(error) if begun.elapsed() > PATIENCE => panic!("{error}"),
            Err(_) => tokio::time::sleep(Duration::from_micros(200)).await,
        }
    }
}

fn summary(times: &mut [Duration]) -> String {
    times.sort_unstable();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    format!(
        "n={} min={:.0} median={:.0} max={:.0} ms",
        times.len(),
        ms(times[0]),
        ms(times[times.len() / 2]),
        ms(times[times.len() - 1])
    )
}

fn fresh(options: &Options, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let directory = options.directory.join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("directory");
    let private = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&directory, private).expect("permissions");
    directory
}

async fn writes(options: &Options) {
    let sizes: &[usize] = match options.large_mib {
        0 => &[1, 4, 8, 16, 31],
        ref only => std::slice::from_ref(only),
    };
    let mut times = BTreeMap::<(usize, usize, usize, usize), Vec<Duration>>::new();
    let begun = Instant::now();
    for _ in 0..options.rounds {
        for (r, (length, _)) in ROWS.into_iter().enumerate() {
            for mib in sizes {
                for cache in [1, 64] {
                    for (l, (files, _)) in LAYOUTS.into_iter().enumerate() {
                        if begun.elapsed() > Duration::from_secs(options.limit) {
                            continue;
                        }
                        let directory = fresh(options, "writes");
                        let store =
                            Store::start(config(&directory, files), vec![registration(0, cache)]);
                        let ready = ready(&store, 0).await;
                        // The first two fill an empty table. The next ones
                        // replace what is there, and those count.
                        for tx in 0..4 {
                            let statements = statements(tx, *mib, length);
                            let started = Instant::now();
                            ready.write(statements).await.expect("write");
                            if tx > 1 {
                                let key = (r, *mib, cache, l);
                                times.entry(key).or_default().push(started.elapsed());
                            }
                        }
                        drop(ready);
                        assert!(store.shutdown(PATIENCE).await);
                    }
                }
            }
        }
    }
    for ((r, mib, cache, l), mut times) in times {
        println!(
            "write of {mib:2} MiB in rows of {} | cache {cache:2} MiB | {:13} | {}",
            ROWS[r].1,
            LAYOUTS[l].1,
            summary(&mut times)
        );
    }
}

async fn starts(options: &Options) {
    let mut times = BTreeMap::<(usize, &str, usize), Vec<Duration>>::new();
    let mut pages = BTreeMap::new();
    for mib in [0, 16, 64, 256] {
        for (l, (files, name)) in LAYOUTS.into_iter().enumerate() {
            let directory = fresh(options, &format!("starts-{name}"));
            let config = config(&directory, files);
            let store = Store::start(config.clone(), vec![registration(0, 1)]);
            let open = ready(&store, 0).await;
            for tx in 0..mib / 16 {
                let length = 1000;
                let mut all = statements(tx as i64, 16, length);
                all.pop();
                open.write(all).await.expect("fill");
            }
            drop(open);
            assert!(store.shutdown(PATIENCE).await);
            let main = std::fs::read_dir(&directory).expect("list");
            let size = main
                .flatten()
                .filter(|entry| entry.path().extension().is_some_and(|end| end == "db"))
                .map(|entry| entry.metadata().map_or(0, |meta| meta.len()))
                .sum::<u64>();
            pages.insert((mib, l), size >> 20);
            for _ in 0..options.rounds {
                let started = Instant::now();
                let store = Store::start(config.clone(), vec![registration(0, 1)]);
                let open = ready(&store, 0).await;
                let key = |what| (mib, what, l);
                times
                    .entry(key("start"))
                    .or_default()
                    .push(started.elapsed());
                let started = Instant::now();
                store.snapshot().await.result.expect("snapshot");
                times
                    .entry(key("snapshot"))
                    .or_default()
                    .push(started.elapsed());
                drop(open);
                let started = Instant::now();
                assert!(store.shutdown(PATIENCE).await);
                times.entry(key("end")).or_default().push(started.elapsed());
            }
            let _ = std::fs::remove_dir_all(directory);
        }
    }
    for ((mib, what, l), mut times) in times {
        println!(
            "{what:8} | {:3} MiB in the file | {:13} | {}",
            pages[&(mib, l)],
            LAYOUTS[l].1,
            summary(&mut times)
        );
    }
}

/// `VmRSS` and the like, in KiB.
fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with(name));
    let digits = line.unwrap_or_default().split_whitespace().nth(1);
    digits.and_then(|digits| digits.parse().ok()).unwrap_or(0)
}

/// One process, one layout: `workers` namespaces, `large_mib` written to the
/// first of them, then nothing.
async fn idle(options: &Options) {
    let directory = fresh(options, "idle");
    let count = |path: &str| std::fs::read_dir(path).map_or(0, Iterator::count);
    let before = (
        count("/proc/self/fd"),
        count("/proc/self/task"),
        status("VmRSS"),
    );
    let cache = options.cache_mib.max(1);
    let namespaces = (0..options.workers).map(|worker| registration(worker, cache));
    let store = Store::start(config(&directory, options.files), namespaces.collect());
    for worker in 0..options.workers {
        let ready = ready(&store, worker).await;
        let body = format!("INSERT INTO w{worker}__body(tx,part,payload) VALUES (1,1,'x')");
        ready.write(vec![sql!(body)]).await.expect("write");
        let look = format!("SELECT count(*) FROM w{worker}__body");
        ready.query(sql!(look)).await.expect("read");
    }
    if options.large_mib > 0 {
        let ready = ready(&store, 0).await;
        for tx in 0..3 {
            let statements = statements(tx, options.large_mib, 1000);
            ready.write(statements).await.expect("write");
        }
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    println!(
        "{:13} | {} namespaces | cache {cache:2} MiB | largest write {:2} MiB | +{} handles, +{} threads, +{} KiB in memory, peak {} KiB",
        options.files_name(),
        options.workers,
        options.large_mib,
        count("/proc/self/fd") - before.0,
        count("/proc/self/task") - before.1,
        status("VmRSS").saturating_sub(before.2),
        status("VmHWM"),
    );
    assert!(store.shutdown(PATIENCE).await);
}

pub fn drive(options: &Options) -> ExitCode {
    std::fs::create_dir_all(&options.directory).expect("directory");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    println!("case={} at {}", options.case, now_ms());
    match options.case.as_str() {
        "writes" => runtime.block_on(writes(options)),
        "starts" => runtime.block_on(starts(options)),
        "one" => runtime.block_on(idle(options)),
        "idle" => {
            for (workers, cache, mib) in [
                (1, 1, 0),
                (3, 1, 0),
                (1, 1, 16),
                (1, 64, 16),
                (1, 64, 31),
                (3, 64, 0),
            ] {
                for (_, files) in LAYOUTS {
                    let status = Command::new(std::env::current_exe().expect("own path"))
                        .args(["measure", "--case", "one", "--files", files, "--dir"])
                        .arg(&options.directory)
                        .args(["--workers", &workers.to_string()])
                        .args(["--cache-mib", &cache.to_string()])
                        .args(["--large-mib", &mib.to_string()])
                        .status()
                        .expect("measure");
                    assert!(status.success());
                }
            }
        }
        other => {
            eprintln!("no such case: {other}");
            return ExitCode::from(2);
        }
    }
    let _ = std::fs::remove_dir_all(&options.directory);
    ExitCode::SUCCESS
}
