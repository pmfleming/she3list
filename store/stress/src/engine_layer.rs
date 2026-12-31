//! The workload on the bare engine, without the `store` crate, so a failure can
//! be blamed on the right layer.
use crate::ledger::{Ledger, Rng, payload, payload_ok, tables};
use std::{
    fs::File,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use turso::core::{
    Connection, Database, DatabaseOpts, LimboError, OpenFlags, OpenOptions, SqliteDialect,
    StepResult, UnixIO, Value,
};

/// A write lock outside the engine, polled like the store's own locks.
struct Guard(Option<File>);

struct Held<'a>(Option<&'a File>);

impl Guard {
    fn new(path: &Path, wanted: bool) -> Outcome<Self> {
        if !wanted {
            return Ok(Self(None));
        }
        File::create(path.with_extension("guard"))
            .map(|file| Self(Some(file)))
            .map_err(text)
    }
    fn lock(&self) -> Outcome<Held<'_>> {
        if let Some(file) = &self.0 {
            file.lock().map_err(text)?;
        }
        Ok(Held(self.0.as_ref()))
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(file) = self.0 {
            let _ = file.unlock();
        }
    }
}

pub type Outcome<T> = Result<T, String>;

pub fn open(path: &Path, multiprocess: bool) -> Outcome<Arc<Database>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let opened = Database::open(
            Arc::new(UnixIO::new().map_err(text)?),
            path.to_str().ok_or("path")?,
            OpenOptions::new(Arc::new(SqliteDialect))
                .flags(OpenFlags::default())
                .db_opts(DatabaseOpts::new().with_multiprocess_wal(multiprocess)),
        );
        match opened {
            // Two concurrent opens probe each other's lock and one loses.
            Err(LimboError::LockingError(_)) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            other => return other.map_err(text),
        }
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Run one statement to the end. Busy is reported as `Err("BUSY")`.
pub fn run(connection: &Arc<Connection>, sql: &str, values: &[Value]) -> Outcome<Vec<Vec<Value>>> {
    let mut statement = connection.prepare(sql).map_err(text)?;
    for (index, value) in values.iter().enumerate() {
        statement
            .bind_at((index + 1).try_into().map_err(text)?, value.clone())
            .map_err(text)?;
    }
    let mut rows = Vec::new();
    loop {
        match statement.step().map_err(text)? {
            StepResult::Row => {
                let row = statement.row().ok_or("no row")?;
                rows.push(row.get_values().cloned().collect());
            }
            StepResult::Done => return Ok(rows),
            StepResult::Busy => return Err("BUSY".into()),
            StepResult::Interrupt => return Err("INTERRUPT".into()),
            StepResult::Sleep { duration } => std::thread::sleep(duration),
            StepResult::IO | StepResult::Yield => statement._io().step().map_err(text)?,
        }
    }
}

pub fn integer(connection: &Arc<Connection>, sql: &str) -> Outcome<i64> {
    match run(connection, sql, &[])?
        .first()
        .and_then(|row| row.first())
    {
        Some(value) => value
            .as_int()
            .ok_or_else(|| format!("not an integer: {value:?}")),
        None => Err("no row".into()),
    }
}

pub struct Settings {
    /// `PRAGMA synchronous`.
    pub sync: String,
    /// Take a lock of our own around every write transaction and every open.
    pub guard: bool,
    pub worker: usize,
    pub workers: usize,
    pub seed: u64,
    pub rows: i64,
}

/// Write until killed or told to stop. Every line of the ledger survives SIGKILL.
pub fn work(path: &Path, ledger: &mut Ledger, settings: &Settings) -> Outcome<()> {
    let mut rng = Rng::new(settings.seed);
    let (head, body) = tables(settings.worker);
    let guard = Guard::new(path, settings.guard)?;
    let held = guard.lock()?;
    let database = open(path, true)?;
    let connection = database.connect().map_err(text)?;
    connection.set_busy_timeout(Duration::from_secs(10));
    run(
        &connection,
        &format!("PRAGMA synchronous={}", settings.sync),
        &[],
    )?;
    let reader = database.connect().map_err(text)?;
    reader.set_busy_timeout(Duration::from_secs(10));
    for sql in [
        format!(
            "CREATE TABLE IF NOT EXISTS {head}(tx INTEGER PRIMARY KEY, rows INTEGER NOT NULL) STRICT"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {body}(id INTEGER PRIMARY KEY, tx INTEGER NOT NULL, part INTEGER NOT NULL, payload TEXT NOT NULL) STRICT"
        ),
        format!("CREATE INDEX IF NOT EXISTS {body}_tx ON {body}(tx)"),
    ] {
        run(&connection, &sql, &[])?;
    }
    drop(held);
    let mut next = ledger.next_transaction();
    let mut seen = vec![0_i64; settings.workers];
    while !ledger.stop_requested() {
        let started = Instant::now();
        let held = guard.lock()?;
        match run(&connection, "BEGIN IMMEDIATE", &[]) {
            Ok(_) => {}
            Err(error) if error == "BUSY" => {
                ledger.note("busy", next);
                continue;
            }
            Err(error) => return Err(format!("begin: {error}")),
        }
        ledger.waited(started.elapsed());
        let parts = 1 + rng.below(settings.rows as u64) as i64;
        for part in 0..parts {
            run(
                &connection,
                &format!("INSERT INTO {body}(tx,part,payload) VALUES (?1,?2,?3)"),
                &[
                    Value::from_i64(next),
                    Value::from_i64(part),
                    Value::build_text(payload(settings.worker, next, part)),
                ],
            )
            .map_err(|error| format!("insert body: {error}"))?;
        }
        run(
            &connection,
            &format!("INSERT INTO {head}(tx,rows) VALUES (?1,?2)"),
            &[Value::from_i64(next), Value::from_i64(parts)],
        )
        .map_err(|error| format!("insert head: {error}"))?;
        // Old transactions are deleted whole, so pages are freed and reused.
        if next % 16 == 0 {
            let cut = Value::from_i64(next - ledger.keep());
            run(
                &connection,
                &format!("DELETE FROM {body} WHERE tx < ?1"),
                std::slice::from_ref(&cut),
            )?;
            run(
                &connection,
                &format!("DELETE FROM {head} WHERE tx < ?1"),
                &[cut],
            )?;
        }
        if rng.below(8) == 0 {
            run(&connection, "ROLLBACK", &[]).map_err(|error| format!("rollback: {error}"))?;
            ledger.note("rolledback", next);
        } else {
            ledger.committing(next);
            run(&connection, "COMMIT", &[]).map_err(|error| format!("commit: {error}"))?;
            ledger.committed(next);
        }
        drop(held);
        next += 1;
        if next % 3 == 0 {
            let other = rng.below(settings.workers as u64) as usize;
            check_other(&reader, other, &mut seen[other], ledger)?;
        }
    }
    Ok(())
}

/// Another worker's transactions must be seen whole, intact and never going back.
fn check_other(
    reader: &Arc<Connection>,
    other: usize,
    seen: &mut i64,
    ledger: &mut Ledger,
) -> Outcome<()> {
    let (head, body) = tables(other);
    let result = run(
        reader,
        &format!(
            "SELECT h.tx, h.rows, b.part, b.payload FROM {head} h LEFT JOIN {body} b ON b.tx=h.tx \
             WHERE h.tx > (SELECT max(tx) FROM {head}) - 3 ORDER BY h.tx, b.part"
        ),
        &[],
    );
    let rows = match result {
        Ok(rows) => rows,
        Err(error) if error.contains("no such table") => return Ok(()),
        Err(error) if error == "BUSY" => {
            ledger.note("read-busy", 0);
            return Ok(());
        }
        Err(error) => return Err(format!("read of worker {other}: {error}")),
    };
    let mut counts: Vec<(i64, i64, i64)> = Vec::new();
    for row in &rows {
        let (Some(tx), Some(wanted)) = (row[0].as_int(), row[1].as_int()) else {
            return Err(format!("read of worker {other}: malformed head {row:?}"));
        };
        let (Some(part), Value::Text(found)) = (row[2].as_int(), &row[3]) else {
            return Err(format!(
                "read of worker {other}: transaction {tx} has no body"
            ));
        };
        if !payload_ok(other, tx, part, found.as_str()) {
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
