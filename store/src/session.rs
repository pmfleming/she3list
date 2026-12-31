//! Opening the database together with other processes, and recovering it alone.
//!
//! `store_logic::recovery` decides; this module looks and acts. Its test
//! explores every interleaving of three processes that follow these steps.
use crate::{
    config::StoreConfig,
    container,
    engine::{self, Connection, Database, Mode},
    error::EngineError,
    faults::{Fault, Faults},
    files::{self, Create, Layout, Lock, SIDE_FILES, beside},
    live::{CONNECTIONS, locked},
    snapshots,
};
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use store_logic::{
    lifecycle::Waiting,
    recovery::{Action, Check, EngineRule, MainFile, Session, engine_rule, open_action},
    snapshot::{Choice, Snapshot, Verdict, choose},
};

/// What a recovery did and what it could not bring back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub at_ms: i64,
    pub reason: String,
    /// The rejected files, unchanged, under their new names.
    pub moved_aside: Vec<PathBuf>,
    /// When the restored snapshot was taken. `None`: nothing could be restored
    /// and the database started empty.
    pub restored_from_ms: Option<i64>,
    /// When the rejected database was last written, if it was there at all.
    /// Everything written after `restored_from_ms` and up to this time is lost.
    pub last_write_ms: Option<i64>,
    /// Snapshots that failed their check and were moved aside as well.
    pub bad_snapshots: Vec<PathBuf>,
}

impl RecoveryRecord {
    fn write(&self, layout: &Layout) -> io::Result<()> {
        let mut lines = vec![
            ("at_ms", self.at_ms.to_string()),
            ("reason", self.reason.clone()),
        ];
        lines.extend(
            self.restored_from_ms
                .map(|ms| ("restored_from_ms", ms.to_string())),
        );
        lines.extend(
            self.last_write_ms
                .map(|ms| ("last_write_ms", ms.to_string())),
        );
        for path in &self.moved_aside {
            lines.push(("moved_aside", path.display().to_string()));
        }
        for path in &self.bad_snapshots {
            lines.push(("bad_snapshot", path.display().to_string()));
        }
        files::write_record(&layout.last_recovery(), &lines)
    }

    /// The latest recovery, whichever process did it.
    pub(crate) fn read(layout: &Layout) -> Option<Self> {
        let mut record = Self::default();
        for (name, value) in files::read_record(&layout.last_recovery()) {
            match name.as_str() {
                "at_ms" => record.at_ms = value.parse().ok()?,
                "reason" => record.reason = value,
                "restored_from_ms" => record.restored_from_ms = value.parse().ok(),
                "last_write_ms" => record.last_write_ms = value.parse().ok(),
                "moved_aside" => record.moved_aside.push(value.into()),
                "bad_snapshot" => record.bad_snapshots.push(value.into()),
                _ => {}
            }
        }
        (record.at_ms > 0).then_some(record)
    }
}

pub(crate) struct Opened {
    /// All that this process will ever have. On 0.8.4 the process that opened
    /// the file first replaces the shared index of the log, whenever it makes
    /// another connection, by what it knows itself. What other processes have
    /// committed is missing there, and the next checkpoint throws it away. It
    /// also frees the reader slots of its own running transactions.
    pub(crate) connections: Vec<Connection>,
    // Kept for as long as the connections.
    _database: Database,
    /// Which file this is, to notice when the name points to another one.
    pub(crate) file: (u64, u64),
    // Dropped after the database.
    _session: Lock,
    _only: Only,
}

/// The directories this process has open, or has closed without the engine
/// letting go. A second store on the same one, or the engine's old view of it,
/// would make connections when the process has some already.
static IN_USE: Mutex<BTreeMap<PathBuf, Holder>> = Mutex::new(BTreeMap::new());

enum Holder {
    Store,
    Engine(engine::Trace),
}

struct Only {
    directory: Option<PathBuf>,
    database: Option<engine::Trace>,
}

impl Only {
    fn one(config: &StoreConfig, layout: &Layout) -> Result<Self, NotOpened> {
        let mut only = Self {
            directory: None,
            database: None,
        };
        if config.several_in_one_process {
            return Ok(only);
        }
        let directory = fs::canonicalize(&layout.directory)?;
        let mut in_use = locked(&IN_USE);
        let refusal = match in_use.get(&directory) {
            Some(Holder::Store) => "this process has the database open already, in another store",
            Some(Holder::Engine(trace)) if trace.is_alive() => {
                "the engine did not let go of the closed database; restart this process"
            }
            Some(Holder::Engine(_)) | None => {
                in_use.insert(directory.clone(), Holder::Store);
                only.directory = Some(directory);
                return Ok(only);
            }
        };
        Err(NotOpened::new(Waiting::Unavailable, refusal))
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        if let Some(directory) = self.directory.take() {
            let mut in_use = locked(&IN_USE);
            match self.database.take().filter(engine::Trace::is_alive) {
                Some(trace) => in_use.insert(directory, Holder::Engine(trace)),
                None => in_use.remove(&directory),
            };
        }
    }
}

impl Opened {
    /// The database was deleted or replaced under this process.
    pub(crate) fn replaced(&self, layout: &Layout) -> bool {
        identity(&layout.main()).ok() != Some(self.file)
    }
}

pub(crate) fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let meta = fs::symlink_metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

pub(crate) struct NotOpened {
    pub(crate) waiting: Waiting,
    pub(crate) detail: String,
    /// This process has asked everybody to close the file for a check.
    pub(crate) alarmed: bool,
}

impl NotOpened {
    pub(crate) fn new(waiting: Waiting, detail: impl Into<String>) -> Self {
        Self {
            waiting,
            detail: detail.into(),
            alarmed: false,
        }
    }
}

impl<E: Into<EngineError>> From<E> for NotOpened {
    fn from(error: E) -> Self {
        Self::new(Waiting::Unavailable, error.into().to_string())
    }
}

/// How often a file is looked at before it is judged.
const LOOKS: u32 = 3;

/// Look at a file until the answer is certain, each time with new handles.
///
/// One success is enough. Damage has to be found twice: an error that goes away
/// by itself must not cost a good database. A panic proves nothing, so if the
/// engine keeps panicking the answer is that panic, and nobody replaces the
/// file because of it.
fn insist<T>(mut look: impl FnMut() -> Result<T, EngineError>) -> Result<T, EngineError> {
    let mut finds = 0;
    let mut panic = String::new();
    for number in 1..=LOOKS {
        match look() {
            Err(EngineError::Unreadable(message)) => {
                tracing::warn!(number, message, "damage found");
                finds += 1;
                if finds == 2 {
                    return Err(EngineError::Unreadable(message));
                }
            }
            Err(EngineError::Panicked(message)) => {
                tracing::warn!(number, message, "the engine panicked");
                panic = message;
            }
            certain => return certain,
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(EngineError::Panicked(panic))
}

/// Ask every process to close the database so that it can be checked.
pub(crate) fn raise_marker(layout: &Layout, reason: &str) -> io::Result<()> {
    if files::present(&layout.marker())? {
        return Ok(());
    }
    files::write_record(
        &layout.marker(),
        &[
            ("reason", reason.to_owned()),
            ("process", std::process::id().to_string()),
            ("at_ms", files::now_ms().to_string()),
        ],
    )
}

pub(crate) fn marked(layout: &Layout) -> bool {
    files::present(&layout.marker()).unwrap_or(false)
}

/// Why a process does not join the others yet.
///
/// The engine finds the commit of a writer that died before it had entered it
/// into the shared index, empties that index, and builds it again for everybody
/// (0.8.4). Whoever reads meanwhile misses pages that are only in the log. And
/// if this process died before the index was complete, the next checkpoint
/// would copy what is in the index and throw the rest of the log away:
/// committed transactions would be gone, and no check would notice.
///
/// So a process that has the file open cleans up first (`turns::relieve`).
/// After that there is nothing to rebuild, but readers are kept away all the
/// same.
const UNFINISHED: &str = "a writer was killed; waiting until a process that has the database \
                          open has cleaned up after it";
const READING: &str = "waiting until nobody reads the database";

fn look(main: &Path) -> io::Result<MainFile> {
    if files::present(main)? {
        let log = beside(main, "-wal");
        let empty = private_length(main)? == 0;
        let log_empty = !files::present(&log)? || private_length(&log)? == 0;
        return Ok(if empty && log_empty {
            MainFile::Remains
        } else {
            MainFile::Present
        });
    }
    for suffix in SIDE_FILES {
        if files::present(&beside(main, suffix))? {
            return Ok(MainFile::Remains);
        }
    }
    Ok(MainFile::Absent)
}

fn private_length(path: &Path) -> io::Result<u64> {
    Ok(files::private_file(path, Create::Never)?.metadata()?.len())
}

pub(crate) fn open(
    config: &StoreConfig,
    layout: &Layout,
    stopping: impl Fn() -> bool,
) -> Result<Opened, NotOpened> {
    config.faults.fail(Fault::Open)?;
    files::private_directory(&layout.directory)?;
    let mut only = Only::one(config, layout)?;
    let version = engine::version()?;
    let busy = || {
        let detail = "another process has been opening or recovering the database for too long";
        NotOpened::new(Waiting::Unavailable, detail)
    };
    let _gate =
        Lock::exclusive_within(&layout.gate(), config.open_wait, &stopping)?.ok_or_else(busy)?;
    // All of this happens under the gate, so the two attempts cannot race.
    let turn =
        Lock::exclusive_within(&layout.turn(), config.open_wait, &stopping)?.ok_or_else(busy)?;
    let mut exclusive = Lock::exclusive(&layout.session())?;
    let session = if exclusive.is_some() {
        Session::Exclusive
    } else {
        Session::Shared
    };
    let main = layout.main();
    meet_engine(layout, session, version)?;
    let (mut check, mut why) = (Check::NotDone, String::new());
    // One round to check, one to recover, one to check the result, one to open.
    for _ in 0..6 {
        let marker = marked(layout);
        let file = look(&main)?;
        match open_action(session, marker, file, check) {
            Action::CheckFile => {
                let started = Instant::now();
                match insist(|| check_main(&main, &config.faults)) {
                    Ok(()) => check = Check::Sound,
                    Err(EngineError::Unreadable(message)) => {
                        (check, why) = (Check::Unreadable, message);
                    }
                    Err(EngineError::Other(message)) if message == container::NEWER => {
                        check = Check::Newer;
                    }
                    // Not the file's fault, or not provably so: touch nothing.
                    Err(error) => return Err(error.into()),
                }
                tracing::info!(?check, took = ?started.elapsed(), "database checked");
            }
            Action::Open { clear_marker } => {
                let alone = session == Session::Exclusive;
                if !alone && turn.noted()? {
                    return Err(NotOpened::new(Waiting::Opening, UNFINISHED));
                }
                // Writers wait for the turn meanwhile, so not for too long.
                let _nobody_reads =
                    Lock::exclusive_within(&layout.readers(), config.busy_wait / 2, &stopping)?
                        .ok_or_else(|| NotOpened::new(Waiting::Opening, READING))?;
                let mut attempt = || {
                    engine::contained(|| config.faults.fail(Fault::OpenPanics))?;
                    let database = open_main(&main)?;
                    only.database = Some(database.trace());
                    if alone {
                        settle_in(layout, &database, version)?;
                        // The log is empty, whatever the last writer left.
                        turn.note(false)?;
                    }
                    let connections = (0..CONNECTIONS)
                        .map(|_| database.connect())
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((database, connections))
                };
                match insist(&mut attempt) {
                    Ok((database, connections)) => {
                        if clear_marker {
                            fs::remove_file(layout.marker())?;
                        }
                        let held = match exclusive.take() {
                            Some(lock) => lock.into_shared()?,
                            None => Lock::shared(&layout.session())?,
                        };
                        return Ok(Opened {
                            connections,
                            _database: database,
                            file: identity(&main)?,
                            _session: held.ok_or_else(busy)?,
                            _only: only,
                        });
                    }
                    Err(error) => match (session, error.alarm()) {
                        // The check has just found the file sound, so this
                        // alone cannot condemn it. Check again.
                        (Session::Exclusive, Some(reason)) => {
                            (check, why) = (Check::NotDone, reason);
                        }
                        (Session::Shared, Some(reason)) => {
                            raise_marker(layout, &reason)?;
                            return Err(NotOpened {
                                alarmed: true,
                                ..stand_back(&reason)
                            });
                        }
                        (_, None) => return Err(error.into()),
                    },
                }
            }
            Action::RestoreOrCreate | Action::MoveAsideAndRestore => {
                if why.is_empty() {
                    why = match file {
                        MainFile::Absent => "the database is missing".into(),
                        _ => "the database is empty or only its side files are left".into(),
                    };
                }
                recover(layout, &why)?;
                check = Check::NotDone;
            }
            Action::StandBack => {
                let reason = "recovery waits until every process has closed the database";
                raise_marker(layout, "the database is missing")?;
                return Err(stand_back(reason));
            }
            Action::LeaveAlone => {
                return Err(NotOpened::new(Waiting::Unavailable, container::NEWER));
            }
        }
    }
    Err(NotOpened::new(
        Waiting::Unavailable,
        format!("several attempts did not lead to a usable database: {why}"),
    ))
}

/// Keep engine versions apart. Everyone who shares the file runs the same one,
/// and a file another version wrote is copied, and the copy verified, before
/// this one touches it.
fn meet_engine(layout: &Layout, session: Session, version: &str) -> Result<(), NotOpened> {
    let recorded = files::read_record(&layout.engine())
        .into_iter()
        .find(|(name, _)| name == "version")
        .map_or_else(|| "of unknown version".into(), |(_, value)| value);
    let refuse = |detail: String| NotOpened::new(Waiting::OtherEngine, detail);
    match engine_rule(session, look(&layout.main())?, recorded == version) {
        EngineRule::Go => Ok(()),
        EngineRule::Refuse => Err(refuse(format!(
            "the processes that have the database open use Turso {recorded} and this one uses \
             Turso {version}; restart them with the same version"
        ))),
        EngineRule::SnapshotFirst => match snapshots::before_upgrade(layout, version) {
            Ok(path) => {
                tracing::info!(from = recorded, to = version, copy = %path.display(), "new engine");
                Ok(())
            }
            // Asked to recover, so this version may judge the file after all.
            Err(EngineError::Unreadable(_)) if marked(layout) => Ok(()),
            // Damage, or a version that cannot read what the other wrote?
            // Nobody knows, so nothing is moved or replaced.
            Err(EngineError::Unreadable(message)) => Err(refuse(format!(
                "Turso {version} cannot read the database that Turso {recorded} wrote \
                 ({message}); go back to that version, or ask for a recovery"
            ))),
            Err(EngineError::Other(message)) if message == container::NEWER => Ok(()),
            Err(error) => Err(NotOpened::new(
                Waiting::Unavailable,
                format!("no snapshot before the change to Turso {version}: {error}"),
            )),
        },
    }
}

/// What the first process to have the file does for those that follow, while
/// it is still alone: empty the log and say which engine is in use.
fn settle_in(layout: &Layout, database: &Database, version: &str) -> Result<(), EngineError> {
    let connection = database.connect()?;
    engine::run(&connection, "PRAGMA synchronous=FULL", &[], None)?;
    container::note_engine(&connection, version)?;
    engine::empty_log(&connection)?;
    files::write_record(&layout.engine(), &[("version", version.to_owned())])?;
    Ok(())
}

fn stand_back(detail: &str) -> NotOpened {
    NotOpened::new(Waiting::Recovery, detail)
}

fn open_main(main: &Path) -> Result<Database, EngineError> {
    files::protect(main)?;
    let database = Database::open(main, Mode::Shared)?;
    container::identify(&database.connect()?)?;
    files::protect(main)?;
    Ok(database)
}

/// The whole check, by a process that is alone with the file.
fn check_main(main: &Path, faults: &Faults) -> Result<(), EngineError> {
    engine::contained(|| faults.fail(Fault::CheckPanics))?;
    faults.fail(Fault::CheckErrs)?;
    // Turso believes what its shared index says about the log even when nobody
    // is left who kept it up to date (tursodatabase/turso#12615). Without the
    // index it reads the log itself and verifies every frame.
    match fs::remove_file(beside(main, "-tshm")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let database = open_main(main)?;
    engine::integrity(&database.connect()?, None)
}

/// Move what is left aside and put the newest sound snapshot in its place, or
/// an empty database if there is none. Runs only under the exclusive session
/// lock, with every handle of this process closed.
fn recover(layout: &Layout, reason: &str) -> Result<(), EngineError> {
    let main = layout.main();
    let last_write_ms = [main.clone(), beside(&main, "-wal")]
        .iter()
        .filter_map(|path| files::modified_ms(path))
        .max();
    let moved_aside = files::move_aside(&main)?;
    let found = snapshots::list(layout)?;
    let mut candidates: Vec<Snapshot> = found
        .iter()
        .map(|snapshot| Snapshot {
            taken_ms: snapshot.taken_ms,
            verdict: Verdict::Unchecked,
        })
        .collect();
    let mut bad_snapshots = Vec::new();
    let restored = loop {
        match choose(&candidates) {
            Choice::Check(index) => {
                candidates[index].verdict = match insist(|| snapshots::verify(&found[index].path)) {
                    Ok(()) => Verdict::Good,
                    Err(EngineError::Unreadable(message)) => {
                        tracing::error!(path = %found[index].path.display(), %message, "bad snapshot");
                        bad_snapshots.extend(files::move_aside(&found[index].path)?);
                        Verdict::Bad
                    }
                    Err(EngineError::Other(message)) if message == container::NEWER => Verdict::Bad,
                    // Unable to tell. Leave the database absent and try again
                    // later, rather than fall back to an older snapshot.
                    Err(error) => return Err(error),
                };
            }
            Choice::Restore(index) => break Some(index),
            Choice::NoneUsable => break None,
        }
    };
    match restored {
        Some(index) => put_in_place(layout, &found[index].path)?,
        None => container::create(layout)?,
    }
    let record = RecoveryRecord {
        at_ms: files::now_ms(),
        reason: reason.to_owned(),
        moved_aside,
        restored_from_ms: restored.map(|index| found[index].taken_ms),
        last_write_ms,
        bad_snapshots,
    };
    // A first start is not a recovery.
    if last_write_ms.is_some()
        || restored.is_some()
        || !record.bad_snapshots.is_empty()
        || !record.moved_aside.is_empty()
    {
        tracing::error!(?record, "the database was recovered");
        record.write(layout)?;
    }
    Ok(())
}

/// Copy a snapshot beside the database, and give it the name only when it is
/// complete and on disk.
fn put_in_place(layout: &Layout, snapshot: &Path) -> Result<(), EngineError> {
    let draft = beside(&layout.main(), ".new");
    snapshots::discard(&draft)?;
    let mut source = files::private_file(snapshot, Create::Never)?;
    let mut target = files::private_file(&draft, Create::New)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()?;
    drop(target);
    files::rename_new(&draft, &layout.main())?;
    files::sync_directory(&layout.directory)?;
    Ok(())
}
