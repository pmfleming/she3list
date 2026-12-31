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
    Limits, Overflow, ReadError, ReadOnly, Reader, Ready, Registration, Row, Statement, Store,
    StoreConfig, TableLimit, WriteError, sql,
};

/// How long a write may wait for the file before it is reported.
pub const BUSY_WAIT: Duration = Duration::from_secs(4);
const TRANSACTION_LIMIT: Duration = Duration::from_secs(1);

fn forever(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub fn config(directory: &Path) -> StoreConfig {
    let mut config = StoreConfig::new(directory);
    config.busy_wait = BUSY_WAIT;
    config.retry = Duration::from_millis(100);
    config.poll = Duration::from_millis(200);
    config.snapshot_interval = Some(Duration::from_secs(2));
    config.snapshots_kept = 3;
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
    let mut next = ledger.next_transaction();
    while !ledger.stop_requested() {
        let ready = match namespace.ready_within(Duration::from_secs(60)).await {
            Ok(ready) => ready,
            Err(error) => return Err(format!("never available: {error}")),
        };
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
            check_other(&readers[other], other, seen, ledger).await?;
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
    seen: &mut i64,
    ledger: &mut Ledger,
) -> Result<(), String> {
    let (head, body) = tables(other);
    let query = sql!(format!(
        "SELECT h.tx, h.rows, b.part, b.payload FROM {head} h LEFT JOIN {body} b ON b.tx=h.tx \
         WHERE h.tx > (SELECT max(tx) FROM {head}) - 3 ORDER BY h.tx, b.part"
    ));
    let rows = match reader.query(query).await {
        Ok(rows) => rows,
        Err(ReadError::NoSuchNamespace(_)) => return Ok(()),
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
pub fn hold(directory: &Path) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let mut registration = registration(0);
        registration.transaction_limit = Duration::from_secs(600);
        let store = Store::start(config(directory), vec![registration]);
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
pub fn commit(directory: &Path, tx: i64) {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let store = Store::start(config(directory), vec![registration(0)]);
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

/// Start the store without namespaces, use it, and end it completely.
pub fn with_store<T>(directory: &Path, body: impl FnOnce(&Store) -> T) -> T {
    let store = Store::start(config(directory), Vec::new());
    let result = body(&store);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime");
    assert!(
        runtime.block_on(store.shutdown(Duration::from_secs(30))),
        "the store did not end"
    );
    result
}
