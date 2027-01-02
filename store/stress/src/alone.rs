//! Large transactions in a file that its writer has to itself, killed at the
//! moments that matter there. `drive` has these cases:
//!
//! * `cold`: the writer is killed and gone before the next one starts, and what
//!   it left is given to the bare engine as well;
//! * `overlap`: the next one starts while the old process is still dying;
//! * `twins`: two copies run all the time, and one of them has the file;
//! * `snapshot`: it is killed during its own snapshot;
//! * `restore`: its file is damaged or deleted, and it is killed while it puts a
//!   snapshot in its place;
//! * `survivor`: two others work in their files and must not notice anything.
//!
//! Two of three kills wait for the commit to be in the log, which is the moment
//! in which the writer has not yet heard of it.
use crate::{
    Options, judge, large,
    ledger::{Rng, read},
    make_directory,
};
use std::{
    collections::BTreeMap,
    fs::File,
    os::unix::fs::FileExt as _,
    path::PathBuf,
    process::{Child, ExitCode},
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(90);

#[derive(Debug, Default)]
#[allow(dead_code, reason = "printed")]
struct Counts {
    rounds: u32,
    kills: u32,
    /// Its COMMIT was announced, and it had not heard of the end.
    in_commit: u32,
    /// The commit was in the log all the same.
    commit_on_disk: u32,
    /// Part of a transaction was in the log, and no commit.
    half_in_the_log: u32,
    /// The next one started while the old process still existed.
    overlapped: u32,
    /// Two copies were started at once.
    pairs: u32,
    kills_in_a_snapshot: u32,
    kills_in_a_restore: u32,
    restores: u32,
    bare_tried: u32,
    bare_failed: u32,
    /// From the kill to the first confirmed large write after it.
    slowest_return_ms: u128,
}

fn log(options: &Options) -> PathBuf {
    options.database(0).with_extension("db-wal")
}

/// Whether the last frame of the log ends a transaction: `None` if there is no
/// frame, or half of one. A frame is a header of 24 bytes and a page; the
/// second number in the header is not zero in the last frame of a transaction.
fn ends_with_commit(options: &Options) -> Option<bool> {
    const FRAME: u64 = 24 + 4096;
    let file = File::open(log(options)).ok()?;
    let frames = file.metadata().ok()?.len().checked_sub(32)?;
    if frames == 0 || frames % FRAME != 0 {
        return None;
    }
    let mut pages = [0; 4];
    file.read_exact_at(&mut pages, 32 + frames - FRAME + 4)
        .ok()?;
    Some(pages != [0; 4])
}

fn log_length(options: &Options) -> u64 {
    std::fs::metadata(log(options)).map_or(0, |meta| meta.len())
}

/// The process that says it has the file, if it is one of these.
fn owner(options: &Options, copies: &[Child]) -> Option<usize> {
    let lock = std::fs::read_to_string(options.data().join("w0.owner.lock")).ok()?;
    let digits: String = lock.chars().filter(char::is_ascii_digit).collect();
    copies
        .iter()
        .position(|child| child.id().to_string() == digits)
}

struct Writer<'a> {
    options: &'a Options,
    copies: Vec<Child>,
    /// The last transaction that was announced.
    last: i64,
    /// When the newest snapshot was taken that was there before the last damage.
    snapshot_ms: Option<i64>,
}

impl Writer<'_> {
    fn start(&mut self, rng: &mut Rng) {
        self.copies.push(self.options.spawn(0, rng.next()));
    }

    fn until(&mut self, mut condition: impl FnMut(&mut Self) -> bool) -> Result<(), String> {
        let started = Instant::now();
        while !condition(self) {
            for child in &mut self.copies {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(format!("the writer ended: {status}"));
                }
            }
            if started.elapsed() > PATIENCE {
                return Err("the writer hangs".into());
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        Ok(())
    }

    /// Wait for the next announcement, and say how it ended before.
    fn announced(&mut self) -> Result<(), String> {
        self.until(|this| {
            let claims = read(&this.options.directory, 0);
            let next = claims.unsure.last().copied().unwrap_or(0);
            let new = next > this.last;
            this.last = this.last.max(next);
            new
        })
    }

    fn confirmed(&mut self) -> Result<(), String> {
        let from = read(&self.options.directory, 0).committed.len();
        self.until(|this| read(&this.options.directory, 0).committed.len() > from)
    }
}

/// Spoil the file of worker 0, which nobody has open.
fn spoil(options: &Options, rng: &mut Rng) {
    let main = options.database(0);
    if rng.below(2) == 0 {
        std::fs::remove_file(main).expect("remove");
        return;
    }
    let file = File::options().write(true).open(main).expect("open");
    let length = file.metadata().expect("metadata").len();
    // The schema is on the first page; the log may have newer copies of others.
    let garbage = vec![0xa5; 40 << 10];
    file.write_all_at(&garbage, 0).expect("damage");
    file.write_all_at(&garbage, length / 8192 * 4096)
        .expect("damage");
}

/// The rejected files are kept by the store, and would fill the disk here.
fn sweep(options: &Options) {
    for directory in [options.data(), options.data().join("snapshots")] {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().contains(".unreadable-") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn drive(options: &Options) -> ExitCode {
    let case = options.case.as_str();
    if ![
        "cold", "overlap", "twins", "snapshot", "restore", "survivor",
    ]
    .contains(&case)
    {
        eprintln!("no such case: {case}");
        return ExitCode::from(2);
    }
    let survivors = if case == "survivor" { 2 } else { 0 };
    let options = &Options {
        layer: crate::Layer::Store,
        files: store::Files::PerNamespace,
        directory: options.directory.clone(),
        large_mib: options.large_mib.max(1),
        workers: 1 + survivors,
        case: options.case.clone(),
        sync: options.sync.clone(),
        ..*options
    };
    make_directory(options);
    let mut rng = Rng::new(options.seed);
    let mut others: Vec<Child> = (1..=survivors)
        .map(|worker| options.spawn(worker, rng.next()))
        .collect();
    let mut counts = Counts::default();
    let mut bare = BTreeMap::<String, u32>::new();
    let mut problems = Vec::new();
    let mut writer = Writer {
        options,
        copies: Vec::new(),
        last: 0,
        snapshot_ms: None,
    };
    writer.start(&mut rng);
    if case == "twins" {
        writer.start(&mut rng);
    }
    let begun = Instant::now();
    let mut killed = None::<Instant>;
    while counts.rounds < options.rounds as u32
        && begun.elapsed() < Duration::from_secs(options.limit)
    {
        counts.rounds += 1;
        let outcome = round(&mut writer, &mut rng, &mut counts, &mut killed, &mut bare);
        if let Err(problem) = outcome {
            problems.push(format!("round {}: {problem}", counts.rounds));
            break;
        }
        for (index, child) in others.iter_mut().enumerate() {
            if let Ok(Some(status)) = child.try_wait() {
                problems.push(format!("survivor {index} ended: {status}"));
                *child = options.spawn(index + 1, rng.next());
            }
        }
        for worker in 0..options.workers {
            let report = options
                .data()
                .join(format!("she3list.w{worker}.last-recovery"));
            if (worker > 0 || case != "restore") && report.exists() {
                problems.push(format!("worker {worker} had a recovery"));
            }
        }
        sweep(options);
    }
    if problems.is_empty()
        && let Err(problem) = writer.confirmed()
    {
        problems.push(format!("at the end: {problem}"));
    }
    std::fs::write(options.directory.join("stop"), "").expect("stop file");
    for child in others.iter_mut().chain(&mut writer.copies) {
        let deadline = Instant::now() + PATIENCE;
        while !matches!(child.try_wait(), Ok(Some(_))) {
            if Instant::now() > deadline {
                problems.push("a worker hung".into());
                large::kill(child);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let claims = read(&options.directory, 0);
    println!(
        "alone case={case} large_mib={} cache_mib={} seed={} {counts:?}",
        options.large_mib, options.cache_mib, options.seed
    );
    println!(
        "outcomes unknown at a kill: {} found whole, {} absent; announced losses: {}",
        claims.kept,
        claims.absent,
        claims.windows.len()
    );
    for (error, count) in bare {
        println!("bare engine: {count} x {error}");
    }
    large::print_logs(&options.directory);
    let damaged = (case == "restore").then_some(judge::Damaged {
        at_ms: 0,
        snapshot_ms: writer.snapshot_ms,
    });
    problems.extend(judge::judge(options, damaged));
    crate::verdict(options, &problems)
}

fn round(
    writer: &mut Writer,
    rng: &mut Rng,
    counts: &mut Counts,
    killed: &mut Option<Instant>,
    bare: &mut BTreeMap<String, u32>,
) -> Result<(), String> {
    let options = writer.options;
    let case = options.case.as_str();
    writer.confirmed()?;
    if let Some(killed) = killed.take() {
        counts.slowest_return_ms = counts.slowest_return_ms.max(killed.elapsed().as_millis());
    }
    for _ in 0..=rng.below(3) {
        writer.announced()?;
    }
    let partial = options.data().join("snapshots/she3list.w0.partial.db");
    if case == "snapshot" {
        writer.until(|_| partial.exists())?;
        std::thread::sleep(Duration::from_micros(rng.below(40_000)));
    } else if rng.below(3) == 0 {
        std::thread::sleep(Duration::from_micros(rng.below(80_000)));
    } else {
        // The announcement may be of this transaction or, for one that is sent
        // whole, long before it. The log grows, and then ends with a commit.
        let before = log_length(options);
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(5)
            && !(log_length(options) != before && ends_with_commit(options) == Some(true))
        {}
        std::thread::sleep(Duration::from_micros(rng.below(300)));
    }

    let index = if case == "twins" {
        owner(options, &writer.copies).ok_or("nobody has the file")?
    } else {
        0
    };
    let mut old = writer.copies.swap_remove(index);
    old.kill().expect("SIGKILL");
    *killed = Some(Instant::now());
    counts.kills += 1;
    // In a pair, both go now and then, and two new ones start at once.
    if case == "twins" && rng.below(2) == 0 {
        for child in &mut writer.copies {
            child.kill().expect("SIGKILL");
        }
        for mut child in writer.copies.drain(..) {
            child.wait().expect("reap");
        }
        counts.pairs += 1;
        writer.start(rng);
    }
    if matches!(case, "overlap" | "twins") {
        writer.start(rng);
        counts.overlapped += u32::from(matches!(old.try_wait(), Ok(None)));
        old.wait().expect("reap");
        return Ok(());
    }
    old.wait().expect("reap");
    let unsure = !read(&options.directory, 0).unsure.is_empty();
    counts.in_commit += u32::from(unsure);
    match ends_with_commit(options) {
        Some(true) => counts.commit_on_disk += u32::from(unsure),
        _ => counts.half_in_the_log += u32::from(log_length(options) > 32),
    }
    counts.kills_in_a_snapshot += u32::from(partial.exists());
    if case == "cold" {
        counts.bare_tried += 1;
        if let Some(error) = large::bare_engine_fails(options) {
            counts.bare_failed += 1;
            *bare.entry(error).or_default() += 1;
        }
    }
    if case == "restore" {
        writer.snapshot_ms = crate::can_be_restored(options);
        spoil(options, rng);
        let working = options.data().join("she3list.w0.recovering");
        let report = options.last_recovery();
        let _ = std::fs::remove_file(&report);
        for _ in 0..rng.below(4) {
            writer.start(rng);
            writer.until(|_| working.exists() || report.exists())?;
            std::thread::sleep(Duration::from_micros(rng.below(60_000)));
            let mut old = writer.copies.remove(0);
            large::kill(&mut old);
            counts.kills_in_a_restore += u32::from(working.exists());
        }
        counts.restores += 1;
        writer.start(rng);
        writer.until(|_| report.exists() && !working.exists())?;
        return Ok(());
    }
    writer.start(rng);
    Ok(())
}
