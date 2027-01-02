//! Opening the database together with other processes, and recovering it alone.
//! A process that has a namespace's file to itself is always alone, and skips
//! everything that is about the others (`Together`).
//!
//! `store_logic::recovery` decides; this module looks and acts. Its test
//! explores every interleaving of three processes that follow these steps.
use crate::{
    choice::Problem,
    config::StoreConfig,
    container, directory,
    engine::{self, Connection, Database, Mode},
    error::EngineError,
    faults::{Fault, Faults},
    files::{
        self, BESIDE, Beside, Create, Identity, Layout, Lock, Mark, SIDE_FILES, Sight, beside,
    },
    live::{CONNECTIONS, locked},
    snapshots, turns,
    written::{self, Found, LogNote},
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use store_logic::{
    lifecycle::Waiting,
    recovery::{
        About, Action, Begun, Check, Chosen, Copies, Damage, Diagnosis, EngineRule, MainFile,
        Request, Session, carried_out, choice_now, deletes, deletes_now, engine_rule, is_over,
        on_damage, open_action,
    },
    snapshot::{Choice, Snapshot, Verdict, choose},
};

/// What a recovery did and what it could not bring back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub at_ms: i64,
    pub reason: String,
    /// The rejected files, unchanged, under their new names.
    pub moved_aside: Vec<PathBuf>,
    /// The database was deleted, because the namespace may keep nothing or
    /// because a person has chosen that. Never set if it was kept. If something
    /// is in `moved_aside` as well, that is what was still there when the person
    /// chose to keep it after all.
    pub deleted: bool,
    /// What a person asked for: to restore a snapshot or one of the two ways to
    /// start empty. `None`: nobody was asked.
    pub chosen: Option<Request>,
    /// When the restored snapshot was taken. `None`: the database started empty.
    pub restored_from_ms: Option<i64>,
    /// When the rejected database was last written, if it was there at all.
    /// Everything written from `restored_from_ms` up to this time is lost.
    pub last_write_ms: Option<i64>,
    /// Snapshots that failed their check and were moved aside as well.
    pub bad_snapshots: Vec<PathBuf>,
}

const CHOSEN: [(Request, &str); 3] = [
    (Request::RestoreSnapshot, "restore"),
    (Request::StartEmpty, "empty"),
    (Request::DeleteAndStartEmpty, "delete"),
];

impl RecoveryRecord {
    /// The latest recovery, whichever process did it.
    pub(crate) fn read(layout: &Layout) -> Option<Self> {
        let last = Report::read_from(layout, &layout.last_recovery());
        Some(last.ok()??.0.record)
    }
}

/// What the latest recovery has kept because a person was told so, although the
/// namespace may keep nothing by now.
pub(crate) fn kept_as_told(layout: &Layout) -> io::Result<Vec<PathBuf>> {
    let last = Report::read_from(layout, &layout.last_recovery())?;
    let last = last.map(|(report, _)| report).filter(|last| last.stays);
    Ok(last.map_or_else(Vec::new, |last| last.record.moved_aside))
}

/// The report of a recovery from its beginning on, with what only the store has
/// to know to finish it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Report {
    record: RecoveryRecord,
    /// The database that is to be replaced, as it was when that began.
    /// `Some(None)`: it was missing. `None`: the report does not say, because
    /// an earlier version wrote it.
    about: Option<Option<Mark>>,
    /// The old database has gone, and the new one is being put in its place.
    placing: bool,
    /// What the person was told when he chose: the old database is deleted, or
    /// it is kept under another name. `None`: nobody has chosen.
    told: Option<bool>,
    /// What he was asked about when he chose. `None` also if an earlier version wrote
    /// the report.
    answers: Option<Diagnosis>,
    /// The old database is kept because of that, in a namespace that by now may
    /// keep nothing.
    stays: bool,
}

/// What a person has chosen, and what he was told would become of the old
/// database.
#[derive(Clone, Copy)]
struct Chose {
    request: Request,
    deletes: bool,
    answers: Option<Diagnosis>,
}

impl Report {
    /// The report of a recovery that begins now, or goes on after the process
    /// that began it was killed.
    fn begin(layout: &Layout, plan: &Plan<'_>) -> io::Result<Self> {
        let judged = plan.judged.map(|judged| judged.mark);
        let mut report = Self::read(layout)?.unwrap_or_default();
        report.placing = false;
        report.told = plan.choice.map(|choice| choice.deletes);
        report.answers = plan.choice.and_then(|choice| choice.answers);
        report.record.chosen = plan.choice.map(|choice| choice.request);
        let another = judged.is_some() && report.about.is_some_and(|about| about != judged);
        if report.about.is_none() || judged.is_some() {
            report.about = Some(judged);
        }
        let record = &mut report.record;
        // What was wrong with an earlier one is not what is wrong with this.
        if record.reason.is_empty() || another {
            plan.reason.clone_into(&mut record.reason);
        }
        record.at_ms = files::now_ms();
        record.last_write_ms = record.last_write_ms.max(last_write_ms(layout));
        Ok(report)
    }

    /// Keep the report of a recovery that has not ended yet. If the process is
    /// killed, the next one still knows what was lost and what was moved.
    fn keep(&self, layout: &Layout) -> io::Result<()> {
        let record = &self.record;
        let mut lines = vec![
            ("at_ms", record.at_ms.to_string()),
            ("reason", record.reason.clone()),
        ];
        let set = [
            (self.placing, "placing"),
            (self.stays, "stays"),
            (record.deleted, "deleted"),
        ];
        for (_, name) in set.iter().filter(|(set, _)| *set) {
            lines.push((name, "1".into()));
        }
        let told = self
            .told
            .map(|deletes| if deletes { "deleted" } else { "kept" });
        lines.extend(told.map(|told| ("told", told.into())));
        let answers = DIAGNOSES.iter().find(|(it, _)| Some(*it) == self.answers);
        lines.extend(answers.map(|(_, name)| ("answers", (*name).into())));
        if let Some(about) = self.about {
            let mark = about.map_or_else(|| "missing".into(), |mark| mark.to_string());
            lines.push(("about", mark));
        }
        let chosen = CHOSEN
            .iter()
            .find(|(chosen, _)| Some(*chosen) == record.chosen);
        lines.extend(chosen.map(|(_, name)| ("chosen", (*name).into())));
        lines.extend(
            record
                .restored_from_ms
                .map(|ms| ("restored_from_ms", ms.to_string())),
        );
        lines.extend(
            record
                .last_write_ms
                .map(|ms| ("last_write_ms", ms.to_string())),
        );
        for path in &record.moved_aside {
            lines.push(("moved_aside", path.display().to_string()));
        }
        for path in &record.bad_snapshots {
            lines.push(("bad_snapshot", path.display().to_string()));
        }
        files::write_record(&layout.recovering(), &lines)
    }

    /// The recovery that was begun and is to be finished, if there is one.
    ///
    /// If another database is there now, or the new one already, it is over, and
    /// so is what a person has chosen for the one before: he is asked about this
    /// one, if anything is wrong with it.
    fn unfinished(layout: &Layout) -> io::Result<Option<Self>> {
        let Some(report) = Self::read(layout)? else {
            return Ok(None);
        };
        if let Some(about) = report.about {
            files::return_strangers(&layout.main(), about)?;
        }
        let there = files::present(&layout.main())?;
        let about = match report.about {
            None => About::Unknown,
            Some(mark) if mark == Mark::of(&layout.main()) => About::This,
            Some(_) => About::Another,
        };
        let chosen = report.record.chosen.is_some();
        if !is_over(there, report.placing, about, chosen) {
            return Ok(Some(report));
        }
        if chosen {
            // First, so that nothing takes its place meanwhile.
            note_question(layout, Mark::of(&layout.main()))?;
        }
        Self::finish(layout)?;
        Ok(None)
    }

    /// Whether what was begun has deleted the old database already. That one goes
    /// first, so as long as it is there, nothing has been deleted.
    fn has_deleted(&self, layout: &Layout) -> io::Result<bool> {
        let was_there = matches!(self.about, Some(Some(_)));
        let mut kept = self.record.moved_aside.iter();
        Ok(self.record.deleted
            && was_there
            && !files::present(&layout.main())?
            && !kept.any(|path| files::is_database_aside(path)))
    }

    /// The person wants to look again instead of what he had chosen before, and
    /// that has not touched the database yet. A restart does not go back to it.
    fn take_back(mut self, layout: &Layout) -> io::Result<()> {
        if self.record.chosen.take().is_none() {
            return Ok(());
        }
        (self.told, self.answers) = (None, None);
        self.keep(layout)
    }

    /// The recovery that was begun has ended. Usually there was none.
    fn finish(layout: &Layout) -> io::Result<()> {
        // Also without a report: earlier versions left notes about moves behind.
        files::forget_move(&layout.main())?;
        // The database is sound, whatever is the matter with their directory.
        if let Err(error) = files::forget_moves(layout) {
            tracing::error!(%error, "the snapshots cannot be looked at");
        }
        let begun = layout.recovering();
        if !files::present(&begun)? {
            return Ok(());
        }
        match Self::read(layout)?.filter(|report| report.placing) {
            Some(mut report) => {
                if report.told == Some(false) && deletes(layout.copies, report.record.chosen) {
                    report.stays = true;
                    report.keep(layout)?;
                }
                fs::rename(&begun, layout.last_recovery())?;
            }
            // It ended before it had replaced anything.
            None => fs::remove_file(&begun)?,
        }
        files::sync_directory(&layout.directory)
    }

    /// The report of a recovery that has begun and not ended.
    fn read(layout: &Layout) -> io::Result<Option<Self>> {
        let Some((mut report, foreign)) = Self::read_from(layout, &layout.recovering())? else {
            return Ok(None);
        };
        for path in foreign {
            let path = path.display();
            tracing::error!(%path, "a report names what the store has not set aside");
            let more = format!("; its report named {path}, which is not the store's and stays");
            report.record.reason.push_str(&more);
        }
        Ok(Some(report))
    }

    /// `None`: there is none, or it does not say when it was written. What was
    /// moved aside may be deleted later because it is named here, so a path that
    /// the store itself cannot have written is left out, and returned apart.
    fn read_from(layout: &Layout, path: &Path) -> io::Result<Option<(Self, Vec<PathBuf>)>> {
        let mut report = Self::default();
        let record = &mut report.record;
        let mut said_when = false;
        let mut foreign = Vec::new();
        for (name, value) in files::read_record(path)? {
            match name.as_str() {
                "at_ms" => {
                    let at_ms = value.parse().ok();
                    said_when = at_ms.is_some();
                    record.at_ms = at_ms.unwrap_or_default();
                }
                "reason" => record.reason = value,
                "placing" => report.placing = true,
                "stays" => report.stays = true,
                "told" => report.told = Some(value == "deleted"),
                "answers" => {
                    let known = DIAGNOSES.iter().find(|(_, name)| *name == value);
                    report.answers = known.map(|(answers, _)| *answers);
                }
                "about" if value == "missing" => report.about = Some(None),
                "about" => report.about = value.parse().ok().map(Some),
                "chosen" => {
                    let known = CHOSEN.iter().find(|(_, name)| *name == value);
                    record.chosen = known.map(|(chosen, _)| *chosen);
                }
                "restored_from_ms" => record.restored_from_ms = value.parse().ok(),
                "last_write_ms" => record.last_write_ms = value.parse().ok(),
                "deleted" => record.deleted = true,
                "moved_aside" | "bad_snapshot" => {
                    let named = PathBuf::from(value);
                    let (known, all) = if name == "moved_aside" {
                        let known = files::is_database_set_aside(layout, &named);
                        (known, &mut record.moved_aside)
                    } else {
                        let known = files::is_snapshot_set_aside(layout, &named);
                        (known, &mut record.bad_snapshots)
                    };
                    if known { all } else { &mut foreign }.push(named);
                }
                _ => {}
            }
        }
        Ok(said_when.then_some((report, foreign)))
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
    pub(crate) file: Identity,
    /// The same for what the engine has open beside it.
    pub(crate) beside: Beside,
    /// Its log was missing, and somebody who knew that has gone on without it.
    pub(crate) without_log: bool,
    /// Where it is written down how the log ends. Only for a file of its own.
    pub(crate) note: Option<LogNote>,
    // Dropped after the database. `None` if nobody else may open the file.
    _session: Option<Lock>,
    _only: Only,
}

/// The databases this process has open, or has closed without the engine
/// letting go. A second store on the same one, or the engine's old view of it,
/// would make connections when the process has some already.
static IN_USE: Mutex<BTreeMap<PathBuf, Holder>> = Mutex::new(BTreeMap::new());

enum Holder {
    Store,
    Engine(engine::Trace),
}

struct Only {
    path: Option<PathBuf>,
    database: Option<engine::Trace>,
}

impl Only {
    fn one(config: &StoreConfig, layout: &Layout) -> Result<Self, NotOpened> {
        let mut only = Self {
            path: None,
            database: None,
        };
        if config.several_in_one_process {
            return Ok(only);
        }
        let mut path = fs::canonicalize(&layout.directory)?;
        path.extend(layout.main().file_name());
        let mut in_use = locked(&IN_USE);
        let refusal = match in_use.get(&path) {
            Some(Holder::Store) => "this process has the database open already, in another store",
            Some(Holder::Engine(trace)) if trace.is_alive() => {
                "the engine did not let go of the closed database; restart this process"
            }
            Some(Holder::Engine(_)) | None => {
                in_use.insert(path.clone(), Holder::Store);
                only.path = Some(path);
                return Ok(only);
            }
        };
        Err(NotOpened::new(Waiting::Unavailable, refusal))
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let mut in_use = locked(&IN_USE);
            match self.database.take().filter(engine::Trace::is_alive) {
                Some(trace) => in_use.insert(path, Holder::Engine(trace)),
                None => in_use.remove(&path),
            };
        }
    }
}

pub(crate) struct NotOpened {
    pub(crate) waiting: Waiting,
    pub(crate) detail: String,
    /// This process has asked everybody to close the file for a check.
    pub(crate) alarmed: bool,
    /// Set if somebody has to choose what to do.
    pub(crate) finding: Option<Finding>,
}

/// How the report of a replacement calls them.
const DIAGNOSES: [(Diagnosis, &str); 7] = [
    (Diagnosis::Missing, "missing"),
    (Diagnosis::Damaged, "damaged"),
    (Diagnosis::EngineFails, "engine fails"),
    (Diagnosis::Distrusted, "distrusted"),
    (Diagnosis::ForeignLog, "foreign log"),
    (Diagnosis::MissingLog, "missing log"),
    (Diagnosis::OtherEngine, "other engine"),
];

/// How whoever is asked is told.
pub(crate) fn problem(diagnosis: Diagnosis) -> Problem {
    match diagnosis {
        Diagnosis::Missing => Problem::Missing,
        Diagnosis::Damaged => Problem::Damaged,
        Diagnosis::EngineFails | Diagnosis::Distrusted => Problem::Unclear,
        Diagnosis::ForeignLog => Problem::ForeignLog,
        Diagnosis::MissingLog => Problem::MissingLog,
        Diagnosis::OtherEngine => Problem::OtherEngine,
    }
}

/// Why a database cannot be opened, before anybody has looked at its snapshots.
pub(crate) struct Finding {
    pub(crate) diagnosis: Diagnosis,
    /// The file that was judged.
    pub(crate) mark: Option<Mark>,
    pub(crate) last_write_ms: Option<i64>,
    /// It may pass by itself, so it is worth trying again without a request.
    pub(crate) passing: bool,
}

/// What the person has chosen, if anybody has.
#[derive(Clone, Copy)]
pub(crate) struct Wish<'a> {
    pub(crate) request: Option<Request>,
    /// To try again, and without the log if that is what the question was about.
    pub(crate) without_log: bool,
    /// The file that the person was asked about, as it was. For another one, or
    /// for other contents, a request to replace it is void.
    pub(crate) about: Option<Mark>,
    /// What he was asked about it. If that is no longer what is wrong with it, the
    /// request is void as well.
    pub(crate) answers: Option<Diagnosis>,
    /// The question is open.
    pub(crate) asked: bool,
    /// Called as soon as the log of another database was deleted because nothing of that may
    /// be kept, whatever comes of the rest.
    pub(crate) deleted_log: &'a dyn Fn(),
    /// Its owner keeps finding damage in this file that no check confirms.
    pub(crate) distrusted: bool,
}

pub(crate) const DISTRUSTED: &str =
    "this process keeps finding damage that a check does not confirm";

impl NotOpened {
    pub(crate) fn new(waiting: Waiting, detail: impl Into<String>) -> Self {
        Self {
            waiting,
            detail: detail.into(),
            alarmed: false,
            finding: None,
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

/// Write down that a person is asked, so that nothing is replaced without his
/// answer after a restart either. Also where damage is always asked about: at
/// the next start, something else may be laid down.
///
/// It also says which database that was, and which log lay beside it. As long as
/// that log is there it stays so, whatever takes the place of the database
/// (`log_of`). If the log goes, the database that was there first stays written down: that
/// another one was copied over it says that the log was not the one of this.
/// What was in the database is written down as well, so that one with the same bytes is not
/// taken for another one because it has another time.
pub(crate) fn note_question(layout: &Layout, about: Option<Mark>) -> io::Result<()> {
    let asked = &layout.asked();
    let log = log_beside(layout);
    let there = files::present(asked)?;
    if there && files::read_line(asked, "log")? == log {
        return Ok(());
    }
    let first = files::read_line::<Mark>(asked, "file")?.filter(|first| {
        log.is_none() && about.is_some_and(|about| about.identity == first.identity)
    });
    // To look at all of it costs something, but only once for a question. If it cannot be read,
    // the question is put all the same.
    let bytes = match (first, about) {
        (Some(_), _) => files::read_line(asked, "bytes")?,
        (None, Some(about)) => files::digest_of(&layout.main(), about).unwrap_or_default(),
        (None, None) => None,
    };
    let mut lines = vec![("at_ms", files::now_ms().to_string())];
    lines.extend((first.or(about)).map(|about| ("file", about.to_string())));
    lines.extend(bytes.map(|bytes| ("bytes", bytes)));
    lines.extend(log.map(|log| ("log", log.to_string())));
    match files::write_record(asked, &lines) {
        // The question itself is written down already.
        Err(error) if there => {
            tracing::error!(%error, "it is not written down which log lies beside the database");
            Ok(())
        }
        written => written,
    }
}

/// The log beside the database, if there is anything in it.
fn log_beside(layout: &Layout) -> Option<Mark> {
    Mark::of(&layout.log()).filter(|log| !log.is_empty())
}

/// What lies beside a database that nobody has open.
enum LogBeside {
    /// Its own log, one that came with it, or none that anybody misses.
    Fits,
    /// That of another one, which was there before, or one that somebody has put
    /// there. The engine would read it into this one, and put old pages over new ones.
    Strange {
        why: &'static str,
        log: Mark,
        /// The database that it belonged to is known to be gone.
        gone: bool,
    },
    /// Its own one is not there, and nobody has written down that it was empty.
    Missing,
}

/// What is known: the two files that were there together when the store opened them
/// last, how the log ended that it wrote (`written`), whether that was emptied when it
/// closed them, and the two that were there when it asked a person about them.
///
/// A file that was put back with its own log has a log that nobody knows, and is
/// read with it. Only if the store has gone on without this very log once, it is never read
/// again, whatever lies beside it now.
fn log_of(layout: &Layout, main: Mark) -> io::Result<LogBeside> {
    let opened = files::read_line::<Identity>(&layout.engine(), "file")?;
    let with = files::read_line::<Identity>(&layout.engine(), "log")?;
    let emptied = files::read_line::<Mark>(&layout.engine(), "emptied")?;
    let asked = files::read_line::<Mark>(&layout.asked(), "file")?;
    let asked_with = files::read_line::<Mark>(&layout.asked(), "log")?;
    let (main, unsure) = match asked {
        Some(asked) if asked != main => match same_bytes(layout, asked, main)? {
            // Somebody has set its time anew, or has put the same there again.
            Some(true) => (asked, false),
            Some(false) => (main, false),
            None => (main, true),
        },
        _ => (main, false),
    };
    // The store has written into neither of them since it asked, so this finds a
    // database that was written over and is still the same file.
    let written_over = asked.is_some_and(|asked| asked.identity == main.identity && asked != main);
    let same = opened == Some(main.identity) && !written_over;
    let log = log_beside(layout);
    let another = with.is_some_and(|with| Identity::of(&layout.log()).ok() != Some(with));
    let given_up = noted_logs(layout, GIVEN_UP)?;
    let before = noted_logs(layout, BEFORE)?;
    let found = if same {
        written::look(layout, main)?
    } else {
        Found::Unknown
    };
    let foreign = |log: Mark| LogBeside::Strange {
        why: FOREIGN_LOG,
        log,
        gone: before.contains(&log.identity),
    };
    Ok(match log {
        Some(log) if given_up.contains(&log.identity) => foreign(log),
        Some(log)
            if (opened.is_some_and(|opened| opened != main.identity)
                && with.is_none_or(|with| with == log.identity))
                || (written_over && asked_with == Some(log)) =>
        {
            LogBeside::Strange {
                why: STRANGE_LOG,
                log,
                gone: !unsure,
            }
        }
        // That a log is there does not say that anything is in it.
        _ if found == Found::Lost => LogBeside::Missing,
        _ if found == Found::Empty => LogBeside::Fits,
        // Somebody may have copied another one over it, and it is the same file.
        Some(log) if found == Found::Other => foreign(log),
        Some(log) if same && another && emptied.is_none_or(|emptied| emptied == main) => {
            foreign(log)
        }
        // There was nothing in it when the store closed it. But if the power failed then, the
        // log may be back as it was before.
        Some(log) if same && emptied == Some(main) && found != Found::Whole => foreign(log),
        None if same && another && emptied.is_none() => LogBeside::Missing,
        _ => LogBeside::Fits,
    })
}

/// Whether the database has the bytes that it had when somebody was asked about it. `None`:
/// nobody has written down what they were, or it cannot be read.
fn same_bytes(layout: &Layout, asked: Mark, main: Mark) -> io::Result<Option<bool>> {
    let Some(then) = files::read_line::<String>(&layout.asked(), "bytes")? else {
        return Ok(None);
    };
    if !asked.is_as_long_as(&main) {
        return Ok(Some(false));
    }
    let now = files::digest_of(&layout.main(), main).unwrap_or_default();
    Ok(now.map(|now| now == then))
}

/// The logs that `.engine` has under this name (`GIVEN_UP`, `BEFORE`).
fn noted_logs(layout: &Layout, name: &str) -> io::Result<Vec<Identity>> {
    let known = files::read_record(&layout.engine())?;
    let named = known.iter().filter(|(known, _)| known == name);
    Ok(named.filter_map(|(_, log)| log.parse().ok()).collect())
}

/// Take a log away that is not read, so that the database can be looked at by itself.
///
/// It is set aside. It is deleted if somebody has heard of this very log and has chosen to
/// delete, and then the earlier ones go too, or if it belonged to a database that is gone and
/// of which nothing may be kept. `told` is called as soon as it is deleted for that, whatever
/// goes wrong afterwards: it is away.
///
/// `judged` are the database and the log that do not fit. They are looked at again just before
/// the log is moved, and once more when it has its new name: somebody may have put things right
/// meanwhile, and the log that is there by then may be the own one of the database, and have
/// changes that are nowhere else. Then it stays or gets its name back, and both are judged anew.
///
/// It gets another name in any case, and what is deleted has that name and is the log that was
/// judged. So if somebody puts another one there meanwhile, that stays.
fn take_log_away(
    layout: &Layout,
    judged: (Option<Sight>, Mark),
    gone: bool,
    choice: Option<Chose>,
    told: &dyn Fn(),
    faults: &Faults,
) -> Result<(), NotOpened> {
    let (database, log) = judged;
    let asked_about = files::read_line::<Mark>(&layout.asked(), "log")?;
    let chosen = asked_about == Some(log)
        && choice
            .is_some_and(|choice| choice.deletes && choice.answers == Some(Diagnosis::ForeignLog));
    let not_kept = gone && layout.copies == Copies::Never;
    let (main, place) = (layout.main(), layout.log());
    let are_judged = |place: &Path| {
        Ok::<_, io::Error>(Sight::of(&main)? == database && Mark::of(place) == Some(log))
    };
    let both = [place.as_path(), main.as_path()];
    faults.replace_one_of(Fault::LogBeforeParting, &both)?;
    let still = are_judged(&place)?;
    faults.replace_one_of(Fault::LogAtParting, &both)?;
    let aside = if still {
        files::part(&main, faults, are_judged)?
    } else {
        None
    };
    let Some(aside) = aside else {
        return Err(NotOpened::new(Waiting::Opening, REPLACED));
    };
    let (was, now) = (place.display(), aside.display());
    if !(chosen || not_kept) {
        tracing::warn!(%was, %now, "a log that is not the one of the database is set aside");
        return Ok(());
    }
    let deleted = || {
        tracing::warn!(%was, chosen, "a log that is not the one of the database is deleted");
    };
    if chosen {
        files::delete_foreign_logs(layout)?;
        deleted();
        return Ok(());
    }
    files::remove(&aside)?;
    deleted();
    told();
    faults.fail(Fault::DeletedLogNotSynced)?;
    Ok(files::sync_directory(&layout.directory)?)
}

/// The database has everything, nothing is missing if its log is not there at the next
/// start, and no log that is there then is its own. That holds until somebody opens it again
/// (`settle_in`).
pub(crate) fn note_emptied(layout: &Layout, file: Identity) -> io::Result<()> {
    let Some(main) = Mark::of(&layout.main()).filter(|main| main.identity == file) else {
        return Ok(());
    };
    let known = files::read_record(&layout.engine())?;
    let known = known.iter().filter(|(name, _)| name != "emptied");
    let mut lines: Vec<_> = known
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    lines.push(("emptied", main.to_string()));
    files::write_record(&layout.engine(), &lines)
}

/// The store is about to write into the two files that a question was about, so
/// how they looked says nothing any more.
fn forget_looks(layout: &Layout) -> io::Result<()> {
    let asked = &layout.asked();
    if !files::present(asked)? {
        return Ok(());
    }
    files::write_record(asked, &[("at_ms", files::now_ms().to_string())])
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
/// The names of lines in `.engine`, one for each of them: the logs without which the store has
/// opened this database or one before it, and those of the databases before this one.
const GIVEN_UP: &str = "given_up";
const BEFORE: &str = "before";
const REPLACED: &str = "another file took the place of the database while it was being opened";
const LOG_REPLACED: &str = "the log that the others have open was deleted or replaced";
const STRANGE_LOG: &str = "another file was put in the place of the database, and the log of \
                           the old one is still beside it, with the ending `-wal`; the two do not \
                           belong together, so neither was touched; remove that log, or put the \
                           log of this file there";
const FOREIGN_LOG: &str = "the log beside the database, with the ending `-wal`, is not the one \
                           that the store has written; the two do not belong together, so neither \
                           was touched; remove that log, or put the right one there";
const MISSING_LOG: &str = "the log of the database, the file with the ending `-wal`, was deleted \
                           or replaced before its contents were in the database; the changes \
                           since the database was last written are missing, and nothing else is \
                           known to be wrong; to try again is to go on without them";

/// The store itself has used the database since it was last looked at, so that
/// may look different now. It still has to be the same file: nobody knows
/// anything about another one.
fn seen_again(main: &Path, before: Option<Sight>) -> Result<Option<Sight>, NotOpened> {
    let now = Sight::of(main)?;
    let which = |sight: Option<Sight>| sight.map(|sight| sight.mark.identity);
    if which(now) == which(before) {
        Ok(now)
    } else {
        Err(NotOpened::new(Waiting::Opening, REPLACED))
    }
}

/// Before the store does anything to the database that it has judged.
fn untouched(main: &Path, judged: Option<Sight>) -> Result<(), EngineError> {
    if Sight::of(main)? == judged {
        Ok(())
    } else {
        Err(EngineError::Other(REPLACED.into()))
    }
}

/// Whether there was a database once. Its engine is written down whenever it is
/// opened, and nothing deletes that.
fn leaves_traces(layout: &Layout) -> io::Result<bool> {
    Ok(files::present(&layout.engine())?
        || files::present(&layout.recovering())?
        || files::present(&layout.asked())?
        || !snapshots::list(layout)?.is_empty())
}

fn look(layout: &Layout) -> io::Result<MainFile> {
    let main = &layout.main();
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
    Ok(if leaves_traces(layout)? {
        MainFile::Gone
    } else {
        MainFile::Absent
    })
}

fn last_write_ms(layout: &Layout) -> Option<i64> {
    let written = [layout.main(), layout.log()];
    written
        .iter()
        .filter_map(|path| files::modified_ms(path))
        .max()
}

fn private_length(path: &Path) -> io::Result<u64> {
    Ok(files::private_file(path, Create::Never)?.metadata()?.len())
}

/// What a process holds while it opens the file that all of them share.
struct Together {
    // Let go in this order.
    turn: Lock,
    exclusive: Option<Lock>,
    _gate: Lock,
}

fn too_long() -> NotOpened {
    let detail = "another process has been opening or recovering the database for too long";
    NotOpened::new(Waiting::Unavailable, detail)
}

impl Together {
    fn enter(
        config: &StoreConfig,
        layout: &Layout,
        stopping: &impl Fn() -> bool,
    ) -> Result<Self, NotOpened> {
        let gate = Lock::exclusive_within(&layout.gate(), config.open_wait, stopping)?
            .ok_or_else(too_long)?;
        // All of this happens under the gate, so the two attempts cannot race.
        let turn = Lock::exclusive_within(&layout.turn(), config.open_wait, stopping)?
            .ok_or_else(too_long)?;
        Ok(Self {
            turn,
            exclusive: Lock::exclusive(&layout.session())?,
            _gate: gate,
        })
    }

    /// Wait until the engine may build its index of the log (see `UNFINISHED`).
    fn quiet(
        &self,
        config: &StoreConfig,
        layout: &Layout,
        stopping: &impl Fn() -> bool,
    ) -> Result<Lock, NotOpened> {
        if self.exclusive.is_none() && self.turn.noted()? {
            return Err(NotOpened::new(Waiting::Opening, UNFINISHED));
        }
        // Writers wait for the turn meanwhile, so not for too long.
        Lock::exclusive_within(&layout.readers(), config.busy_wait / 2, stopping)?
            .ok_or_else(|| NotOpened::new(Waiting::Opening, READING))
    }

    /// Say that this process has the file open, for as long as it does.
    fn stay(&mut self, layout: &Layout) -> Result<Lock, NotOpened> {
        let held = match self.exclusive.take() {
            Some(lock) => lock.into_shared()?,
            None => Lock::shared(&layout.session())?,
        };
        held.ok_or_else(too_long)
    }
}

/// The first step, before any lock: a directory that this process may use.
pub(crate) fn enter(config: &StoreConfig, layout: &Layout) -> Result<(), NotOpened> {
    config.faults.fail(Fault::Open)?;
    files::private_directory(&layout.directory)?;
    directory::agree(layout)
}

/// Open the database, and before that check it if this process is alone with it.
/// If it is damaged or gone, do what was chosen, or say what the choice is. Of a
/// file that belongs to one namespace the caller has the owner's lock.
pub(crate) fn open(
    config: &StoreConfig,
    layout: &Layout,
    wish: Wish<'_>,
    stopping: impl Fn() -> bool,
) -> Result<Opened, NotOpened> {
    let mut only = Only::one(config, layout)?;
    let version = engine::version()?;
    let mut together = match layout.only {
        None => Some(Together::enter(config, layout, &stopping)?),
        Some(_) => None,
    };
    let session = match &together {
        Some(together) if together.exclusive.is_none() => Session::Shared,
        _ => Session::Exclusive,
    };
    let alone = session == Session::Exclusive;
    let main = layout.main();
    files::no_directory_beside(&main)?;
    let begun = if alone {
        files::return_log(&main)?;
        Report::unfinished(layout)?
    } else {
        None
    };
    // The file that all of this is about, as the store has left it. Whatever is
    // done is done to this one, and to no other that has its name by then.
    let mut judged = Sight::of(&main)?;
    let same = wish.about == judged.map(|judged| judged.mark);
    let request = wish
        .request
        .filter(|request| same || *request == Request::TryAgain);
    let earlier = match &begun {
        None => Begun::No,
        Some(begun) => (begun.record.chosen).map_or(Begun::Unasked, Begun::Chosen),
    };
    // The choice that a replacement carries out, and that the report names.
    let choice = match (
        request.filter(|request| *request != Request::TryAgain),
        &begun,
    ) {
        (Some(request), _) => Some(Chose {
            request,
            deletes: deletes(layout.copies, Some(request)),
            answers: wish.answers,
        }),
        (None, Some(begun)) => begun.record.chosen.map(|request| Chose {
            request,
            deletes: deletes_now(begun.told, layout.copies, Some(request)),
            answers: begun.answers,
        }),
        (None, None) => None,
    };
    let asked = wish.asked || files::present(&layout.asked())?;
    // A file of no bytes is no database, but it is the file that he was asked
    // about, and nothing has happened to it.
    let there = if files::present(&main)? {
        MainFile::Present
    } else {
        look(layout)?
    };
    let mut chosen = choice_now(request, asked, earlier, there);
    if let (Chosen::Keep, Some(begun)) = (chosen, &begun) {
        begun.clone().take_back(layout)?;
    }
    let mut distrusted = wish.distrusted;
    let (mut check, mut diagnosis) = (Check::NotDone, Diagnosis::EngineFails);
    let mut why = String::new();
    let look_beside = || match judged {
        Some(judged) if alone => log_of(layout, judged.mark),
        _ => Ok(LogBeside::Fits),
    };
    let mut log = look_beside()?;
    let goes_on = wish.without_log && same && wish.answers == Some(Diagnosis::ForeignLog);
    if let LogBeside::Strange {
        gone, log: strange, ..
    } = log
        && (goes_on || !matches!(chosen, Chosen::Nothing | Chosen::Keep))
    {
        // Nobody has looked at this database without that log yet. It may be sound, and then
        // it stays, whatever was chosen. Its own log may be missing as well.
        let (judged, faults) = ((judged, strange), &config.faults);
        take_log_away(layout, judged, gone, choice, wish.deleted_log, faults)?;
        faults.replace(Fault::LogAfterParting, &layout.log())?;
        log = look_beside()?;
        if matches!(log, LogBeside::Strange { .. }) {
            // Somebody has put another one there meanwhile, and nobody has answered
            // for that.
            return Err(NotOpened::new(Waiting::Opening, REPLACED));
        }
    }
    let mut beside_it = log_beside(layout).map(|log| log.identity);
    // A check does not find that out. Only who was asked about that, and wants to try again,
    // has heard of it: whoever was asked about something else hears it now, and when the
    // store looks again by itself, it keeps asking.
    let heard = request == Some(Request::TryAgain) && wish.answers == Some(Diagnosis::MissingLog);
    let mut missing = matches!(log, LogBeside::Missing);
    if let LogBeside::Strange { why: strange, .. } = log {
        (check, diagnosis, why) = (Check::Unclear, Diagnosis::ForeignLog, strange.into());
    } else if let Some(unread) = meet_engine(layout, session, version)? {
        (check, diagnosis, why) = (Check::Unclear, Diagnosis::OtherEngine, unread);
    }
    judged = seen_again(&main, judged)?;
    let mut refusals = 0;
    let mut damage = on_damage(layout.copies);
    let ask = |mark, diagnosis, passing, why: String| NotOpened {
        finding: Some(Finding {
            diagnosis,
            mark,
            last_write_ms: Report::read(layout)
                .ok()
                .flatten()
                .and_then(|begun| begun.record.last_write_ms)
                .max(last_write_ms(layout)),
            passing,
        }),
        ..NotOpened::new(Waiting::Choice, why)
    };
    // Check, open, check again, open again, replace, check the result, open that.
    for _ in 0..10 {
        let marker = marked(layout);
        let file = look(layout)?;
        match file {
            MainFile::Gone => {
                diagnosis = Diagnosis::Missing;
                why = match &begun {
                    Some(begun) => format!(
                        "{}; it was moved aside, and nothing has taken its place yet",
                        begun.record.reason
                    ),
                    None => "the database is missing".into(),
                };
            }
            MainFile::Remains if files::present(&main)? => {
                diagnosis = Diagnosis::Damaged;
                why = "the database is a file of no bytes".into();
            }
            MainFile::Remains => {
                diagnosis = Diagnosis::Missing;
                why = "the database is missing, and only its side files are left".into();
            }
            MainFile::Absent | MainFile::Present => {}
        }
        let decided = open_action(session, marker, file, check, chosen, damage);
        let there = files::present(&main)?;
        if there && file == MainFile::Absent {
            // It has come since the look, a moment ago.
            return Err(NotOpened::new(Waiting::Opening, REPLACED));
        }
        let asked_about = choice.and_then(|choice| choice.answers);
        let action = carried_out(decided, there, chosen, asked_about, diagnosis);
        if action != decided {
            // Whatever was chosen was for something else that was wrong with this database. It
            // is still there, so nothing is lost by asking about what is wrong with it now.
            tracing::info!(?diagnosis, "what was chosen was for another problem");
            if let Some(begun) = Report::read(layout)? {
                begun.take_back(layout)?;
            }
            chosen = Chosen::Keep;
        }
        match action {
            Action::CheckFile => {
                let started = Instant::now();
                judged = seen_again(&main, judged)?;
                let checked = insist(|| check_main(layout, &config.faults));
                judged = seen_again(&main, judged)?;
                match checked {
                    Ok(()) if distrusted => {
                        (check, diagnosis) = (Check::Unclear, Diagnosis::Distrusted);
                        why = DISTRUSTED.into();
                    }
                    Ok(()) if missing && !heard => {
                        (check, diagnosis) = (Check::Unclear, Diagnosis::MissingLog);
                        why = MISSING_LOG.into();
                    }
                    Ok(()) => check = Check::Sound,
                    Err(EngineError::Unreadable(message)) => {
                        (check, diagnosis, why) = (Check::Unreadable, Diagnosis::Damaged, message);
                    }
                    Err(EngineError::Other(message)) if message == container::NEWER => {
                        check = Check::Newer;
                    }
                    // Somebody else is in the way, or the files cannot be opened or protected. That
                    // is no finding about the database, so nobody is asked about it.
                    Err(
                        error @ (EngineError::Busy
                        | EngineError::TimedOut
                        | EngineError::Locked(_)
                        | EngineError::Files(_)),
                    ) => return Err(error.into()),
                    // Not provably the file's fault, so only a person may give it up.
                    Err(error) => {
                        (check, diagnosis, why) =
                            (Check::Unclear, Diagnosis::EngineFails, error.to_string());
                    }
                }
                tracing::info!(?check, took = ?started.elapsed(), "database checked");
            }
            Action::Open { clear_marker } => {
                if alone {
                    Report::finish(layout)?;
                    forget_looks(layout)?;
                }
                let _nobody_reads = match &together {
                    Some(together) => Some(together.quiet(config, layout, &stopping)?),
                    None => None,
                };
                config.faults.replace(Fault::ReplaceBeforeOpening, &main)?;
                let log = layout.log();
                config.faults.replace(Fault::LogBeforeOpening, &log)?;
                let Some(Sight { mark, .. }) = judged else {
                    return Err(NotOpened::new(Waiting::Opening, REPLACED));
                };
                let expected = mark.identity;
                if alone {
                    // Not even written over since the check.
                    if untouched(&main, judged).is_err() {
                        return Err(NotOpened::new(Waiting::Opening, REPLACED));
                    }
                } else {
                    // The others may write into it meanwhile. The first of them
                    // has checked it, and has written down which file that was.
                    let checked = files::read_line(&layout.engine(), "file")?;
                    if checked.is_some_and(|checked| expected != checked) {
                        raise_marker(layout, REPLACED)?;
                        return Err(stand_back(REPLACED));
                    }
                    // The engine would make what is not there, and would not know
                    // what the others write.
                    for (name, now) in BESIDE.into_iter().zip(layout.beside_open()) {
                        let theirs = files::read_line::<Identity>(&layout.engine(), name)?;
                        if theirs.is_some() && theirs != now {
                            raise_marker(layout, LOG_REPLACED)?;
                            return Err(stand_back(LOG_REPLACED));
                        }
                    }
                }
                // The name may lead to another file by now. The one that was
                // opened has gone then, and whatever is written into it too, and
                // nobody has looked at the other.
                let still_there = || match Identity::of(&main) {
                    Ok(file) if file == expected => Ok(()),
                    _ => Err(EngineError::Other(REPLACED.into())),
                };
                let mut attempt = || {
                    engine::contained(|| config.faults.fail(Fault::OpenPanics))?;
                    let database = open_main(layout)?;
                    only.database = Some(database.trace());
                    still_there()?;
                    let beside = layout.beside_open();
                    let mut note = None;
                    if alone {
                        // The log came back after it was missed, or has gone since it was
                        // seen. What was decided was about the other case.
                        if log_beside(layout).map(|log| log.identity) != beside_it {
                            return Err(EngineError::Other(REPLACED.into()));
                        }
                        note = settle_in(layout, &database, version, (expected, beside), missing)?;
                        // The log is empty, whatever the last writer left.
                        if let Some(together) = &together {
                            together.turn.note(false)?;
                        }
                    }
                    let connections = (0..CONNECTIONS)
                        .map(|_| database.connect())
                        .collect::<Result<Vec<_>, _>>()?;
                    config.faults.replace(Fault::ReplaceAfterOpening, &main)?;
                    still_there()?;
                    if beside[0].is_none() || layout.beside_open() != beside {
                        return Err(EngineError::Other(REPLACED.into()));
                    }
                    Ok((database, connections, beside, note))
                };
                match insist(&mut attempt) {
                    Ok((database, connections, beside, note)) => {
                        if clear_marker {
                            fs::remove_file(layout.marker())?;
                        }
                        if layout.with_contents {
                            files::private_directory(&layout.contents())?;
                        }
                        if let Err(error) = files::remove(&layout.asked()) {
                            tracing::error!(%error, "an old question is still written down");
                        }
                        // Only now: until here a person could still need them.
                        if let Err(error) = snapshots::forget(layout) {
                            tracing::error!(%error, "copies that may not be kept are left");
                        }
                        let session = match &mut together {
                            Some(together) => Some(together.stay(layout)?),
                            None => None,
                        };
                        return Ok(Opened {
                            connections,
                            _database: database,
                            // Not what the name leads to now: if that is another
                            // one, the first tick notices.
                            file: expected,
                            beside,
                            without_log: missing,
                            note,
                            _session: session,
                            _only: only,
                        });
                    }
                    // Look at it from the beginning, and keep the question.
                    Err(EngineError::Other(message)) if message == REPLACED => {
                        return Err(NotOpened::new(Waiting::Opening, REPLACED));
                    }
                    Err(error) => match (session, error.alarm()) {
                        // The check has just found the file sound, so this
                        // alone cannot condemn it. Check again, once.
                        (Session::Exclusive, Some(reason)) => {
                            judged = seen_again(&main, judged)?;
                            refusals += 1;
                            check = if refusals == 1 {
                                Check::NotDone
                            } else {
                                Check::Unclear
                            };
                            (diagnosis, why) = (Diagnosis::EngineFails, reason);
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
            Action::Create => {
                container::create(layout)?;
                judged = Sight::of(&main)?;
            }
            Action::Restore | Action::StartEmpty => {
                let faults = &config.faults;
                faults.replace(Fault::ReplaceBeforeReplacing, &main)?;
                let mut plan = Plan {
                    reason: &why,
                    choice,
                    judged,
                };
                let done = match action {
                    Action::Restore => restore(layout, &plan, faults),
                    _ => {
                        plan.choice = choice.filter(|_| chosen == Chosen::Empty);
                        start_empty(layout, &plan, faults)
                    }
                };
                // Nothing has happened to the other one. What was chosen for this
                // one is not carried out on it.
                if matches!(&done, Err(EngineError::Other(message)) if message == REPLACED) {
                    return Err(NotOpened::new(Waiting::Opening, REPLACED));
                }
                // The disk is full, for example. It goes on as soon as that is
                // over. If a person has chosen this, he can choose something else
                // meanwhile; if not, he is not asked now.
                let done = done.map_err(|error| {
                    let why = format!("{why}; the recovery could not be finished: {error}");
                    match chosen {
                        Chosen::Nothing => NotOpened::new(Waiting::Unavailable, why),
                        _ => ask(Mark::of(&main), diagnosis, true, why),
                    }
                })?;
                judged = Sight::of(&main)?;
                // It was for the file that is gone now, and is not repeated. If
                // the new one is damaged as well, the file is not the problem.
                (chosen, damage) = (Chosen::Nothing, Damage::Ask);
                if done {
                    (check, distrusted, refusals) = (Check::NotDone, false, 0);
                    (missing, beside_it) = (false, None);
                }
            }
            Action::AwaitChoice => {
                let passing = matches!(
                    problem(diagnosis),
                    Problem::Unclear | Problem::ForeignLog | Problem::MissingLog
                );
                return Err(ask(
                    judged.map(|judged| judged.mark),
                    diagnosis,
                    passing && !distrusted,
                    why,
                ));
            }
            Action::StandBack => {
                let reason = "a check waits until every process has closed the database";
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
/// this one touches it. The answer says why this version cannot read the file, if
/// that is so. Damage, or a version that does not understand the other? Nobody
/// knows, so only a person may give the file up.
fn meet_engine(
    layout: &Layout,
    session: Session,
    version: &str,
) -> Result<Option<String>, NotOpened> {
    let recorded = files::read_record(&layout.engine())?
        .into_iter()
        .find(|(name, _)| name == "version")
        .map_or_else(|| "of unknown version".into(), |(_, value)| value);
    match engine_rule(session, look(layout)?, recorded == version) {
        EngineRule::Go => Ok(None),
        EngineRule::Refuse => Err(NotOpened::new(
            Waiting::OtherEngine,
            format!(
                "the processes that have the database open use Turso {recorded} and this one uses \
                 Turso {version}; restart them with the same version"
            ),
        )),
        EngineRule::SnapshotFirst => match snapshots::before_upgrade(layout, version) {
            Ok(path) => {
                tracing::info!(from = recorded, to = version, copy = %path.display(), "new engine");
                Ok(None)
            }
            Err(EngineError::Other(message)) if message == container::NEWER => Ok(None),
            Err(error) if error.alarm().is_some() => Ok(Some(format!(
                "Turso {version} cannot read the database that Turso {recorded} wrote ({error}); \
                 going back to that version may help"
            ))),
            Err(error) => Err(NotOpened::new(
                Waiting::Unavailable,
                format!("no snapshot before the change to Turso {version}: {error}"),
            )),
        },
    }
}

/// What the first process to have the file does for those that follow, while
/// it is still alone: empty the log and say which engine is in use, and with which
/// files. If the log of the last time is missing, it is never read again, also if it comes back.
///
/// All of that is written down before anything is written into the database: until then the
/// notes of the last time hold, and after that they would call this log a foreign one.
fn settle_in(
    layout: &Layout,
    database: &Database,
    version: &str,
    (file, beside): (Identity, Beside),
    without_log: bool,
) -> Result<Option<LogNote>, EngineError> {
    let connection = database.connect()?;
    engine::run(&connection, "PRAGMA synchronous=FULL", &[], None)?;
    let known = container::knows_engine(&connection, version)?;
    let note = layout.only.map(|_| LogNote::open(layout)).transpose()?;
    if let Some(note) = &note {
        note.empties(&connection)?;
    }
    let mut lines = vec![("version", version.to_owned()), ("file", file.to_string())];
    lines.extend(note.iter().map(|_| (written::NOTED, "1".into())));
    let named = BESIDE.into_iter().zip(beside);
    lines.extend(named.filter_map(|(name, file)| Some((name, file?.to_string()))));
    let (mut given_up, mut before) = (noted_logs(layout, GIVEN_UP)?, noted_logs(layout, BEFORE)?);
    let last = files::read_line::<Identity>(&layout.engine(), "log")?;
    if without_log {
        given_up.extend(last);
    }
    if files::read_line(&layout.engine(), "file")?.is_some_and(|known: Identity| known != file) {
        before.extend(given_up.iter().copied().chain(last));
        before.sort();
        before.dedup();
        if layout.copies == Copies::Never {
            // Before it is written down that this is another database.
            files::delete_foreign_logs(layout)?;
        }
    }
    for (name, logs) in [(GIVEN_UP, given_up), (BEFORE, before)] {
        // If this is not the first attempt, the last one is the new log by now.
        let logs = logs.iter().filter(|log| Some(**log) != beside[0]);
        lines.extend(logs.map(|log| (name, log.to_string())));
    }
    files::write_record(&layout.engine(), &lines)?;
    if !known {
        if let Some(note) = &note {
            note.begins()?;
        }
        container::note_engine(&connection, version)?;
        if let Some(note) = &note {
            note.ends(&connection)?;
        }
    }
    turns::empty_noted(&connection, layout, note.as_ref())?;
    Ok(note)
}

fn stand_back(detail: &str) -> NotOpened {
    NotOpened::new(Waiting::Recovery, detail)
}

fn open_main(layout: &Layout) -> Result<Database, EngineError> {
    layout.protect()?;
    let mode = match layout.only {
        None => Mode::Shared,
        Some(_) => Mode::Private,
    };
    let database = Database::open(&layout.main(), mode)?;
    container::identify(&database.connect()?)?;
    layout.protect()?;
    Ok(database)
}

/// The whole check, by a process that is alone with the file.
fn check_main(layout: &Layout, faults: &Faults) -> Result<(), EngineError> {
    engine::contained(|| faults.fail(Fault::CheckPanics))?;
    faults.fail(Fault::CheckErrs)?;
    // Turso believes what its shared index says about the log even when nobody
    // is left who kept it up to date (tursodatabase/turso#12615). Without the
    // index it reads the log itself and verifies every frame.
    match fs::remove_file(beside(&layout.main(), "-tshm")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let database = open_main(layout)?;
    engine::integrity(&database.connect()?, None)
}

/// The newest snapshot that passes its check, and those that were found damaged
/// on the way there. This only looks.
#[derive(Default)]
pub(crate) struct Picked {
    pub(crate) good: Option<snapshots::Found>,
    pub(crate) damaged: Vec<PathBuf>,
    /// How many of them all are no use, for whatever reason.
    pub(crate) bad: usize,
}

pub(crate) fn pick(layout: &Layout) -> Result<Picked, EngineError> {
    let mut found = snapshots::list(layout)?;
    let mut candidates: Vec<Snapshot> = found
        .iter()
        .map(|snapshot| Snapshot {
            taken_ms: snapshot.taken_ms,
            verdict: Verdict::Unchecked,
        })
        .collect();
    let mut picked = Picked::default();
    loop {
        match choose(&candidates) {
            Choice::Check(index) => {
                let path = &found[index].path;
                candidates[index].verdict = match insist(|| snapshots::verify(path)) {
                    Ok(()) => Verdict::Good,
                    Err(EngineError::Unreadable(message)) => {
                        tracing::error!(path = %path.display(), %message, "bad snapshot");
                        picked.damaged.push(path.clone());
                        Verdict::Bad
                    }
                    // Of no use to this program, but perhaps sound.
                    Err(EngineError::Panicked(message)) => {
                        tracing::error!(path = %path.display(), %message, "unusable snapshot");
                        Verdict::Bad
                    }
                    Err(EngineError::Other(message)) if message == container::NEWER => Verdict::Bad,
                    // Unable to tell. Try again later, rather than fall back to
                    // an older one.
                    Err(error) => return Err(error),
                };
                picked.bad += usize::from(candidates[index].verdict == Verdict::Bad);
            }
            Choice::Restore(index) => {
                picked.good = Some(found.swap_remove(index));
                return Ok(picked);
            }
            Choice::NoneUsable => return Ok(picked),
        }
    }
}

/// A replacement, as it was decided.
struct Plan<'a> {
    reason: &'a str,
    /// What a person has asked for, if he has.
    choice: Option<Chose>,
    /// The database that is replaced. No other one is touched.
    judged: Option<Sight>,
}

/// Put the newest good snapshot in the place of the database, and move aside
/// what is left of that. Only a process that is alone may do this, with every
/// handle of its own closed. `false`: there is no good snapshot, and nothing was
/// touched.
///
/// The process may be killed at any moment. The next one finds what was chosen
/// and the report of this one, and begins again.
fn restore(layout: &Layout, plan: &Plan<'_>, faults: &Faults) -> Result<bool, EngineError> {
    untouched(&layout.main(), plan.judged)?;
    let mut report = Report::begin(layout, plan)?;
    let picked = pick(layout)?;
    let Some(snapshot) = picked.good else {
        if files::present(&layout.recovering())? {
            // Begun, and impossible to finish: so somebody has to choose again.
            // What was moved has to be in the report all the same.
            (report.record.chosen, report.told) = (None, None);
            report.keep(layout)?;
        }
        return Ok(false);
    };
    clear_the_place(layout, &mut report, plan.judged, faults)?;
    for path in &picked.damaged {
        reject_snapshot(layout, &mut report, path)?;
    }
    report.record.restored_from_ms = Some(snapshot.taken_ms);
    report.record.at_ms = files::now_ms();
    report.placing = true;
    report.keep(layout)?;
    put_in_place(layout, &snapshot.path)?;
    conclude(layout, &report, faults)
}

/// The same with an empty database. The snapshots stay.
fn start_empty(layout: &Layout, plan: &Plan<'_>, faults: &Faults) -> Result<bool, EngineError> {
    untouched(&layout.main(), plan.judged)?;
    let mut report = Report::begin(layout, plan)?;
    clear_the_place(layout, &mut report, plan.judged, faults)?;
    report.record.restored_from_ms = None;
    report.record.at_ms = files::now_ms();
    report.placing = true;
    report.keep(layout)?;
    container::create(layout)?;
    conclude(layout, &report, faults)
}

/// Write down what will be done, and move away what is there, or delete it if
/// that was chosen or nothing may be kept. Then what an earlier attempt of this
/// recovery has moved aside goes as well. Only what was `judged` is touched: if
/// another file has the name by now, that one stays, and this fails.
fn clear_the_place(
    layout: &Layout,
    report: &mut Report,
    judged: Option<Sight>,
    faults: &Faults,
) -> Result<(), EngineError> {
    let main = &layout.main();
    // The rows of a snapshot may name some of them.
    // Without the setting a directory of that name is not the store's.
    let contents_too =
        layout.with_contents && report.record.chosen != Some(Request::RestoreSnapshot);
    let delete = deletes_now(report.told, layout.copies, report.record.chosen);
    // Some of them may have been deleted before the person changed his mind, or
    // moved by somebody who was killed before he could say so.
    let mut aside = files::only_present(&report.record.moved_aside)?;
    add_new(&mut aside, &files::half_moved(main)?);
    report.record.moved_aside = aside;
    let done = report.has_deleted(layout)?;
    let there = !report.record.moved_aside.is_empty() || files::anything(main, contents_too)?;
    report.record.deleted = done || (delete && there);
    report.keep(layout)?;
    faults.fail(Fault::RecoveryPanicsAtTheStart)?;
    untouched(main, judged)?;
    faults.replace(Fault::ReplaceWhileReplacing, main)?;
    let Some(stamp) = files::take(main, judged.map(|judged| judged.mark), faults)? else {
        report.record.deleted = done;
        report.keep(layout)?;
        return Err(EngineError::Other(REPLACED.into()));
    };
    if delete {
        files::delete_taken(main, stamp, contents_too, faults)?;
        files::delete_foreign_logs(layout)?;
        for path in &report.record.moved_aside {
            files::remove_member(path)?;
        }
        report.record.moved_aside.clear();
        return faults.fail(Fault::RecoveryPanicsHalfway);
    }
    files::move_rest(main, stamp, contents_too, faults, |moved| {
        add_new(&mut report.record.moved_aside, moved);
        report.keep(layout)
    })?;
    // Whoever began may have been killed before it had said what it moved.
    for path in files::interrupted_moves(layout)? {
        reject_snapshot(layout, report, &path)?;
    }
    faults.fail(Fault::RecoveryPanicsHalfway)
}

/// Move a bad snapshot aside, and say so in the report.
fn reject_snapshot(layout: &Layout, report: &mut Report, snapshot: &Path) -> io::Result<()> {
    files::move_aside(snapshot, false, &Faults::default(), |moved| {
        add_new(&mut report.record.bad_snapshots, moved);
        report.keep(layout)
    })
}

fn add_new(known: &mut Vec<PathBuf>, more: &[PathBuf]) {
    for path in more {
        if !known.contains(path) {
            known.push(path.clone());
        }
    }
}

fn conclude(layout: &Layout, report: &Report, faults: &Faults) -> Result<bool, EngineError> {
    faults.fail(Fault::RecoveryPanicsAtTheEnd)?;
    tracing::warn!(record = ?report.record, "the database was replaced");
    Report::finish(layout)?;
    Ok(true)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn layout(root: &Path) -> Layout {
        Layout {
            directory: root.to_owned(),
            only: Some("alpha"),
            copies: Copies::Snapshots,
            with_contents: false,
        }
    }

    /// A backup is copied over a damaged database, and the log of the old one is removed just
    /// after the store has looked and before it writes down what it asks. The log is not missing:
    /// it was that of the old database.
    #[test]
    fn a_log_that_goes_before_the_question_is_noted_is_not_missed() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = layout(root.path());
        let now = || Mark::of(&layout.main()).ok_or(io::ErrorKind::NotFound);
        let write = |path: &Path, text: &str| {
            std::fs::write(path, text)?;
            files::private_file(path, Create::IfMissing).map(drop)
        };
        write(&layout.main(), "damaged")?;
        write(&layout.log(), "its log")?;
        let known = [
            ("file", now()?.identity.to_string()),
            ("log", Identity::of(&layout.log())?.to_string()),
        ];
        files::write_record(&layout.engine(), &known)?;
        note_question(&layout, Some(now()?))?;

        write(&layout.main(), "a longer backup")?;
        let log = log_of(&layout, now()?)?;
        assert!(matches!(log, LogBeside::Strange { .. }));
        std::fs::remove_file(layout.log())?;
        note_question(&layout, Some(now()?))?;
        assert!(matches!(log_of(&layout, now()?)?, LogBeside::Fits));
        Ok(())
    }

    /// A question of an earlier version does not say what was in the database. If that looks
    /// different by now, its log is not read, but nobody knows that the database it belonged to
    /// is gone, so it is not deleted either.
    #[test]
    fn a_database_that_may_be_the_same_is_not_called_gone() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = layout(root.path());
        let (main, log) = (layout.main(), layout.log());
        for path in [&main, &log] {
            std::fs::write(path, "something")?;
            files::private_file(path, Create::IfMissing)?;
        }
        let now = || Mark::of(&main).ok_or(io::ErrorKind::NotFound);
        let known = [("file", now()?.identity), ("log", Identity::of(&log)?)];
        let known = known.map(|(name, file)| (name, file.to_string()));
        files::write_record(&layout.engine(), &known)?;
        let asked = [
            ("file", now()?.to_string()),
            (
                "log",
                Mark::of(&log).ok_or(io::ErrorKind::NotFound)?.to_string(),
            ),
        ];
        files::write_record(&layout.asked(), &asked)?;
        // As long as the one before.
        std::fs::write(&main, "different")?;
        let found = log_of(&layout, now()?)?;
        assert!(matches!(found, LogBeside::Strange { gone: false, .. }));
        Ok(())
    }

    /// What was chosen and moved is known even if the clock was not.
    #[test]
    fn a_report_without_a_clock_is_a_report() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = layout(root.path());
        let report = Report {
            record: RecoveryRecord {
                chosen: Some(Request::StartEmpty),
                ..RecoveryRecord::default()
            },
            about: Some(Mark::of(root.path())),
            told: Some(false),
            answers: Some(Diagnosis::ForeignLog),
            ..Report::default()
        };
        report.keep(&layout)?;
        assert_eq!(Report::read(&layout)?, Some(report));
        Ok(())
    }

    /// If the report cannot be read now, it is not taken for an empty one.
    #[test]
    fn a_report_that_cannot_be_read_is_kept() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = layout(root.path());
        let report = Report {
            placing: true,
            ..Report::default()
        };
        report.keep(&layout)?;
        let mode =
            |mode| fs::set_permissions(layout.recovering(), fs::Permissions::from_mode(mode));
        mode(0o000)?;
        let finished = Report::finish(&layout);
        assert!(files::present(&layout.recovering())?, "it was deleted");
        assert!(finished.is_err());
        mode(0o600)?;
        Report::finish(&layout)?;
        assert_eq!(RecoveryRecord::read(&layout), Some(report.record));
        Ok(())
    }
}
