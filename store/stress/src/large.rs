//! Large transactions, killed on purpose while they are being written.
//!
//! Turso keeps an index of the log in shared memory. A writer that dies while
//! committing leaves entries there that make the engine of the next writer
//! panic, the more likely the larger the transaction (turso#9005). `drive`
//! brings that about again and again, in four cases:
//!
//! * `survivor`: other processes read and write their own namespaces all the time;
//! * `joiner`: one process that only reads survives, and a new one joins it;
//! * `cold`: nobody survives, and a new process starts alone;
//! * `cleanup`: two processes that only read survive, and whichever cleans up
//!   after the dead writer is killed while doing so.
//!
//! In `joiner` a process that starts after the kill is often killed as well,
//! before it has the file open: the engine may be building the index again.
//!
//! In `cold`, what the dead writer left is copied and given to the
//! bare engine as well. That says how often the danger was real.
use crate::{
    Options, engine_layer, judge,
    ledger::{
        LONG_PART, LONG_PARTS, Ledger, Rng, SHORT_PART, SHORT_PARTS, payload, payload_ok, read,
        tables,
    },
    make_directory, store_layer,
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Write as _,
    path::Path,
    process::{Child, Command, ExitCode, Stdio},
    time::{Duration, Instant},
};
use store::{ReadOnly, Ready, Registration, Statement, Store, StoreConfig, WriteError, sql};

/// Large transactions kept in the database.
pub const KEEP: i64 = 4;
const SOON: Duration = Duration::from_secs(60);
/// The numbers under which the processes that only read write their logs.
const PEEK: usize = 9;
const PEEK_TOO: usize = 8;

/// Enough for the largest transactions on a busy machine.
fn limit(mib: usize) -> Duration {
    Duration::from_secs(3.max(mib as u64))
}

pub fn config(mut config: StoreConfig, mib: usize) -> StoreConfig {
    config.busy_wait = limit(mib) + Duration::from_secs(1);
    config.snapshot_interval = Some(Duration::from_secs(15));
    config.snapshots_kept = 2;
    config
}

/// `cache_mib` is that of the connection that writes. 0: what the crate sets.
pub fn registration(mib: usize, cache_mib: usize) -> Registration {
    let mut registration = store_layer::registration(0);
    // Shorter than `busy_wait`, as it must be.
    registration.transaction_limit = limit(mib);
    registration.queue.bytes = 64 << 20;
    if cache_mib > 0 {
        registration.write_cache_kib = (cache_mib << 10) as u32;
    }
    registration
}

pub fn statements(tx: i64, mib: usize) -> Vec<Statement> {
    let (head, body) = tables(0);
    // Two of four transactions have few long rows, the others many short ones.
    let (first, length) = if tx % 4 < 2 {
        (LONG_PARTS, LONG_PART)
    } else {
        (SHORT_PARTS, SHORT_PART)
    };
    // Statements count towards the allowance, so 32 MiB becomes a little less.
    let parts = ((mib << 20) / (length + 140)).max(1) as i64;
    let mut all: Vec<Statement> = (first..first + parts)
        .map(|part| {
            let insert = format!("INSERT INTO {body}(tx,part,payload) VALUES (?1,?2,?3)");
            sql!(insert, tx, part, payload(0, tx, part))
        })
        .collect();
    let insert = format!("INSERT INTO {head}(tx,rows) VALUES (?1,?2)");
    all.push(sql!(insert, tx, parts));
    if tx % KEEP == 0 {
        for table in [&body, &head] {
            all.push(sql!(
                format!("DELETE FROM {table} WHERE tx < ?1"),
                tx - KEEP
            ));
        }
    }
    all
}

/// The worker that writes them.
pub fn work(options: &Options, ledger: &mut Ledger) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let own = registration(options.large_mib, options.cache_mib);
        let store = Store::start(options.config(), vec![own]);
        watch(&store, options, "w0");
        tokio::spawn(store_layer::attend(store.namespace("w0"), options.seed));
        let result = write(&store, options, ledger).await;
        let ended = store.shutdown(Duration::from_secs(20)).await;
        result?;
        ended
            .then_some(())
            .ok_or_else(|| "the store did not shut down".into())
    })
}

async fn write(store: &Store, options: &Options, ledger: &mut Ledger) -> Result<(), String> {
    let namespace = store.namespace("w0");
    let Some(mut next) = store_layer::first_turn(store, "w0", ledger).await? else {
        return Ok(());
    };
    let mut first = true;
    while !ledger.stop_requested() {
        let ready = namespace
            .ready_within(SOON)
            .await
            .map_err(|error| format!("never available: {error}"))?;
        if first {
            check_own(&ready, options, ledger).await?;
            ledger.note("checked", next);
            first = false;
        }
        let mut statements = statements(next, options.large_mib);
        // Every other transaction announces only its COMMIT, so that kills
        // meet that one often enough.
        let outcome = if next % 2 == 0 {
            ledger.committing(next);
            ready.write(statements).await.map(drop)
        } else {
            async {
                let mut open = ready.transaction().await?;
                for statement in statements.drain(..) {
                    open.execute(statement).await?;
                }
                ledger.committing(next);
                open.commit().await.map(drop)
            }
            .await
        };
        match outcome {
            Ok(()) => ledger.committed(next),
            Err(WriteError::Uncertain(_)) => {
                ledger.note("uncertain", next);
                namespace.reopen();
            }
            Err(WriteError::FileBusy) => ledger.note("busy", next),
            Err(WriteError::TimedOut) => ledger.note("timedout", next),
            Err(WriteError::Unavailable(_)) => ledger.note("unavailable", next),
            Err(other) => return Err(format!("write: {other}")),
        }
        next += 1;
    }
    Ok(())
}

/// The first thing after a start: everything that was confirmed is there, and
/// what was not is there whole or not at all.
async fn check_own(ready: &Ready, options: &Options, ledger: &mut Ledger) -> Result<(), String> {
    let (head, body) = tables(0);
    let claims = read(&options.directory, 0);
    let mut results = ready
        .query_all(vec![
            sql!(format!("SELECT tx, rows FROM {head} ORDER BY tx")),
            sql!(format!("SELECT tx, part, payload FROM {body}")),
        ])
        .await
        .map_err(|error| format!("first read: {error}"))?;
    let (bodies, heads) = (results.pop(), results.pop());
    let mut parts = BTreeMap::<i64, i64>::new();
    for row in bodies.unwrap_or_default() {
        let (Some(tx), Some(part), Some(text)) = (row.integer(0), row.integer(1), row.text(2))
        else {
            return Err("first read: malformed row".into());
        };
        if !payload_ok(0, tx, part, text) {
            return Err(format!("first read: transaction {tx} part {part} DAMAGED"));
        }
        *parts.entry(tx).or_default() += 1;
    }
    let mut found = Vec::new();
    for row in heads.unwrap_or_default() {
        let (Some(tx), Some(rows)) = (row.integer(0), row.integer(1)) else {
            return Err("first read: malformed head".into());
        };
        if parts.remove(&tx) != Some(rows) {
            return Err(format!("first read: transaction {tx} TORN"));
        }
        found.push(tx);
    }
    if !parts.is_empty() {
        return Err(format!("first read: rows without a head: {parts:?}"));
    }
    let cut = found.iter().filter(|tx| **tx % KEEP == 0).max();
    let cut = cut.map_or(i64::MIN, |tx| tx - KEEP);
    if let Some(tx) = claims
        .committed
        .iter()
        .find(|tx| **tx >= cut && !found.contains(tx) && !claims.given_up(**tx))
    {
        return Err(format!("first read: committed transaction {tx} LOST"));
    }
    // From now on their outcome is known, and must not change any more.
    for tx in claims.unsure.iter().filter(|tx| **tx >= cut) {
        ledger.settled(*tx, found.contains(tx));
    }
    Ok(())
}

/// Write down every reason for which the namespace could not be used.
fn watch(store: &Store, options: &Options, name: &str) {
    let namespace = store.namespace(name);
    let path = options.directory.join(format!("events-{name}"));
    tokio::spawn(async move {
        let mut file = File::options()
            .create(true)
            .append(true)
            .open(path)
            .expect("events");
        let mut last = String::new();
        loop {
            let now = match namespace.ready() {
                Ok(_) => "ready".into(),
                Err(error) => error.to_string(),
            };
            if now != last {
                let _ = writeln!(file, "{}", now.replace('\n', " "));
                last = now;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
}

/// A process that has the file open and only reads, until killed.
pub fn peek(options: &Options) -> ExitCode {
    crate::end_with_the_driver();
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let store = Store::start(options.config(), Vec::new());
        let reader = store.reader(ReadOnly {
            name: "w0",
            identity: "w0",
            versions: 1..=1,
        });
        let (head, body) = tables(0);
        let look = format!(
            "SELECT h.tx, h.rows, (SELECT count(*) FROM {body} b WHERE b.tx=h.tx) FROM {head} h"
        );
        while !options.directory.join("stop").exists() {
            match reader.query(sql!(look.clone())).await {
                Ok(rows) => {
                    for row in rows {
                        assert_eq!(row.integer(1), row.integer(2), "TORN for a reader");
                    }
                }
                Err(store::ReadError::Failed(error)) => {
                    eprintln!("READ FAILED {error}");
                }
                Err(_) => {}
            }
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        store.shutdown(SOON).await;
    });
    ExitCode::SUCCESS
}

/// The bare engine on a copy of what a dead writer left: open, read, write.
pub fn probe(options: &Options) -> ExitCode {
    let shared = options.files == store::Files::Shared;
    let work = || -> Result<(), String> {
        let database = engine_layer::open(&options.database(0), shared)?;
        let connection = database.connect().map_err(|error| error.to_string())?;
        for sql in [
            "SELECT count(*) FROM sqlite_schema",
            "CREATE TABLE probe(a)",
            "INSERT INTO probe VALUES (1)",
        ] {
            engine_layer::run(&connection, sql, &[])?;
        }
        let found = engine_layer::run(&connection, "PRAGMA integrity_check", &[])?;
        match found.first().map(Vec::as_slice) {
            Some([turso::core::Value::Text(text)]) if text.as_str() == "ok" => Ok(()),
            _ => Err(format!("integrity_check: {found:?}")),
        }
    };
    match work() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Copy the files as the dead writer left them and see what the engine says.
pub fn bare_engine_fails(options: &Options) -> Option<String> {
    let copy = options.directory.join("probe");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(copy.join("data")).expect("probe directory");
    for suffix in ["", "-wal", "-tshm"] {
        let mut name = options.database(0).file_name().expect("name").to_owned();
        name.push(suffix);
        let from = options.data().join(&name);
        if from.exists() {
            std::fs::copy(from, copy.join("data").join(name)).expect("copy");
        }
    }
    let output = Command::new(std::env::current_exe().expect("own path"))
        .arg("probe")
        .arg("--dir")
        .arg(&copy)
        .args(["--files", options.files_name()])
        .stdout(Stdio::null())
        .output()
        .expect("probe");
    let _ = std::fs::remove_dir_all(&copy);
    if output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stderr);
    Some(panics(&text).pop().unwrap_or_else(|| text.into_owned()))
}

/// The messages of the panics in a log, without their numbers.
pub fn panics(log: &str) -> Vec<String> {
    let mut lines = log.lines();
    let mut found = Vec::new();
    while let Some(line) = lines.next() {
        if line.contains("panicked at") {
            let place = line.rsplit('/').next().unwrap_or(line);
            let message = lines.next().unwrap_or_default();
            let message = message.split(": new_frame_id").next().unwrap_or(message);
            found.push(format!("{message} [{place}]"));
        }
    }
    found
}

fn noted(options: &Options) -> bool {
    let lock = options.data().join("she3list.write.lock");
    std::fs::read(lock).is_ok_and(|bytes| bytes.first() == Some(&1))
}

/// Turso's index of the log in shared memory: the number of its entries, and
/// the last frame that counts as committed. There is one entry for each frame,
/// so more entries than frames are what a writer left that died in between.
/// The places are those of the header in Turso 0.8.4.
fn index_of_the_log(options: &Options) -> Option<(u64, u64)> {
    use std::os::unix::fs::FileExt as _;
    let index = File::open(options.data().join("she3list.db-tshm")).ok()?;
    let mut bytes = [0; 24];
    index.read_exact_at(&mut bytes, 40).ok()?;
    let entries = u32::from_ne_bytes(bytes[..4].try_into().ok()?);
    let committed = u64::from_ne_bytes(bytes[16..].try_into().ok()?);
    Some((entries.into(), committed))
}

/// Wait for the moment in which a COMMIT is on disk and its frames are being
/// entered into the index, but do not count yet. It lasts less than a
/// millisecond, so chance hardly ever finds it.
fn await_entries(options: &Options, limit: Duration) {
    let started = Instant::now();
    while started.elapsed() < limit {
        if index_of_the_log(options).is_some_and(|(entries, committed)| entries > committed) {
            return;
        }
    }
}

/// The process that keeps every reader out. The kernel's list has a line
/// `1: FLOCK ADVISORY WRITE <process> <device>:<inode> 0 EOF` for it.
fn who_keeps_readers_out(options: &Options) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    let lock = std::fs::metadata(options.data().join("she3list.read.lock")).ok()?;
    let inode = format!(":{}", lock.ino());
    std::fs::read_to_string("/proc/locks")
        .ok()?
        .lines()
        .find_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let held = parts.get(1) == Some(&"FLOCK") && parts.get(3) == Some(&"WRITE");
            (held && parts.get(5)?.ends_with(&inode)).then(|| parts[4].parse().ok())?
        })
}

pub fn kill(child: &mut Child) {
    child.kill().expect("SIGKILL");
    child.wait().expect("reap");
}

/// Wait until `condition`, or until the process has ended by itself.
fn until(child: &mut Child, mut condition: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while !condition() {
        if matches!(child.try_wait(), Ok(Some(_))) || started.elapsed() > SOON {
            return false;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    true
}

#[derive(Debug, Default)]
#[allow(dead_code, reason = "printed")]
struct Counts {
    rounds: u32,
    kills: u32,
    /// The victim had the write turn: before, in or just after its COMMIT.
    in_a_turn: u32,
    /// It left entries in the shared index that do not count.
    left_entries: u32,
    kills_while_cleaning_up: u32,
    /// Started after a kill and killed before they had the file open, and how
    /// often that left an index that is not complete.
    kills_while_joining: u32,
    left_half_an_index: u32,
    /// How often what was left was tried on the bare engine, and failed there.
    bare_tried: u32,
    bare_failed: u32,
    restarts_failed: u32,
    /// From starting a new process to its first confirmed large write.
    slowest_return_ms: u128,
}

pub fn drive(options: &Options) -> ExitCode {
    let mut rng = Rng::new(options.seed);
    let survivors = match options.case.as_str() {
        "survivor" => 2,
        "joiner" | "cleanup" | "cold" => 0,
        other => {
            eprintln!("no such case: {other}");
            return ExitCode::from(2);
        }
    };
    let cleanup = options.case == "cleanup";
    let options = &Options {
        layer: crate::Layer::Store,
        files: store::Files::Shared,
        directory: options.directory.clone(),
        large_mib: options.large_mib.max(1),
        workers: 1 + survivors,
        case: options.case.clone(),
        sync: options.sync.clone(),
        ..*options
    };
    make_directory(options);
    let mut counts = Counts::default();
    let mut bare = BTreeMap::<String, u32>::new();
    let mut others: Vec<Child> = (1..=survivors)
        .map(|worker| options.spawn(worker, rng.next()))
        .collect();
    if matches!(options.case.as_str(), "joiner" | "cleanup") {
        others.push(options.spawn_as("peek", PEEK, rng.next()));
    }
    if cleanup {
        others.push(options.spawn_as("peek", PEEK_TOO, rng.next()));
    }
    let mut problems = Vec::new();
    // How long a transaction takes from its announcement, by kind.
    let mut takes = [Duration::from_millis(20); 2];
    let mut big = options.spawn(0, rng.next());
    let mut last = 0;
    let begun = Instant::now();
    for round in 0..options.rounds {
        if begun.elapsed() > Duration::from_secs(options.limit) {
            break;
        }
        counts.rounds += 1;
        let started = Instant::now();
        // The first round only measures.
        let whole = if round == 0 { 6 } else { rng.below(3) as i64 };
        let mut alive = true;
        for step in 0..=whole {
            let mut announced = 0;
            alive = until(&mut big, || {
                let claims = read(&options.directory, 0);
                announced = claims.unsure.last().copied().unwrap_or(0);
                announced > last
            });
            let since = Instant::now();
            last = last.max(announced);
            if !alive || step == whole {
                break;
            }
            alive = until(&mut big, || {
                let claims = read(&options.directory, 0);
                // After an unknown outcome it goes on with the next one.
                !claims.unsure.contains(&last) || claims.last > last
            });
            if !alive {
                break;
            }
            let take = &mut takes[(last % 2) as usize];
            *take = (*take + since.elapsed()) / 2;
            if step == 0 && round > 0 {
                let back = started.elapsed().as_millis();
                counts.slowest_return_ms = counts.slowest_return_ms.max(back);
            }
        }
        if !alive {
            counts.restarts_failed += 1;
            problems.push(format!("round {round}: the large writer ended or hung"));
            let _ = big.kill();
            let _ = big.wait();
            if counts.restarts_failed > 3 {
                break;
            }
            big = options.spawn(0, rng.next());
            continue;
        }
        let span = takes[(last % 2) as usize].as_micros() as u64 * 11 / 10;
        if rng.below(3) == 0 {
            std::thread::sleep(Duration::from_micros(rng.below(span)));
        } else {
            await_entries(options, Duration::from_micros(span * 3));
        }
        kill(&mut big);
        counts.kills += 1;
        counts.left_entries += u32::from(
            index_of_the_log(options).is_some_and(|(entries, committed)| entries > committed),
        );
        counts.in_a_turn += u32::from(noted(options));
        // Only while nobody is there who could change the files meanwhile, or whom
        // the copying would give the time to clean up.
        if options.case == "cold" {
            counts.bare_tried += 1;
            if let Some(error) = bare_engine_fails(options) {
                counts.bare_failed += 1;
                *bare.entry(error).or_default() += 1;
            }
        }
        if options.case == "joiner" {
            for _ in 0..rng.below(3) {
                let mut joiner = options.spawn(0, rng.next());
                let limit = Duration::from_millis(20 + rng.below(300));
                let since = Instant::now();
                let half = || {
                    index_of_the_log(options)
                        .is_some_and(|(entries, committed)| entries < committed)
                };
                while !half() && since.elapsed() < limit {}
                kill(&mut joiner);
                counts.kills_while_joining += 1;
                counts.left_half_an_index += u32::from(half());
            }
        }
        while cleanup && noted(options) && counts.kills_while_cleaning_up < 10_000 {
            let since = Instant::now();
            let cleaner = loop {
                let pid = who_keeps_readers_out(options);
                if pid.is_some() || !noted(options) || since.elapsed() > SOON {
                    break pid;
                }
                std::thread::sleep(Duration::from_micros(200));
            };
            // Only ever a process that was started here.
            let Some(index) = others.iter().position(|child| Some(child.id()) == cleaner) else {
                break;
            };
            std::thread::sleep(Duration::from_micros(rng.below(30_000)));
            let interrupted = noted(options) && who_keeps_readers_out(options) == cleaner;
            if !interrupted {
                break;
            }
            kill(&mut others[index]);
            counts.kills_while_cleaning_up += 1;
            others[index] = options.spawn_as("peek", [PEEK, PEEK_TOO][index], rng.next());
            // Now and then the next one is the large writer itself.
            if rng.below(3) == 0 {
                break;
            }
        }
        for (index, child) in others.iter_mut().enumerate() {
            if let Ok(Some(status)) = child.try_wait() {
                problems.push(format!("round {round}: survivor {index} ended: {status}"));
                *child = if survivors == 0 {
                    options.spawn_as("peek", [PEEK, PEEK_TOO][index], rng.next())
                } else {
                    options.spawn(index + 1, rng.next())
                };
            }
        }
        for name in ["last-recovery", "she3list.recover"] {
            if let Ok(text) = std::fs::read_to_string(options.data().join(name)) {
                problems.push(format!(
                    "round {round}: {name}: {}",
                    text.replace('\n', "; ")
                ));
            }
        }
        big = options.spawn(0, rng.next());
    }
    std::fs::write(options.directory.join("stop"), "").expect("stop file");
    for child in others.iter_mut().chain([&mut big]) {
        let deadline = Instant::now() + SOON;
        while !matches!(child.try_wait(), Ok(Some(_))) {
            if Instant::now() > deadline {
                problems.push("a worker hung".into());
                kill(child);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    println!(
        "case={} large_mib={} seed={} {counts:?}",
        options.case, options.large_mib, options.seed
    );
    for (error, count) in bare {
        println!("bare engine: {count} x {error}");
    }
    print_logs(&options.directory);
    problems.extend(judge::judge(options, None));
    crate::verdict(options, &problems)
}

/// What went wrong inside the processes, whether or not the store hid it.
pub fn print_logs(directory: &Path) {
    let mut seen = BTreeMap::<String, u32>::new();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let text = || std::fs::read_to_string(entry.path()).unwrap_or_default();
        if name.starts_with("stderr-") {
            for panic in panics(&text()) {
                *seen.entry(format!("panic in {name}: {panic}")).or_default() += 1;
            }
            for line in text().lines().filter(|line| line.contains("READ FAILED")) {
                *seen.entry(format!("{name}: {line}")).or_default() += 1;
            }
        }
        if name.starts_with("events-") {
            for line in text().lines().filter(|line| *line != "ready") {
                *seen.entry(format!("{name}: {line}")).or_default() += 1;
            }
        }
    }
    for (line, count) in seen {
        println!("seen {count} x {line}");
    }
}
