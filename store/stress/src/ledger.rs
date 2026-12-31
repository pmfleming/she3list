//! What each worker says it did, kept outside the database. Plain appends to a
//! file survive SIGKILL, so the ledger is the truth the database is judged by.
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, limit: u64) -> u64 {
        (self.next() >> 11) % limit.max(1)
    }
}

/// Table names of a worker: its namespace.
pub fn tables(worker: usize) -> (String, String) {
    (format!("w{worker}__head"), format!("w{worker}__body"))
}

fn hash(worker: usize, tx: i64, part: i64) -> u64 {
    let mut rng = Rng::new((worker as u64) << 48 ^ (tx as u64) << 8 ^ part as u64);
    rng.next();
    rng.next()
}

/// The parts of a large transaction. Their numbers say how long they are.
pub const LONG_PARTS: i64 = 1 << 30;
pub const LONG_PART: usize = 64 << 10;
pub const SHORT_PARTS: i64 = 1 << 29;
pub const SHORT_PART: usize = 2000;

/// A payload nobody else could have written, of a length that varies from a few
/// bytes to several pages, or is fixed for the parts of a large transaction.
pub fn payload(worker: usize, tx: i64, part: i64) -> String {
    let hash = hash(worker, tx, part);
    let length = if part >= LONG_PARTS {
        LONG_PART
    } else if part >= SHORT_PARTS {
        SHORT_PART
    } else if hash.is_multiple_of(37) {
        9000
    } else {
        (hash % 400) as usize
    };
    let word = format!("{hash:016x}.");
    word.repeat(length / word.len() + 1)
}

pub fn payload_ok(worker: usize, tx: i64, part: i64, found: &str) -> bool {
    found == payload(worker, tx, part)
}

pub struct Ledger {
    file: File,
    stop: [PathBuf; 2],
    keep: i64,
    waits: Vec<u64>,
    waits_path: PathBuf,
    worker: (PathBuf, usize),
}

#[derive(Default)]
pub struct Claims {
    pub committed: Vec<i64>,
    /// When the worker heard so, in Unix milliseconds.
    pub committed_at: BTreeMap<i64, i64>,
    /// COMMIT was issued, and the worker died or failed before hearing back.
    pub unsure: Vec<i64>,
    pub busy: usize,
    pub read_busy: usize,
    pub rolled_back: usize,
    /// Reported by the store as not stored.
    pub refused: BTreeMap<String, usize>,
    pub uncertain: usize,
    /// Times between the snapshot that was restored and the recovery that did
    /// so. What was committed in between is lost, and the store said so. A
    /// snapshot gets its time just before it looks, so what was committed in that
    /// same millisecond may be in it or not.
    pub windows: Vec<(i64, i64)>,
    /// Of the commits with an unknown outcome, seen at the next start.
    pub kept: usize,
    pub absent: usize,
    pub errors: Vec<String>,
    pub last: i64,
}

impl Claims {
    pub fn given_up(&self, tx: i64) -> bool {
        let at = self.committed_at.get(&tx).copied().unwrap_or(0);
        self.windows
            .iter()
            .any(|(from, to)| *from <= at && at <= *to)
    }
}

impl Ledger {
    pub fn open(directory: &Path, worker: usize, keep: i64) -> std::io::Result<Self> {
        Ok(Self {
            file: OpenOptions::new()
                .create(true)
                .append(true)
                .open(path(directory, worker))?,
            stop: [
                directory.join("stop"),
                directory.join(format!("stop-{}", std::process::id())),
            ],
            worker: (directory.to_owned(), worker),
            keep,
            waits: Vec::new(),
            waits_path: directory.join(format!("waits-{worker}")),
        })
    }
    /// Only the process that owns the namespace may ask: before that, another
    /// copy of this worker may still be writing.
    pub fn next_transaction(&self) -> i64 {
        read(&self.worker.0, self.worker.1).last + 1
    }
    pub fn keep(&self) -> i64 {
        self.keep
    }
    pub fn stop_requested(&self) -> bool {
        self.stop.iter().any(|path| path.exists())
    }
    /// Write down what the store says it lost, unless it is written already.
    pub fn recovered(&mut self, from: Option<i64>, to: i64) {
        let from = from.unwrap_or(0);
        if !read(&self.worker.0, self.worker.1)
            .windows
            .contains(&(from, to))
        {
            self.line(format!("window {from} {to}\n"));
        }
    }
    fn line(&mut self, line: String) {
        self.file.write_all(line.as_bytes()).expect("ledger write");
    }
    /// What the first look after a start showed about an unknown outcome.
    pub fn settled(&mut self, tx: i64, kept: bool) {
        let what = if kept { "kept" } else { "absent" };
        self.line(format!("{what} {tx} {}\n", now_ms()));
    }
    pub fn note(&mut self, what: &str, tx: i64) {
        // One write call per line, so a kill leaves at most one partial line.
        let line = format!("{what} {tx}\n");
        self.file.write_all(line.as_bytes()).expect("ledger write");
    }
    pub fn committing(&mut self, tx: i64) {
        self.note("committing", tx);
    }
    pub fn committed(&mut self, tx: i64) {
        let line = format!("committed {tx} {}\n", now_ms());
        self.file.write_all(line.as_bytes()).expect("ledger write");
    }
    pub fn error(&mut self, message: &str) {
        let line = format!("error {}\n", message.replace('\n', " "));
        self.file.write_all(line.as_bytes()).expect("ledger write");
    }
    pub fn waited(&mut self, wait: Duration) {
        self.waits.push(wait.as_micros() as u64);
        if self.waits.len() >= 64 {
            let mut lines = String::new();
            for wait in self.waits.drain(..) {
                lines.push_str(&format!("{wait}\n"));
            }
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.waits_path)
            {
                let _ = file.write_all(lines.as_bytes());
            }
        }
    }
}

fn path(directory: &Path, worker: usize) -> PathBuf {
    directory.join(format!("ledger-{worker}"))
}

pub fn read(directory: &Path, worker: usize) -> Claims {
    let text = std::fs::read_to_string(path(directory, worker)).unwrap_or_default();
    let mut claims = Claims::default();
    for line in text.lines() {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        let mut numbers = rest.split(' ').map(|part| part.parse::<i64>().unwrap_or(0));
        let (tx, at) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
        match what {
            "committing" => claims.unsure.push(tx),
            "committed" => {
                claims.unsure.retain(|unsure| *unsure != tx);
                claims.committed.push(tx);
                claims.committed_at.insert(tx, at);
            }
            "rolledback" => claims.rolled_back += 1,
            "busy" => {
                claims.unsure.retain(|unsure| *unsure != tx);
                claims.busy += 1;
            }
            "window" => {
                claims.windows.push((tx, at));
                continue;
            }
            "kept" => {
                claims.unsure.retain(|unsure| *unsure != tx);
                claims.committed.push(tx);
                claims.committed_at.insert(tx, at);
                claims.kept += 1;
            }
            "absent" => {
                claims.unsure.retain(|unsure| *unsure != tx);
                claims.absent += 1;
            }
            "read-busy" => claims.read_busy += 1,
            "uncertain" => claims.uncertain += 1,
            "timedout" | "unavailable" => {
                claims.unsure.retain(|unsure| *unsure != tx);
                *claims.refused.entry(what.to_owned()).or_default() += 1;
            }
            "error" => claims.errors.push(rest.to_owned()),
            _ => {}
        }
        if what != "error" {
            claims.last = claims.last.max(tx);
        }
    }
    claims
}

pub fn waits(directory: &Path, workers: usize) -> Vec<u64> {
    let mut waits: Vec<u64> = (0..workers)
        .filter_map(|worker| {
            std::fs::read_to_string(directory.join(format!("waits-{worker}"))).ok()
        })
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| line.parse().ok())
                .collect::<Vec<_>>()
        })
        .collect();
    waits.sort_unstable();
    waits
}
