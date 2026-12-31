//! The daemon's database: the namespace `app` of the project store.
//!
//! The daemon runs with or without it. Whoever wants to read or write asks for it each
//! time and says what happens when it is not there. What is wrong with it, and a
//! person's answer, go over the socket as `shelllist_daemon_core::persistence`.
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use shelllist_daemon_core::persistence::{
    Choice, Choose, Persistence, Problem, Question, Recovery, State,
};
use store::{
    Broken, Namespace, NotDone, Overflow, ReadError, Ready, Registration, Request, Row, Statement,
    Store, StoreConfig, TableLimit, Unavailable, Waiting, Why, WriteError, Written,
};
use tokio::sync::watch;

const NAMESPACE: &str = "app";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// What one transaction carries at most, unless a single row is larger. The store takes
/// 32 MiB, but a transaction has 4 s, and nothing else is written meanwhile.
pub(crate) const BATCH_BYTES: usize = 2 << 20;

/// The tables of the daemon. A released migration is never edited: add another.
pub fn registration() -> Registration {
    // Rows of these are counted before every commit, so they are small tables. Those with
    // one row say so themselves.
    let bounded = |table| TableLimit::RefuseBeyond {
        table,
        max_rows: 100_000,
    };
    let aging = |table, order_by, days| TableLimit::KeepNewest {
        table,
        order_by,
        max_rows: 1_000_000,
        max_age: Some(DAY * days),
    };
    Registration::new(NAMESPACE, "she3list.app", Overflow::Refuse)
        .migration(include_str!("persistence/1-first.sql"))
        .limit(bounded("app__preferences"))
        .limit(bounded("app__applications"))
        .limit(bounded("app__catalog"))
        .limit(bounded("app__worker_observation"))
        .limit(aging("app__resource_points", "timestamp_ms", 1))
        .limit(aging("app__cursor_epochs", "last_ms", 1))
        .limit(aging("app__energy_points", "timestamp_ms", 7))
        .large_writes()
}

/// Access to the database, for as long as the daemon runs.
pub(crate) struct Storage {
    store: Option<Store>,
    namespace: Option<Namespace>,
    /// Goes up when what is in the database may not be what was read from it.
    generation: AtomicU64,
    /// Which changes of state [`Self::generation`] has counted.
    counted: Mutex<Option<watch::Receiver<u64>>>,
    /// How long each write took, for the measurements.
    #[cfg(test)]
    times: Mutex<Vec<Duration>>,
    /// A fault that strikes after so many writes.
    #[cfg(test)]
    armed: Mutex<Option<(u32, testing::Fault, testing::Faults)>>,
}

impl Storage {
    /// Never waits and never fails. Without a configuration there is no database.
    pub(crate) fn start(config: Option<StoreConfig>) -> Arc<Self> {
        let store = config.map(|config| Store::start(config, vec![registration()]));
        let namespace = store.as_ref().map(|store| store.namespace(NAMESPACE));
        Arc::new(Self {
            counted: Mutex::new(namespace.as_ref().and_then(Namespace::changes)),
            namespace,
            store,
            generation: AtomicU64::new(1),
            #[cfg(test)]
            times: Mutex::default(),
            #[cfg(test)]
            armed: Mutex::default(),
        })
    }

    /// Whoever keeps something in memory that is also in the database reads it again
    /// when this number is another one.
    ///
    /// The store can take up another file without being asked, and be ready again before
    /// anybody looks. But it cannot do so without a change of state, and the receiver keeps
    /// those. So this counts also what nobody saw, and some changes that brought nothing new.
    pub(crate) fn generation(&self) -> u64 {
        let mut counted = self.counted.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(changes) = &mut *counted
            && changes.has_changed().unwrap_or(false)
        {
            changes.mark_unchanged();
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn ready(&self) -> Result<Ready, Unavailable> {
        match &self.namespace {
            Some(namespace) => namespace.ready(),
            None => Err(Unavailable {
                why: Why::NotRegistered,
                detail: "there is no state directory to keep it in".into(),
            }),
        }
    }

    /// Wait while the database is being opened, but no longer than `limit`: at the start,
    /// where an ordinary opening takes a moment, and at the end, where a write with an
    /// unknown outcome may have closed it.
    pub(crate) async fn opened(&self, limit: Duration) {
        self.unfence();
        let Some(mut changes) = self.changes() else {
            return;
        };
        let opening = async {
            loop {
                changes.borrow_and_update();
                let error = self.ready().err();
                if !error.is_some_and(|error| comes_soon(&error))
                    || changes.changed().await.is_err()
                {
                    return;
                }
            }
        };
        let _ = tokio::time::timeout(limit, opening).await;
    }

    /// Store all of it or nothing. If nobody can say which, the database is opened again
    /// and [`Self::generation`] has gone up.
    pub(crate) async fn write(&self, statements: Vec<Statement>) -> Result<Written, WriteError> {
        let ready = self.ready()?;
        // Whoever stops waiting does not hear of an uncertain write. The next one who asks
        // is told that the namespace is fenced, and the caretaker opens it again.
        #[cfg(test)]
        self.strike_in_its_turn();
        #[cfg(test)]
        let began = std::time::Instant::now();
        let result = ready.write(statements).await;
        #[cfg(test)]
        self.times.lock().unwrap().push(began.elapsed());
        if let Err(WriteError::Uncertain(why)) = &result {
            tracing::warn!(%why, "nobody knows whether a write was stored; reading again");
            self.reopen();
        }
        result
    }

    pub(crate) async fn read(
        &self,
        statements: Vec<Statement>,
    ) -> Result<Vec<Vec<Row>>, ReadError> {
        self.ready()?.query_all(statements).await
    }

    fn reopen(&self) {
        if let Some(namespace) = &self.namespace {
            namespace.reopen();
        }
    }

    /// Open the database again after a write that nobody waited for had an unknown end.
    pub(crate) fn unfence(&self) {
        if self.ready().is_err_and(|error| error.why == Why::Fenced) {
            self.reopen();
        }
    }

    pub(crate) fn changes(&self) -> Option<watch::Receiver<u64>> {
        self.namespace.as_ref()?.changes()
    }

    /// The state as it goes over the socket.
    pub(crate) fn state(&self) -> Persistence {
        let last_recovery = self.last_recovery();
        let Err(error) = self.ready() else {
            return Persistence::ready(last_recovery);
        };
        let broken = self.namespace.as_ref().and_then(Namespace::broken);
        let question = broken.filter(|_| error.why == Why::Waiting(Waiting::Choice));
        Persistence {
            state: if question.is_some() {
                State::Broken
            } else {
                State::Without
            },
            detail: reason(&error),
            retrying: match (&question, error.why) {
                (Some(broken), _) => broken.problem == store::Problem::Unclear,
                (None, why) => matches!(why, Why::Waiting(_) | Why::Fenced),
            },
            question: question.as_ref().map(ask),
            last_recovery,
        }
    }

    fn last_recovery(&self) -> Option<Recovery> {
        let health = self.store.as_ref()?.health();
        let record = health.files.into_iter().find_map(|it| it.last_recovery)?;
        let text = |path: &PathBuf| path.to_string_lossy().into_owned();
        Some(Recovery {
            at_ms: record.at_ms,
            reason: record.reason,
            restored_from_ms: record.restored_from_ms,
            last_write_ms: record.last_write_ms,
            kept: if record.deleted {
                Vec::new()
            } else {
                record.moved_aside.iter().map(text).collect()
            },
        })
    }

    /// Carry out what a person chose. The work goes on if the caller goes away.
    pub(crate) async fn choose(&self, answer: Choose) -> Result<(), NotDone> {
        let namespace = self.namespace.clone();
        let Some(namespace) = namespace else {
            return Err(self.ready().err().map_or(NotDone::NotBroken, NotDone::from));
        };
        let request = match answer.choice {
            Choice::RestoreSnapshot => Request::RestoreSnapshot,
            Choice::StartEmpty => Request::StartEmpty,
            Choice::TryAgain => Request::TryAgain,
        };
        namespace.recover(answer.question, request).await
    }

    /// Finish what is queued and close the database.
    pub(crate) async fn shutdown(&self, limit: Duration) {
        if let Some(store) = self.store.clone()
            && !store.shutdown(limit).await
        {
            tracing::warn!("the database was not closed in time");
        }
    }
}

/// Whether it is only being opened, or checked and then opened: nothing to tell anybody
/// about.
pub(crate) fn comes_soon(error: &Unavailable) -> bool {
    matches!(
        error.why,
        Why::Waiting(Waiting::Opening | Waiting::Reopening | Waiting::Recovery) | Why::Fenced
    )
}

/// Why there is no database now, for a person to read.
pub(crate) fn reason(error: &Unavailable) -> String {
    match error.why {
        Why::Waiting(Waiting::Opening) if error.detail.is_empty() => {
            "the database is being opened".into()
        }
        why if error.detail.is_empty() => format!("the database is not in use: {why:?}"),
        _ => error.detail.clone(),
    }
}

fn ask(broken: &Broken) -> Question {
    let offered = [
        (Request::RestoreSnapshot, Choice::RestoreSnapshot),
        (Request::StartEmpty, Choice::StartEmpty),
        (Request::TryAgain, Choice::TryAgain),
    ];
    Question {
        id: broken.found_ms,
        problem: match broken.problem {
            store::Problem::Missing => Problem::Missing,
            store::Problem::Damaged => Problem::Damaged,
            store::Problem::Unclear => Problem::Unclear,
            store::Problem::OtherEngine => Problem::OtherEngine,
        },
        detail: broken.detail.clone(),
        last_write_ms: broken.last_write_ms,
        snapshot_ms: broken.snapshot_ms,
        bad_snapshots: broken.bad_snapshots.try_into().unwrap_or(u32::MAX),
        deletes: broken.deletes,
        choices: offered
            .into_iter()
            .filter(|(request, _)| broken.offers(*request))
            .map(|(_, choice)| choice)
            .collect(),
    }
}

/// The number a table keeps of a text, to see whether a new one is another.
pub(crate) fn fingerprint(text: &str) -> i64 {
    crate::metrics::revision(text).cast_signed()
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    pub(crate) use store::testing::{Fault, Faults};

    /// A database in a directory of its own, that fails on demand.
    pub(crate) struct Fixture {
        pub(crate) storage: Arc<Storage>,
        pub(crate) faults: Faults,
        pub(crate) directory: Arc<tempfile::TempDir>,
    }

    /// Long enough for an unoptimised engine on a busy computer.
    pub(crate) const LONG: Duration = Duration::from_secs(60);

    pub(crate) fn config(directory: &std::path::Path) -> StoreConfig {
        let mut config = store::testing::quick_config(directory);
        config.read_limit = LONG;
        config
    }

    impl Storage {
        pub(crate) async fn snapshot(&self) {
            let store = self.store.as_ref().unwrap();
            store.snapshot().await.result.unwrap();
        }

        pub(super) fn strike_in_its_turn(&self) {
            let mut armed = self.armed.lock().unwrap();
            match &mut *armed {
                Some((0, fault, faults)) => {
                    faults.once(*fault);
                    *armed = None;
                }
                Some((writes, ..)) => *writes -= 1,
                None => {}
            }
        }

        /// Say how long the writes since the last call took, and forget them.
        pub(crate) fn print_times(&self, what: &str) {
            let mut times = std::mem::take(&mut *self.times.lock().unwrap());
            times.sort();
            println!(
                "{what}: {} transactions, {:?} together, median {:?}, longest {:?}",
                times.len(),
                times.iter().sum::<Duration>(),
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }

    impl Fixture {
        pub(crate) async fn new() -> Self {
            Self::again(Arc::new(tempfile::tempdir().unwrap())).await
        }

        /// The same directory after a restart.
        pub(crate) async fn again(directory: Arc<tempfile::TempDir>) -> Self {
            let fixture = Self::with(directory, Faults::default());
            fixture.ready().await;
            fixture
        }

        pub(crate) fn with(directory: Arc<tempfile::TempDir>, faults: Faults) -> Self {
            let config = config(directory.path()).with_faults(&faults);
            Self {
                storage: Storage::start(Some(config)),
                faults,
                directory,
            }
        }

        /// Let so many more writes succeed, and then this happen.
        pub(crate) fn strike_after(&self, writes: u32, fault: Fault) {
            *self.storage.armed.lock().unwrap() = Some((writes, fault, self.faults.clone()));
        }

        pub(crate) async fn ready(&self) {
            let namespace = self.storage.namespace.as_ref().unwrap();
            namespace.ready_within(LONG).await.unwrap();
        }

        pub(crate) async fn sql(&self, sql: &'static str) -> Vec<Row> {
            let mut rows = self.storage.read(vec![store::sql!(sql)]).await.unwrap();
            rows.pop().unwrap()
        }

        pub(crate) async fn put(&self, sql: &'static str) {
            self.storage.write(vec![store::sql!(sql)]).await.unwrap();
        }

        /// What the store has counted since it was started.
        pub(crate) fn counts(&self) -> store::Counts {
            self.storage.store.as_ref().unwrap().health().namespaces[0].counts
        }

        /// Damage the database, and choose as a person does who wants to begin again.
        pub(crate) async fn start_empty(&self) {
            let file = self.directory.path().join("she3list.app.db");
            let garbage = self.directory.path().join("garbage");
            std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
            std::fs::rename(&garbage, &file).unwrap();
            let mut changes = self.storage.changes().unwrap();
            let asked = async {
                loop {
                    changes.borrow_and_update();
                    if let Some(question) = self.storage.state().question {
                        return question.id;
                    }
                    changes.changed().await.unwrap();
                }
            };
            let question = tokio::time::timeout(LONG, asked).await.unwrap();
            let choice = Choice::StartEmpty;
            let answer = Choose { question, choice };
            self.storage.choose(answer).await.unwrap();
        }

        /// Close the database, as a restart does, and give the directory back.
        pub(crate) async fn close(self) -> Arc<tempfile::TempDir> {
            self.storage.shutdown(LONG).await;
            self.directory
        }
    }
}
