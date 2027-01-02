//! `store-stress run` starts worker processes on one database file, kills,
//! stops or betrays them, and then judges the file against their ledgers.
mod aim;
mod alone;
mod engine_layer;
mod judge;
mod large;
mod ledger;
mod measure;
mod store_layer;

use engine_layer::Settings;
use ledger::{Ledger, Rng, now_ms};
use rustix::process::{Pid, Signal, kill_process};
use std::{
    path::PathBuf,
    process::{Child, Command, ExitCode, Stdio},
    time::{Duration, Instant},
};
use store::{Copies, Files, Request, Store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    /// The bare engine.
    Engine,
    /// The `store` crate.
    Store,
}

struct Options {
    directory: PathBuf,
    layer: Layer,
    seconds: u64,
    workers: usize,
    /// 0: never.
    kill_every_ms: u64,
    /// SIGSTOP a random worker this often, for `stall_ms`. 0: never.
    stall_every_ms: u64,
    stall_ms: u64,
    /// Overwrite part of the live database after so many seconds. 0: never.
    damage_at: u64,
    seed: u64,
    rows: i64,
    keep: i64,
    worker: usize,
    sync: String,
    guard: bool,
    /// Size of the large transactions of worker 0 in MiB. 0: there are none.
    large_mib: usize,
    rounds: usize,
    /// No new round after so many seconds.
    limit: u64,
    case: String,
    files: Files,
    cache_mib: usize,
    /// How a killed worker is started again.
    restarts: Restarts,
    /// Every second kill comes while the store empties the log or begins it again.
    aimed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Restarts {
    /// Once the old process is gone.
    Plain,
    /// Also while it is dying, before it is killed, and as two copies at once.
    Mixed,
}

const USAGE: &str = "usage: store-stress run [--layer store|engine] [--seconds N] [--workers N] \
[--kill-every-ms N] [--stall-every-ms N] [--stall-ms N] [--damage-at SECONDS] [--seed N] \
[--rows N] [--keep N] [--sync FULL|NORMAL|OFF] [--guard 1] [--files per-namespace|shared] [--restarts plain|mixed] \
[--aim log] [--dir PATH]
       store-stress large [--case survivor|joiner|cold|cleanup] [--large-mib N] [--rounds N] \
[--limit SECONDS] [--seed N] [--cache-mib N] [--dir PATH], on one file for all
       store-stress alone [--case cold|overlap|twins|snapshot|restore|survivor], a file for each \
namespace; the rest as for large
       store-stress measure --case writes|starts|idle [--rounds N] [--limit SECONDS] [--dir PATH]";

impl Options {
    fn parse(arguments: &[String]) -> Self {
        let given = |name: &str| {
            let index = arguments.iter().position(|argument| argument == name)?;
            arguments.get(index + 1)
        };
        let value = |name: &str, default: u64| {
            given(name)
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let unique = format!("store-stress-{}", std::process::id());
        let layer = match given("--layer").map(String::as_str) {
            Some("engine") => Layer::Engine,
            _ => Layer::Store,
        };
        Self {
            directory: given("--dir")
                .map_or_else(|| std::env::temp_dir().join(unique), PathBuf::from),
            layer,
            seconds: value("--seconds", 20),
            workers: value("--workers", 8) as usize,
            kill_every_ms: value("--kill-every-ms", 300),
            stall_every_ms: value("--stall-every-ms", 0),
            stall_ms: value("--stall-ms", 1000),
            damage_at: value("--damage-at", 0),
            seed: value("--seed", 1),
            rows: value("--rows", 6) as i64,
            keep: value("--keep", 2000) as i64,
            worker: value("--worker", 0) as usize,
            sync: given("--sync").map_or("FULL", String::as_str).to_owned(),
            guard: value("--guard", 0) > 0,
            large_mib: value("--large-mib", 0) as usize,
            rounds: value("--rounds", 20) as usize,
            limit: value("--limit", 150),
            case: given("--case").map_or("cold", String::as_str).to_owned(),
            // The bare engine is tried on one file only.
            files: match given("--files").map(String::as_str) {
                Some("shared") => Files::Shared,
                _ if layer == Layer::Engine => Files::Shared,
                _ => Files::PerNamespace,
            },
            cache_mib: value("--cache-mib", 0) as usize,
            restarts: match given("--restarts").map(String::as_str) {
                Some("mixed") => Restarts::Mixed,
                _ => Restarts::Plain,
            },
            aimed: given("--aim").is_some_and(|aim| aim == "log"),
        }
    }

    /// How many transactions a worker keeps, and in which it deletes the rest.
    fn keeps(&self, worker: usize) -> (i64, i64) {
        if self.large_mib > 0 && worker == 0 {
            (large::KEEP, large::KEEP)
        } else {
            (self.keep, 16)
        }
    }

    fn config(&self) -> store::StoreConfig {
        let mut config = store_layer::config(&self.data(), self.files);
        if self.large_mib > 0 {
            config = large::config(config, self.large_mib);
        }
        if matches!(self.case.as_str(), "snapshot" | "restore") {
            config.snapshot_interval = Some(Duration::from_millis(500));
        }
        config
    }

    /// Where the database is. The ledgers are kept beside, not inside it.
    fn data(&self) -> PathBuf {
        self.directory.join("data")
    }
    fn files_name(&self) -> &'static str {
        match self.files {
            Files::Shared => "shared",
            Files::PerNamespace => "per-namespace",
        }
    }
    /// The file with this worker's namespace.
    fn database(&self, worker: usize) -> PathBuf {
        self.data().join(match self.files {
            Files::Shared => "she3list.db".into(),
            Files::PerNamespace => format!("she3list.w{worker}.db"),
        })
    }
    fn last_recovery(&self) -> PathBuf {
        self.data().join(match self.files {
            Files::Shared => "last-recovery",
            Files::PerNamespace => "she3list.w0.last-recovery",
        })
    }

    fn spawn(&self, worker: usize, seed: u64) -> Child {
        self.spawn_as("worker", worker, seed)
    }

    fn spawn_as(&self, role: &str, worker: usize, seed: u64) -> Child {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.directory.join(format!("stderr-{worker}")))
            .expect("worker log");
        let layer = match self.layer {
            Layer::Engine => "engine",
            Layer::Store => "store",
        };
        let mut command = Command::new(std::env::current_exe().expect("own path"));
        command.arg(role).arg("--dir").arg(&self.directory);
        for (name, value) in [
            ("--layer", layer.to_owned()),
            ("--worker", worker.to_string()),
            ("--workers", self.workers.to_string()),
            ("--rows", self.rows.to_string()),
            ("--keep", self.keep.to_string()),
            ("--damage-at", self.damage_at.to_string()),
            ("--seed", seed.to_string()),
            ("--sync", self.sync.clone()),
            ("--guard", u8::from(self.guard).to_string()),
            ("--large-mib", self.large_mib.to_string()),
            ("--cache-mib", self.cache_mib.to_string()),
            ("--case", self.case.clone()),
            ("--files", self.files_name().to_owned()),
        ] {
            command.args([name, &value]);
        }
        command
            .stderr(Stdio::from(log))
            .spawn()
            .expect("spawn worker")
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let options = Options::parse(&arguments);
    match arguments.first().map(String::as_str) {
        Some("run") => drive(&options),
        Some("worker") => worker(&options),
        Some("large") => large::drive(&options),
        Some("alone") => alone::drive(&options),
        Some("measure") => measure::drive(&options),
        Some("peek") => large::peek(&options),
        Some("probe") => large::probe(&options),
        Some("hold") => hold(&options),
        Some("idle") => idle(&options),
        Some("commit") => commit(&options),
        Some("choose") => choose(&options),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// End with the process that started this one, however that one ends.
fn end_with_the_driver() {
    let _ = rustix::process::set_parent_process_death_signal(Some(Signal::KILL));
}

fn worker(options: &Options) -> ExitCode {
    end_with_the_driver();
    let mut ledger =
        Ledger::open(&options.directory, options.worker, options.keep).expect("ledger");
    let settings = Settings {
        worker: options.worker,
        workers: options.workers,
        seed: options.seed,
        rows: options.rows,
        sync: options.sync.clone(),
        guard: options.guard,
    };
    let work = || match options.layer {
        Layer::Engine => engine_layer::work(&options.database(0), &mut ledger, &settings),
        Layer::Store if options.large_mib > 0 && options.worker == 0 => {
            large::work(options, &mut ledger)
        }
        Layer::Store => store_layer::work(
            options.config(),
            &mut ledger,
            &settings,
            options.damage_at > 0,
        ),
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    match result.unwrap_or_else(|_| Err("panic".into())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            ledger.error(&error);
            ExitCode::FAILURE
        }
    }
}

/// Take the write lock and sit on it until killed. For the tests.
fn hold(options: &Options) -> ExitCode {
    store_layer::hold(&options.data(), options.files);
    ExitCode::SUCCESS
}

/// Commit one transaction, numbered by the seed. For the tests.
fn commit(options: &Options) -> ExitCode {
    store_layer::commit(&options.data(), options.files, options.seed as i64);
    ExitCode::SUCCESS
}

/// Answer for a database that cannot be opened. For the tests.
fn choose(options: &Options) -> ExitCode {
    let (request, copies) = match options.case.as_str() {
        "empty" => (Request::StartEmpty, Copies::Snapshots),
        "delete" => (Request::DeleteAndStartEmpty, Copies::AskEachTime),
        // Here nobody is asked.
        "never" => (Request::TryAgain, Copies::Never),
        _ => (Request::RestoreSnapshot, Copies::Snapshots),
    };
    store_layer::choose(&options.data(), options.files, request, copies);
    ExitCode::SUCCESS
}

/// Have the store open without using it, until killed. For the tests.
fn idle(options: &Options) -> ExitCode {
    let store = Store::start(options.config(), Vec::new());
    while !store.health().open {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("ready");
    std::thread::sleep(Duration::from_secs(600));
    ExitCode::SUCCESS
}

fn signal(child: &Child, signal: Signal) {
    if let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
        let _ = kill_process(pid, signal);
    }
}

/// Overwrite a tenth of the live database, in its middle. It may not be there for a moment,
/// while it is being replaced because of the last damage.
///
/// `only`: the file that was damaged before. If another one has its name, that is the restored
/// one, which the store has not reported yet, and it stays as it is. Returns which file was
/// damaged.
fn damage(options: &Options, only: Option<u64>) -> Option<u64> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .open(options.database(0));
    let file = match opened {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        opened => opened.expect("open for damage"),
    };
    let found = file.metadata().expect("metadata");
    if only.is_some_and(|only| only != found.ino()) {
        return None;
    }
    let pages = found.len() / 4096;
    let garbage = vec![0xa5; (pages as usize / 10 + 1) * 4096];
    file.write_all_at(&garbage, pages * 45 / 100 * 4096)
        .expect("damage");
    println!("damaged {} of {pages} pages", garbage.len() / 4096);
    Some(found.ino())
}

/// When the newest snapshot of the file that is to be damaged was taken, made while that was in
/// use. Before the first one nothing can be restored, and if its first opening was killed, the
/// store does not even know which engine wrote the file. It asks then, and the workers do not
/// answer.
fn can_be_restored(options: &Options) -> Option<i64> {
    let begin = match options.files {
        Files::Shared => "she3list-",
        Files::PerNamespace => "she3list.w0-",
    };
    let found = std::fs::read_dir(options.data().join("snapshots"));
    let names = found
        .into_iter()
        .flatten()
        .flatten()
        .map(|it| it.file_name());
    // One that is not finished, or was made before a change of the engine, has more in its name
    // than the time.
    names
        .filter_map(|name| {
            let time = name.to_str()?.strip_prefix(begin)?.strip_suffix(".db")?;
            time.parse().ok()
        })
        .max()
}

/// Replace a worker, in one of the ways a service manager or a user does it.
fn restart(options: &Options, style: u64, worker: usize, old: &mut Child, rng: &mut Rng) {
    let mut pause = |limit| std::thread::sleep(Duration::from_micros(rng.below(limit)));
    let mut seeds = Rng::new(now_ms() as u64);
    let mut next = || options.spawn(worker, seeds.next());
    let new = match style {
        // The next one starts while the old one is still dying.
        1 => {
            old.kill().expect("SIGKILL");
            next()
        }
        // The next one waits already when the old one is killed.
        2 => {
            let new = next();
            pause(60_000);
            old.kill().expect("SIGKILL");
            new
        }
        // Two copies at once, of which one is killed.
        3 => {
            old.kill().expect("SIGKILL");
            let (mut one, two) = (next(), next());
            pause(400_000);
            large::kill(&mut one);
            two
        }
        // It is asked to end, and the next one does not wait for that.
        4 => {
            let request = options.directory.join(format!("stop-{}", old.id()));
            std::fs::write(&request, "").expect("stop file");
            let new = next();
            let since = Instant::now();
            while !matches!(old.try_wait(), Ok(Some(_))) && since.elapsed().as_secs() < 30 {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(
                matches!(old.try_wait(), Ok(Some(_))),
                "a worker did not end"
            );
            let _ = std::fs::remove_file(request);
            new
        }
        _ => {
            large::kill(old);
            next()
        }
    };
    let _ = old.kill();
    old.wait().expect("reap");
    *old = new;
}

fn make_directory(options: &Options) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(options.data()).expect("directory");
    let private = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(options.data(), private).expect("permissions");
}

fn drive(options: &Options) -> ExitCode {
    make_directory(options);
    let mut rng = Rng::new(options.seed);
    let mut children: Vec<Child> = (0..options.workers)
        .map(|worker| options.spawn(worker, rng.next()))
        .collect();
    let start = Instant::now();
    let (mut kills, mut stalls, mut failures) = (0_u32, 0_u32, 0_u32);
    let mut wal_peak = 0;
    let mut styles = [0_u32; 5];
    let mut left = std::collections::BTreeMap::<String, u32>::new();
    let wal = options.database(0).with_extension("db-wal");
    // The first damage, to which file the last was done, and when.
    let mut damaged: Option<(judge::Damaged, u64, Instant)> = None;
    let mut asked = false;
    let mut extra = None;
    let mut stalled: Option<(usize, Instant)> = None;
    let after = |every: u64, rng: &mut Rng| match every {
        0 => Duration::MAX,
        every => start.elapsed() + Duration::from_millis(1 + rng.below(every * 2)),
    };
    let mut next_kill = after(options.kill_every_ms, &mut rng);
    let mut next_stall = after(options.stall_every_ms, &mut rng);
    // On a busy computer the snapshot may be late, and then so are the damage and the recovery.
    // They get as long as they need, and nobody is killed or stopped in that time.
    let time = Duration::from_secs(options.seconds);
    let too_late = time + Duration::from_secs(60);
    loop {
        let repaired = options.damage_at == 0 || options.last_recovery().exists();
        if start.elapsed() >= if repaired { time } else { too_late } {
            break;
        }
        let over = start.elapsed() >= time;
        if over {
            extra = Some(start.elapsed().saturating_sub(time));
        }
        std::thread::sleep(Duration::from_millis(5));
        wal_peak = wal_peak.max(std::fs::metadata(&wal).map_or(0, |meta| meta.len()));
        for (worker, child) in children.iter_mut().enumerate() {
            if let Ok(Some(status)) = child.try_wait() {
                failures += u32::from(!status.success());
                *child = options.spawn(worker, rng.next());
            }
        }
        if !over && start.elapsed() >= next_kill {
            let victim = rng.below(options.workers as u64) as usize;
            kills += 1;
            let style = match options.restarts {
                Restarts::Plain => 0,
                Restarts::Mixed => rng.below(5),
            };
            if options.aimed && kills % 2 == 0 {
                let database = options.database(victim);
                aim::stop_at_a_moment(&children[victim], &database, &mut rng);
                large::kill(&mut children[victim]);
                *left.entry(aim::left(&database)).or_default() += 1;
                children[victim] = options.spawn(victim, rng.next());
            } else {
                styles[style as usize] += 1;
                restart(options, style, victim, &mut children[victim], &mut rng);
            }
            next_kill = after(options.kill_every_ms, &mut rng);
        }
        if !over && stalled.is_none() && start.elapsed() >= next_stall {
            let victim = rng.below(options.workers as u64) as usize;
            signal(&children[victim], Signal::STOP);
            stalls += 1;
            stalled = Some((victim, Instant::now()));
        }
        if let Some((victim, since)) = stalled
            && since.elapsed() >= Duration::from_millis(options.stall_ms)
        {
            signal(&children[victim], Signal::CONT);
            stalled = None;
            next_stall = after(options.stall_every_ms, &mut rng);
        }
        // The engine may still replace a damaged page, unread, by a newer copy
        // from its log. So damage it again until a recovery has happened.
        if options.damage_at > 0
            && start.elapsed() >= Duration::from_secs(options.damage_at)
            && !options.last_recovery().exists()
            && let Some(snapshot_ms) =
                damaged.map_or_else(|| can_be_restored(options), |(first, ..)| first.snapshot_ms)
        {
            match damaged {
                Some((.., last)) if last.elapsed() < Duration::from_secs(1) => {}
                // Whoever reads a bad page raises the alarm. If nobody has
                // after a second, do what a user would do.
                Some((.., last)) if !asked && last.elapsed() < Duration::from_secs(3) => {
                    asked = true;
                    println!("nobody met the damage; a check is requested");
                    let namespaces = match options.files {
                        Files::Shared => Vec::new(),
                        // Kept out by the owner, but it can ask.
                        Files::PerNamespace => vec![store_layer::registration(0)],
                    };
                    store_layer::with_store(options.config(), namespaces, |store| {
                        store
                            .request_check("asked for by the stress test")
                            .expect("request");
                    });
                }
                Some((.., last)) if last.elapsed() < Duration::from_secs(3) => {}
                _ => {
                    let before = damaged.map(|(_, file, _)| file);
                    if let Some(file) = damage(options, before) {
                        asked = false;
                        let now = || judge::Damaged {
                            at_ms: now_ms(),
                            snapshot_ms: Some(snapshot_ms),
                        };
                        let first = damaged.map_or_else(now, |(first, ..)| first);
                        damaged = Some((first, file, Instant::now()));
                    }
                }
            }
        }
    }
    for child in &children {
        signal(child, Signal::CONT);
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
    println!(
        "workers={} seconds={} kills={kills} stalls={stalls} restarts={styles:?} worker_failures={failures} hung={hung} wal_peak_bytes={wal_peak} seed={}",
        options.workers, options.seconds, options.seed
    );
    if options.aimed {
        println!("aimed kills, by the note and the log that they left: {left:?}");
    }
    if let Some(extra) = extra {
        println!(
            "the run went on for {} ms after its time, without kills, because the damage was not repaired",
            extra.as_millis()
        );
    }
    let mut problems = judge::judge(options, damaged.map(|(first, ..)| first));
    if options.damage_at > 0 && damaged.is_none() {
        problems.push("nothing was damaged: there was no snapshot in time".into());
    }
    if hung > 0 {
        problems.push(format!("{hung} workers hung"));
    }
    verdict(options, &problems)
}

fn verdict(options: &Options, problems: &[String]) -> ExitCode {
    for problem in problems.iter().take(40) {
        println!("PROBLEM {problem}");
    }
    println!("directory={}", options.directory.display());
    if problems.is_empty() {
        println!("RESULT sound");
        ExitCode::SUCCESS
    } else {
        println!("RESULT {} problems", problems.len());
        ExitCode::FAILURE
    }
}
