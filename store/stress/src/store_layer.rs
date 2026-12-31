//! The same workload through the `store` crate: migrations, queues, retention,
//! snapshots and recovery all run while the processes are killed and stopped.
use crate::{
    engine_layer::Settings,
    ledger::{Ledger, Rng, payload, payload_ok, tables},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use store::{
    Copies, Files, Limits, Namespace, Overflow, Problem, ReadError, ReadOnly, Reader, Ready,
    Registration, Request, Row, Statement, Store, StoreConfig, TableLimit, Waiting, Why,
    WriteError, sql,
};

/// How long a write may wait for the file before it is reported.
pub const BUSY_WAIT: Duration = Duration::from_secs(4);
const TRANSACTION_LIMIT: Duration = Duration::from_secs(1);

fn forever(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub fn config(directory: &Path, files: Files) -> StoreConfig {
    let mut config = StoreConfig::new(directory);
    config.busy_wait = BUSY_WAIT;
    config.retry = Duration::from_millis(100);
    config.poll = Duration::from_millis(200);
    config.snapshot_interval = Some(Duration::from_secs(2));
    config.snapshots_kept = 3;
    config.files = files;
    config
}

pub fn registration(worker: usize) -> Registration {
    let (head, body) = tables(worker);
    let create = format!(
        "CREATE TABLE {head}(tx INTEGER PRIMARY KEY, rows INTEGER NOT NULL) STRICT;
         CREATE TABLE {body}(id INTEGER PRIMARY KEY, tx INTEGER NOT NULL, part INTEGER NOT NULL, payload TEXT NOT NULL) STRICT;
         CREATE INDEX {body}_tx ON {body}(tx);"
    );
    let cap = |table: String| TableLimit::RefuseBeyond {
        table: forever(table),
        max_rows: 1_000_000,
    };
    let name = forever(format!("w{worker}"));
    let mut registration = Registration::new(name, name, Overflow::Refuse)
        .migration(forever(create))
        .limit(cap(head))
        .limit(cap(body));
    registration.transaction_limit = TRANSACTION_LIMIT;
    registration.queue = Limits {
        jobs: 64,
        bytes: 16 << 20,
    };
    registration
}

/// Play the person who sees that a database cannot be opened: hesitate now and
/// then, press the button twice, and take the snapshot if there is one. A file
/// that nobody found damaged is not given up.
pub async fn attend(namespace: Namespace, seed: u64) {
    let mut rng = Rng::new(seed);
    loop {
        if let Some(found) = namespace.broken()
            && matches!(found.problem, Problem::Missing | Problem::Damaged)
        {
            if rng.below(4) == 0 {
                let _ = namespace.recover(found.found_ms, Request::TryAgain).await;
            }
            let request = match found.snapshot_ms {
                Some(_) => Request::RestoreSnapshot,
                None => Request::StartEmpty,
            };
            let press = || namespace.recover(found.found_ms, request);
            let _ = tokio::join!(press(), press());
        }
        tokio::time::sleep(Duration::from_millis(1 + rng.below(10))).await;
    }
}

/// Answer every question with the same request, say when the database is open,
/// and keep the store until killed.
pub fn choose(directory: &Path, files: Files, request: Request, copies: Copies) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut config = config(directory, files);
        config.snapshot_interval = None;
        config.poll = Duration::from_millis(20);
        let store = Store::start(config, vec![registration(0).copies(copies)]);
        let namespace = store.namespace("w0");
        while namespace.ready().is_err() {
            if let Some(found) = namespace.broken() {
                let _ = namespace.recover(found.found_ms, request).await;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        println!("ready");
        tokio::time::sleep(Duration::from_secs(600)).await;
    });
}

/// Wait until this process has its namespace, and return the number of its next
/// transaction. `None`: it was told to stop while another copy still had it.
pub async fn first_turn(
    store: &Store,
    name: &str,
    ledger: &mut Ledger,
) -> Result<Option<i64>, String> {
    let namespace = store.namespace(name);
    let mut patience = Instant::now() + Duration::from_secs(60);
    loop {
        match namespace.ready_within(Duration::from_millis(200)).await {
            Ok(_) => break,
            Err(_) if ledger.stop_requested() => return Ok(None),
            Err(error) if error.why == Why::Waiting(Waiting::OwnedElsewhere) => {
                patience = Instant::now() + Duration::from_secs(60);
            }
            Err(error) if Instant::now() > patience => {
                return Err(format!("never available: {error}"));
            }
            Err(_) => {}
        }
    }
    if let Some(last) = own_recovery(store, name) {
        ledger.recovered(last.restored_from_ms, last.at_ms);
    }
    Ok(Some(ledger.next_transaction()))
}

/// The latest recovery of the file that holds this namespace.
fn own_recovery(store: &Store, name: &str) -> Option<store::RecoveryRecord> {
    let own = format!("she3list.{name}.db");
    let files = store.health().files;
    let own = files.iter().find(|file| file.path.ends_with(&own));
    own.or(files.first())?.last_recovery.clone()
}

/// Run until killed or told to stop. `damaged` says that the driver destroys
/// the database, so that others may be seen going back to a snapshot.
pub fn work(
    config: StoreConfig,
    ledger: &mut Ledger,
    settings: &Settings,
    damaged: bool,
) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let store = Store::start(config, vec![registration(settings.worker)]);
        let own = store.namespace(&format!("w{}", settings.worker));
        tokio::spawn(attend(own, settings.seed));
        let result = write(&store, ledger, settings, damaged).await;
        let ended = store.shutdown(Duration::from_secs(20)).await;
        result?;
        if ended {
            Ok(())
        } else {
            Err("the store did not shut down".into())
        }
    })
}

async fn write(
    store: &Store,
    ledger: &mut Ledger,
    settings: &Settings,
    damaged: bool,
) -> Result<(), String> {
    let mut rng = Rng::new(settings.seed);
    let shared = store
        .health()
        .files
        .first()
        .is_some_and(|file| file.path.ends_with("she3list.db"));
    let namespace = store.namespace(&format!("w{}", settings.worker));
    let readers: Vec<Reader> = (0..settings.workers)
        .map(|other| {
            let name = forever(format!("w{other}"));
            store.reader(ReadOnly {
                name,
                identity: name,
                versions: 1..=1,
            })
        })
        .collect();
    let mut seen = vec![0_i64; settings.workers];
    let Some(mut next) = first_turn(store, &format!("w{}", settings.worker), ledger).await? else {
        return Ok(());
    };
    while !ledger.stop_requested() {
        let ready = match namespace.ready_within(Duration::from_secs(60)).await {
            Ok(ready) => ready,
            Err(error) => return Err(format!("never available: {error}")),
        };
        if damaged && let Some(last) = own_recovery(store, &format!("w{}", settings.worker)) {
            ledger.recovered(last.restored_from_ms, last.at_ms);
        }
        let parts = 1 + rng.below(settings.rows as u64) as i64;
        let statements = statements(settings.worker, next, parts, ledger.keep());
        let started = Instant::now();
        let interactive = rng.below(3) == 0;
        let outcome = if interactive {
            let undo = rng.below(4) == 0;
            step_by_step(&ready, statements, undo, next, ledger).await
        } else {
            ledger.committing(next);
            ready.write(statements).await.map(|_| true)
        };
        ledger.waited(started.elapsed());
        match outcome {
            Ok(true) => ledger.committed(next),
            Ok(false) => ledger.note("rolledback", next),
            Err(WriteError::Uncertain(_)) => {
                ledger.note("uncertain", next);
                namespace.reopen();
            }
            Err(error) if error.nothing_stored() => {
                // The store promises that it is not there. The judge checks.
                let kind = match error {
                    WriteError::FileBusy => "busy",
                    WriteError::TimedOut => "timedout",
                    WriteError::Unavailable(_) => "unavailable",
                    // Whoever writes to a damaged page is told so.
                    WriteError::Failed(_) if damaged => "failed",
                    other => return Err(format!("write: {other}")),
                };
                ledger.note(kind, next);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Err(error) => return Err(format!("write: {error}")),
        }
        next += 1;
        if next % 3 == 0 {
            let other = rng.below(settings.workers as u64) as usize;
            let seen = if damaged { &mut 0 } else { &mut seen[other] };
            // The layout decides whether another worker's rows can be read.
            let readable = shared || other == settings.worker;
            check_other(&readers[other], other, readable, seen, ledger).await?;
        }
    }
    Ok(())
}

fn statements(worker: usize, tx: i64, parts: i64, keep: i64) -> Vec<Statement> {
    let (head, body) = tables(worker);
    let mut all: Vec<Statement> = (0..parts)
        .map(|part| {
            sql!(
                format!("INSERT INTO {body}(tx,part,payload) VALUES (?1,?2,?3)"),
                tx,
                part,
                payload(worker, tx, part)
            )
        })
        .collect();
    all.push(sql!(
        format!("INSERT INTO {head}(tx,rows) VALUES (?1,?2)"),
        tx,
        parts
    ));
    if tx % 16 == 0 {
        all.push(sql!(format!("DELETE FROM {body} WHERE tx < ?1"), tx - keep));
        all.push(sql!(format!("DELETE FROM {head} WHERE tx < ?1"), tx - keep));
    }
    all
}

/// `Ok(false)` when it was rolled back on purpose.
async fn step_by_step(
    ready: &Ready,
    statements: Vec<Statement>,
    undo: bool,
    tx: i64,
    ledger: &mut Ledger,
) -> Result<bool, WriteError> {
    let mut open = ready.transaction().await?;
    for statement in statements {
        open.execute(statement).await?;
    }
    if undo {
        open.rollback().await?;
        return Ok(false);
    }
    ledger.committing(tx);
    open.commit().await.map(|_| true)
}

async fn check_other(
    reader: &Reader,
    other: usize,
    readable: bool,
    seen: &mut i64,
    ledger: &mut Ledger,
) -> Result<(), String> {
    let (head, body) = tables(other);
    let query = sql!(format!(
        "SELECT h.tx, h.rows, b.part, b.payload FROM {head} h LEFT JOIN {body} b ON b.tx=h.tx \
         WHERE h.tx > (SELECT max(tx) FROM {head}) - 3 ORDER BY h.tx, b.part"
    ));
    let rows = match reader.query(query).await {
        Ok(rows) if readable => rows,
        Err(ReadError::NoSuchNamespace(_)) => return Ok(()),
        // In a layout with a file for each: this is what must happen.
        Err(ReadError::OwnedElsewhere(_)) if !readable => return Ok(()),
        Ok(_) => return Err(format!("worker {other} could be read")),
        Err(ReadError::Unavailable(_) | ReadError::TimedOut) => {
            ledger.note("read-busy", 0);
            return Ok(());
        }
        Err(error) => return Err(format!("read of worker {other}: {error}")),
    };
    let mut counts: Vec<(i64, i64, i64)> = Vec::new();
    for row in &rows {
        let (Some(tx), Some(wanted)) = (row.integer(0), row.integer(1)) else {
            return Err(format!("read of worker {other}: malformed head"));
        };
        let part = |row: &Row| Some((row.integer(2)?, row.text(3)?.to_owned()));
        let Some((part, found)) = part(row) else {
            return Err(format!(
                "read of worker {other}: transaction {tx} has no body"
            ));
        };
        if !payload_ok(other, tx, part, &found) {
            return Err(format!(
                "read of worker {other}: transaction {tx} part {part} damaged"
            ));
        }
        match counts.last_mut() {
            Some(last) if last.0 == tx => last.2 += 1,
            _ => counts.push((tx, wanted, 1)),
        }
    }
    if let Some((tx, wanted, found)) = counts.iter().find(|(_, wanted, found)| wanted != found) {
        return Err(format!(
            "read of worker {other}: transaction {tx} torn, {found} of {wanted}"
        ));
    }
    if let Some((newest, _, _)) = counts.last() {
        if newest < seen {
            return Err(format!(
                "read of worker {other}: went back from {seen} to {newest}"
            ));
        }
        *seen = *newest;
    }
    Ok(())
}

/// Begin a write transaction and stay in it until killed.
pub fn hold(directory: &Path, files: Files) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut registration = registration(0);
        registration.transaction_limit = Duration::from_secs(600);
        let store = Store::start(config(directory, files), vec![registration]);
        let ready = store
            .namespace("w0")
            .ready_within(Duration::from_secs(30))
            .await;
        let mut open = ready.expect("ready").transaction().await.expect("begin");
        for statement in statements(0, 1, 3, 1) {
            open.execute(statement).await.expect("write");
        }
        println!("ready");
        tokio::time::sleep(Duration::from_secs(600)).await;
    });
}

/// Commit one transaction to `w0`, say so, and keep the store open.
pub fn commit(directory: &Path, files: Files, tx: i64) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let store = Store::start(config(directory, files), vec![registration(0)]);
        let namespace = store.namespace("w0");
        let ready = namespace.ready_within(Duration::from_secs(30)).await;
        let statements = statements(0, tx, 3, 1000);
        ready
            .expect("ready")
            .write(statements)
            .await
            .expect("write");
        println!("ready");
        tokio::time::sleep(Duration::from_secs(600)).await;
    });
}

/// Start a store, with somebody to answer for its namespaces, use it, and end
/// it completely.
pub fn with_store<T>(
    config: StoreConfig,
    namespaces: Vec<Registration>,
    body: impl FnOnce(&Store) -> T,
) -> T {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .build()
        .expect("runtime");
    let names: Vec<_> = namespaces.iter().map(|one| one.name).collect();
    let store = Store::start(config, namespaces);
    for name in names {
        runtime.spawn(attend(store.namespace(name), 1));
    }
    let result = body(&store);
    assert!(
        runtime.block_on(store.shutdown(Duration::from_secs(30))),
        "the store did not end"
    );
    result
}
