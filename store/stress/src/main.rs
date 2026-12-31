//! `store-stress run` starts worker processes on one database file, kills some
//! of them at random, and then judges the file against the workers' ledgers.
mod engine_layer;
mod ledger;

use engine_layer::{Settings, integer, open, run};
use ledger::{Ledger, Rng, payload_ok, read, tables, waits};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    time::{Duration, Instant},
};
use turso::core::Value;

struct Options {
    directory: PathBuf,
    seconds: u64,
    workers: usize,
    kill_every_ms: u64,
    seed: u64,
    rows: i64,
    keep: i64,
    worker: usize,
}

fn options(arguments: &[String]) -> Options {
    let value = |name: &str, default: u64| {
        arguments
            .iter()
            .position(|argument| argument == name)
            .and_then(|index| arguments.get(index + 1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let directory = arguments
        .iter()
        .position(|argument| argument == "--dir")
        .and_then(|index| arguments.get(index + 1))
        .map_or_else(|| std::env::temp_dir().join(format!("store-stress-{}", std::process::id())), PathBuf::from);
    Options {
        directory,
        seconds: value("--seconds", 20),
        workers: value("--workers", 8) as usize,
        kill_every_ms: value("--kill-every-ms", 300),
        seed: value("--seed", 1),
        rows: value("--rows", 6) as i64,
        keep: value("--keep", 2000) as i64,
        worker: value("--worker", 0) as usize,
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let options = options(&arguments);
    match arguments.first().map(String::as_str) {
        Some("run") => drive(&options),
        Some("worker") => worker(&options),
        _ => {
            eprintln!("usage: store-stress run [--seconds N] [--workers N] [--kill-every-ms N] [--seed N] [--rows N] [--keep N] [--dir PATH]");
            ExitCode::from(2)
        }
    }
}

fn worker(options: &Options) -> ExitCode {
    let mut ledger = Ledger::open(&options.directory, options.worker, options.keep).expect("ledger");
    let settings = Settings {
        worker: options.worker,
        workers: options.workers,
        seed: options.seed,
        rows: options.rows,
    };
    let path = options.directory.join("stress.db");
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        engine_layer::work(&path, &mut ledger, &settings)
    })) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            ledger.error(&error);
            ExitCode::FAILURE
        }
        Err(_) => {
            ledger.error("panic");
            ExitCode::FAILURE
        }
    }
}

fn spawn(options: &Options, worker: usize, seed: u64) -> Child {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(options.directory.join(format!("stderr-{worker}")))
        .expect("worker log");
    Command::new(std::env::current_exe().expect("own path"))
        .arg("worker")
        .args(["--dir", options.directory.to_str().expect("utf-8")])
        .args(["--worker", &worker.to_string()])
        .args(["--workers", &options.workers.to_string()])
        .args(["--rows", &options.rows.to_string()])
        .args(["--keep", &options.keep.to_string()])
        .args(["--seed", &seed.to_string()])
        .stderr(Stdio::from(log))
        .spawn()
        .expect("spawn worker")
}

fn drive(options: &Options) -> ExitCode {
    std::fs::create_dir_all(&options.directory).expect("directory");
    let mut rng = Rng::new(options.seed);
    let mut children: Vec<Child> = (0..options.workers)
        .map(|worker| spawn(options, worker, rng.next()))
        .collect();
    let end = Instant::now() + Duration::from_secs(options.seconds);
    let (mut kills, mut failures) = (0_u32, 0_u32);
    let mut wal_peak = 0;
    while Instant::now() < end {
        let pause = if options.kill_every_ms == 0 { 200 } else { 1 + rng.below(options.kill_every_ms * 2) };
        std::thread::sleep(Duration::from_millis(pause));
        wal_peak = wal_peak.max(std::fs::metadata(options.directory.join("stress.db-wal")).map_or(0, |meta| meta.len()));
        for (worker, child) in children.iter_mut().enumerate() {
            if let Ok(Some(status)) = child.try_wait() {
                if !status.success() {
                    failures += 1;
                }
                *child = spawn(options, worker, rng.next());
            }
        }
        if options.kill_every_ms > 0 {
            let victim = rng.below(options.workers as u64) as usize;
            children[victim].kill().expect("SIGKILL");
            children[victim].wait().expect("reap");
            kills += 1;
            children[victim] = spawn(options, victim, rng.next());
        }
    }
    std::fs::write(options.directory.join("stop"), "").expect("stop file");
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut hung = 0;
    for child in &mut children {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    failures += u32::from(!status.success());
                    break;
                }
                _ if Instant::now() > deadline => {
                    hung += 1;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    println!("workers={} seconds={} kills={kills} worker_failures={failures} hung={hung} wal_peak_bytes={wal_peak} seed={}", options.workers, options.seconds, options.seed);
    let problems = judge(options);
    for problem in problems.iter().take(40) {
        println!("PROBLEM {problem}");
    }
    println!("directory={}", options.directory.display());
    if problems.is_empty() && hung == 0 {
        println!("RESULT sound");
        ExitCode::SUCCESS
    } else {
        println!("RESULT {} problems", problems.len());
        ExitCode::FAILURE
    }
}

fn judge(options: &Options) -> Vec<String> {
    let mut problems = Vec::new();
    let waits = waits(&options.directory, options.workers);
    if let (Some(last), Some(middle)) = (waits.last(), waits.get(waits.len() / 2)) {
        println!(
            "write-lock wait: n={} p50={}us p99={}us max={}us",
            waits.len(), middle, waits[waits.len() * 99 / 100], last
        );
    }
    let path = options.directory.join("stress.db");
    for multiprocess in [true, false] {
        problems.extend(judge_file(options, &path, multiprocess));
    }
    problems
}

fn judge_file(options: &Options, path: &Path, multiprocess: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let database = match open(path, multiprocess) {
        Ok(database) => database,
        Err(error) => return vec![format!("final open (multiprocess={multiprocess}): {error}")],
    };
    let connection = match database.connect() {
        Ok(connection) => connection,
        Err(error) => return vec![format!("final connect: {error}")],
    };
    match run(&connection, "PRAGMA integrity_check", &[]) {
        Ok(rows) if rows.len() == 1 && matches!(&rows[0][0], Value::Text(text) if text.as_str() == "ok") => {}
        other => problems.push(format!("integrity_check: {other:?}")),
    }
    let (mut committed, mut present, mut busy, mut read_busy, mut rolled_back, mut unsure_kept, mut unsure_lost) = (0, 0, 0, 0, 0, 0, 0);
    for worker in 0..options.workers {
        let claims = read(&options.directory, worker);
        for error in &claims.errors {
            problems.push(format!("worker {worker} failed: {error}"));
        }
        committed += claims.committed.len();
        busy += claims.busy;
        read_busy += claims.read_busy;
        rolled_back += claims.rolled_back;
        let (head, body) = tables(worker);
        let heads = match run(&connection, &format!("SELECT tx, rows FROM {head} ORDER BY tx"), &[]) {
            Ok(rows) => rows,
            Err(error) => {
                if !claims.committed.is_empty() {
                    problems.push(format!("worker {worker}: heads unreadable: {error}"));
                }
                continue;
            }
        };
        let found: Vec<(i64, i64)> = heads.iter().filter_map(|row| Some((row[0].as_int()?, row[1].as_int()?))).collect();
        present += found.len();
        let known: std::collections::BTreeSet<i64> = claims.committed.iter().copied().collect();
        let unsure: std::collections::BTreeSet<i64> = claims.unsure.iter().copied().collect();
        let found_set: std::collections::BTreeSet<i64> = found.iter().map(|(tx, _)| *tx).collect();
        // Deletion happens in transactions divisible by 16 that were kept.
        let cut = known.iter().chain(unsure.intersection(&found_set)).filter(|tx| **tx % 16 == 0).max().map_or(i64::MIN, |tx| tx - options.keep);
        for tx in known.iter().filter(|tx| **tx >= cut && !found_set.contains(tx)) {
            problems.push(format!("worker {worker}: committed transaction {tx} LOST"));
        }
        for tx in found_set.iter().filter(|tx| !known.contains(tx) && !unsure.contains(tx)) {
            problems.push(format!("worker {worker}: transaction {tx} present but never committed"));
        }
        unsure_kept += unsure.intersection(&found_set).count();
        unsure_lost += unsure.difference(&found_set).count();
        let mut parts = std::collections::BTreeMap::<i64, i64>::new();
        match run(&connection, &format!("SELECT tx, part, payload FROM {body}"), &[]) {
            Ok(rows) => {
                for row in rows {
                    let (Some(tx), Some(part), Value::Text(text)) = (row[0].as_int(), row[1].as_int(), &row[2]) else {
                        problems.push(format!("worker {worker}: malformed body {row:?}"));
                        continue;
                    };
                    if !payload_ok(worker, tx, part, text.as_str()) {
                        problems.push(format!("worker {worker}: transaction {tx} part {part} DAMAGED"));
                    }
                    *parts.entry(tx).or_default() += 1;
                }
            }
            Err(error) => problems.push(format!("worker {worker}: bodies unreadable: {error}")),
        }
        for (tx, rows) in &found {
            if parts.remove(tx) != Some(*rows) {
                problems.push(format!("worker {worker}: transaction {tx} TORN"));
            }
        }
        for tx in parts.keys() {
            problems.push(format!("worker {worker}: body rows without transaction {tx}"));
        }
    }
    let pages = integer(&connection, "PRAGMA page_count").unwrap_or(-1);
    println!("judged multiprocess={multiprocess}: committed={committed} present={present} rolled_back={rolled_back} killed_in_commit(kept={unsure_kept}, absent={unsure_lost}) busy={busy} read_busy={read_busy} pages={pages}");
    problems
}
