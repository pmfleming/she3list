//! Compares the database, opened by the bare engine, with the ledgers.
use crate::{
    Layer, Options,
    engine_layer::{integer, open, run},
    ledger::{Claims, payload_ok, read, tables, waits},
    store_layer,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use store::{Files, Store};
use turso::core::{Connection, Value};

/// What a file must contain.
#[derive(Clone, Copy)]
enum Expect {
    /// Every committed transaction, except those committed in the window.
    Everything { lost: Option<(i64, i64)> },
    /// Some earlier state: nothing torn, damaged or never committed.
    Snapshot,
}

/// A file was damaged by the driver.
#[derive(Clone, Copy)]
pub struct Damaged {
    /// For the first time then.
    pub at_ms: i64,
    /// When the newest snapshot was taken that was there before that, if there was one.
    pub snapshot_ms: Option<i64>,
}

pub fn judge(options: &Options, damaged: Option<Damaged>) -> Vec<String> {
    let mut problems = Vec::new();
    let waits = waits(&options.directory, options.workers);
    if let (Some(last), Some(middle)) = (waits.last(), waits.get(waits.len() / 2)) {
        let what = match options.layer {
            Layer::Engine => "write-lock wait",
            Layer::Store => "whole write",
        };
        println!(
            "{what}: n={} p50={middle}us p99={}us max={last}us",
            waits.len(),
            waits[waits.len() * 99 / 100]
        );
    }
    let mut lost = None;
    if options.files == Files::PerNamespace {
        judge_separate(options, damaged, &mut problems);
        return problems;
    }
    if options.layer == Layer::Store {
        // The store must be gone before the bare engine opens the file: that
        // one knows nothing of the store's locks.
        // With a namespace, because only that can answer for a damaged file.
        let namespaces = vec![store_layer::registration(0)];
        let recovery = store_layer::with_store(options.config(), namespaces, |store| {
            wait_for(store);
            store.health().last_recovery
        });
        match (damaged, recovery) {
            (None, None) => {}
            (None, Some(record)) => problems.push(format!("a recovery without damage: {record:?}")),
            (Some(_), None) => problems.push("the damage was never repaired".into()),
            (Some(damaged), Some(record)) => {
                println!(
                    "recovered {} ms after the damage from a snapshot taken {:?} ms before it; reason: {}",
                    record.at_ms - damaged.at_ms,
                    record.restored_from_ms.map(|from| damaged.at_ms - from),
                    record.reason
                );
                problems.extend(too_old(record.restored_from_ms, damaged.snapshot_ms));
                lost = Some((record.restored_from_ms.unwrap_or(i64::MIN), record.at_ms));
            }
        }
    }
    let path = options.database(0);
    let all = 0..options.workers;
    for multiprocess in [true, false] {
        let name = format!("multiprocess={multiprocess}");
        let expect = Expect::Everything { lost };
        let all = all.clone();
        judge_file(
            options,
            all,
            &path,
            multiprocess,
            &name,
            expect,
            &mut problems,
        );
    }
    judge_snapshots(options, all, "she3list-", &mut problems);
    problems
}

/// What is wrong with a recovery although the store reports it itself. If there was a snapshot of
/// `there_ms` when the file was damaged, nothing older may have been restored, and the file may
/// not have begun empty.
fn too_old(restored_from_ms: Option<i64>, there_ms: Option<i64>) -> Option<String> {
    let there_ms = there_ms?;
    match restored_from_ms {
        Some(from) if from >= there_ms => None,
        Some(from) => Some(format!(
            "a snapshot was restored that is {} ms older than one that was there",
            there_ms - from
        )),
        None => Some("the file began empty although there was a snapshot".into()),
    }
}

fn wait_for(store: &Store) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !store.health().open && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Every worker has a file of its own, and only damage to that one may have
/// cost it anything.
fn judge_separate(options: &Options, damaged: Option<Damaged>, problems: &mut Vec<String>) {
    let config = options.config();
    let namespaces = (0..options.workers)
        .map(store_layer::registration)
        .collect();
    let files = store_layer::with_store(config, namespaces, |store| {
        wait_for(store);
        store.health().files
    });
    for (worker, file) in files.iter().enumerate() {
        let hurt = damaged.filter(|_| worker == 0);
        match (&file.last_recovery, hurt) {
            (Some(record), Some(damaged)) => {
                println!(
                    "recovered from the snapshot of {:?}; reason: {}",
                    record.restored_from_ms, record.reason
                );
                problems.extend(too_old(record.restored_from_ms, damaged.snapshot_ms));
            }
            (None, Some(_)) => problems.push("the damage was never repaired".into()),
            (Some(record), None) => problems.push(format!("a recovery without damage: {record:?}")),
            (None, None) => {}
        }
        if !file.open {
            problems.push(format!("worker {worker} cannot be opened: {}", file.detail));
        }
        // A worker that was killed, or ended, before it had heard of the recovery has not
        // written down what that may have cost it. The store's own report has it.
        let report = file.last_recovery.as_ref().filter(|_| hurt.is_some());
        let lost = report.map(|it| (it.restored_from_ms.unwrap_or(i64::MIN), it.at_ms));
        let expect = Expect::Everything { lost };
        let name = format!("file of worker {worker}");
        judge_file(
            options,
            worker..worker + 1,
            &file.path,
            false,
            &name,
            expect,
            problems,
        );
        let prefix = format!("she3list.w{worker}-");
        judge_snapshots(options, worker..worker + 1, &prefix, problems);
    }
}

fn judge_snapshots(
    options: &Options,
    workers: Range<usize>,
    prefix: &str,
    problems: &mut Vec<String>,
) {
    let mut snapshots: Vec<PathBuf> = std::fs::read_dir(options.data().join("snapshots"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|end| end == "db"))
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(prefix)
        })
        .collect();
    snapshots.sort();
    for path in snapshots {
        let name = format!("{:?}", path.file_name().unwrap_or_default());
        let expect = Expect::Snapshot;
        judge_file(
            options,
            workers.clone(),
            &path,
            false,
            &name,
            expect,
            problems,
        );
    }
}

fn judge_file(
    options: &Options,
    workers: Range<usize>,
    path: &Path,
    multiprocess: bool,
    name: &str,
    expect: Expect,
    problems: &mut Vec<String>,
) {
    let opened = open(path, multiprocess)
        .and_then(|database| database.connect().map_err(|error| error.to_string()));
    let connection = match opened {
        Ok(connection) => connection,
        Err(error) => return problems.push(format!("{name}: open: {error}")),
    };
    match run(&connection, "PRAGMA integrity_check", &[]) {
        Ok(rows)
            if rows.len() == 1
                && matches!(&rows[0][0], Value::Text(text) if text.as_str() == "ok") => {}
        other => problems.push(format!("{name}: integrity_check: {other:?}")),
    }
    let mut totals = Totals::default();
    for worker in workers {
        judge_worker(
            options,
            &connection,
            worker,
            expect,
            &mut totals,
            |problem| {
                problems.push(format!("{name}: worker {worker}: {problem}"));
            },
        );
    }
    let pages = integer(&connection, "PRAGMA page_count").unwrap_or(-1);
    match expect {
        Expect::Everything { .. } => println!("judged {name}: {totals:?} pages={pages}"),
        Expect::Snapshot => println!(
            "judged snapshot {name}: present={} pages={pages}",
            totals.present
        ),
    }
}

#[derive(Debug, Default)]
#[allow(dead_code, reason = "printed")]
struct Totals {
    committed: usize,
    present: usize,
    rolled_back: usize,
    /// Outcome unknown to the worker: it was killed in COMMIT, or was told so.
    unsure_kept: usize,
    unsure_absent: usize,
    uncertain: usize,
    lost_by_recovery: usize,
    busy: usize,
    read_busy: usize,
    refused: BTreeMap<String, usize>,
}

/// Whether a worker has stored anything that the file still has to have.
fn must_be_there(claims: &Claims, lost: Option<(i64, i64)>) -> bool {
    let mut committed = claims.committed.iter();
    committed.any(|tx| !is_given_up(claims, *tx, lost))
}

/// Whether the store has said that a recovery cost this transaction: to the worker, or to the
/// judge.
fn is_given_up(claims: &Claims, tx: i64, lost: Option<(i64, i64)>) -> bool {
    let at = claims.committed_at.get(&tx).copied().unwrap_or(0);
    lost.is_some_and(|(from, to)| from <= at && at <= to) || claims.given_up(tx)
}

fn judge_worker(
    options: &Options,
    connection: &Arc<Connection>,
    worker: usize,
    expect: Expect,
    totals: &mut Totals,
    mut problem: impl FnMut(String),
) {
    let claims = read(&options.directory, worker);
    if let Expect::Everything { .. } = expect {
        for error in &claims.errors {
            problem(format!("failed: {error}"));
        }
    }
    // Committed once each, and in this order, whichever copy of the worker did it.
    if let Expect::Everything { .. } = expect
        && !claims.committed.windows(2).all(|pair| pair[0] < pair[1])
    {
        problem("two copies wrote at the same time".into());
    }
    totals.committed += claims.committed.len();
    totals.busy += claims.busy;
    totals.read_busy += claims.read_busy;
    totals.rolled_back += claims.rolled_back;
    totals.uncertain += claims.uncertain;
    for (kind, count) in &claims.refused {
        *totals.refused.entry(kind.clone()).or_default() += count;
    }
    let (head, body) = tables(worker);
    let heads = match run(
        connection,
        &format!("SELECT tx, rows FROM {head} ORDER BY tx"),
        &[],
    ) {
        Ok(rows) => rows,
        Err(error) => {
            if let Expect::Everything { lost } = expect
                && must_be_there(&claims, lost)
            {
                problem(format!("heads unreadable: {error}"));
            }
            return;
        }
    };
    let rows: Vec<(i64, i64)> = heads
        .iter()
        .filter_map(|row| Some((row[0].as_int()?, row[1].as_int()?)))
        .collect();
    let found: BTreeSet<i64> = rows.iter().map(|(tx, _)| *tx).collect();
    totals.present += found.len();
    let known: BTreeSet<i64> = claims.committed.iter().copied().collect();
    let unsure: BTreeSet<i64> = claims.unsure.iter().copied().collect();
    if let Expect::Everything { lost } = expect {
        // Deletion happens in transactions divisible by `every` that were kept.
        let (keep, every) = options.keeps(worker);
        let cut = known
            .iter()
            .chain(unsure.intersection(&found))
            .filter(|tx| **tx % every == 0)
            .max()
            .map_or(i64::MIN, |tx| tx - keep);
        for tx in known.iter().filter(|tx| **tx >= cut && !found.contains(tx)) {
            if is_given_up(&claims, *tx, lost) {
                totals.lost_by_recovery += 1;
            } else {
                let at = claims.committed_at.get(tx).copied().unwrap_or(0);
                problem(format!(
                    "committed transaction {tx} LOST (committed at {at}, window {lost:?} {:?})",
                    claims.windows
                ));
            }
        }
        totals.unsure_kept += unsure.intersection(&found).count();
        totals.unsure_absent += unsure.difference(&found).count();
    }
    for tx in found
        .iter()
        .filter(|tx| !known.contains(tx) && !unsure.contains(tx))
    {
        problem(format!("transaction {tx} present but never committed"));
    }
    let mut parts = BTreeMap::<i64, i64>::new();
    match run(
        connection,
        &format!("SELECT tx, part, payload FROM {body}"),
        &[],
    ) {
        Ok(rows) => {
            for row in rows {
                let (Some(tx), Some(part), Value::Text(text)) =
                    (row[0].as_int(), row[1].as_int(), &row[2])
                else {
                    problem(format!("malformed body {row:?}"));
                    continue;
                };
                if !payload_ok(worker, tx, part, text.as_str()) {
                    problem(format!("transaction {tx} part {part} DAMAGED"));
                }
                *parts.entry(tx).or_default() += 1;
            }
        }
        Err(error) => problem(format!("bodies unreadable: {error}")),
    }
    for (tx, wanted) in &rows {
        if parts.remove(tx) != Some(*wanted) {
            problem(format!("transaction {tx} TORN"));
        }
    }
    for tx in parts.keys() {
        problem(format!("body rows without transaction {tx}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The store's own report does not excuse that the newest snapshot was not restored.
    #[test]
    fn a_recovery_from_less_than_was_there_is_a_finding() {
        for (restored_from_ms, found) in [
            (None, true),
            (Some(99), true),
            (Some(100), false),
            (Some(101), false),
        ] {
            let problem = too_old(restored_from_ms, Some(100));
            assert_eq!(
                problem.is_some(),
                found,
                "{restored_from_ms:?}: {problem:?}"
            );
            assert_eq!(too_old(restored_from_ms, None), None, "nothing was there");
        }
    }

    /// A table that cannot be read is a finding as soon as one transaction had to be in it: one
    /// that was confirmed outside the time that a recovery has cost.
    #[test]
    fn a_table_that_cannot_be_read_is_excused_only_by_a_loss_that_was_reported() {
        let window = Some((100, 200));
        for (committed, lost, told, missed) in [
            (&[][..], None, None, false),
            (&[150], None, None, true),
            (&[150, 201], window, None, true),
            (&[99, 150], window, None, true),
            (&[100, 150, 200], window, None, false),
            (&[100, 150, 200], None, window, false),
            (&[150, 250], window, Some((240, 260)), false),
        ] {
            let mut claims = Claims::default();
            for (tx, at) in (1..).zip(committed) {
                claims.committed.push(tx);
                claims.committed_at.insert(tx, *at);
            }
            claims.windows.extend(told);
            let found = must_be_there(&claims, lost);
            assert_eq!(found, missed, "{committed:?} {lost:?} {told:?}");
        }
    }
}
