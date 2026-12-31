//! What is wiped is gone from the files of the store, which are read byte by byte, also
//! after the process was killed in the middle. Every content is made up.
use clip_daemon::{
    backend::EntryTarget,
    history_store::{HistoryStore, StorePolicy},
    model::HistoryQuery,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const CHILD_MODE: &str = "CLIP_ERASURE_CHILD";
const CHILD_ROOT: &str = "CLIP_ERASURE_ROOT";
const TIMEOUT: Duration = Duration::from_secs(60);
/// In rows with and without further pages, and in files.
const SIZES: [usize; 6] = [40, 900, 5000, 60_000, 70_000, 400_000];

fn open(directory: &Path) -> HistoryStore {
    let store = HistoryStore::open(&directory.join("history.db")).unwrap();
    store
        .apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
    store
}
fn marker(name: &str, n: usize) -> String {
    format!("made-up-{name}-{n}-end")
}
/// `count` entries whose text is their marker, again and again.
fn fill(store: &HistoryStore, name: &str, count: usize) -> Vec<EntryTarget> {
    (0..count)
        .map(|n| {
            let marker = marker(name, n) + " ";
            let text = marker.repeat(SIZES[n % SIZES.len()] / marker.len() + 1);
            target(&store.insert("text/plain", text.as_bytes()).unwrap())
        })
        .collect()
}
fn target(entry: &clip_daemon::model::EntrySummary) -> EntryTarget {
    EntryTarget {
        opaque_id: entry.id.clone(),
        expected_revision: entry.revision,
    }
}
fn previews(store: &HistoryStore) -> Vec<String> {
    let query = HistoryQuery {
        query: String::new(),
        generation: 0,
        offset: 0,
        limit: 200,
        collapse_self_echoes: false,
    };
    let entries = store.query(query).unwrap().entries;
    entries.into_iter().map(|entry| entry.preview).collect()
}
/// The bytes and names of all files in the folder and below.
fn on_disk(directory: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    for file in fs::read_dir(directory).unwrap() {
        let path = file.unwrap().path();
        all.extend(path.file_name().unwrap().as_encoded_bytes());
        if path.is_dir() {
            all.extend(on_disk(&path));
        } else {
            all.extend(fs::read(&path).unwrap());
        }
    }
    all
}
/// The numbers of the entries of which a marker is there.
fn markers(bytes: &[u8]) -> HashSet<usize> {
    let marker = regex::bytes::Regex::new("made-up-text-([0-9]+)-end").unwrap();
    let numbers = marker.captures_iter(bytes).map(|it| it[1].to_vec());
    let numbers: HashSet<_> = numbers.collect();
    let parse = |it: Vec<u8>| String::from_utf8(it).unwrap().parse().unwrap();
    numbers.into_iter().map(parse).collect()
}
fn has(bytes: &[u8], wanted: &[u8]) -> bool {
    let first = wanted[0];
    let starts = bytes.iter().enumerate().filter(|(_, it)| **it == first);
    starts
        .into_iter()
        .any(|(at, _)| bytes[at..].starts_with(wanted))
}

#[test]
fn a_wipe_leaves_no_byte_of_any_entry() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(directory.path());
    let entries = fill(&store, "text", 24);
    let digests: Vec<_> = entries
        .iter()
        .map(|it| Sha256::digest(store.get(&it.opaque_id, None).unwrap().bytes))
        .collect();
    let disk = on_disk(directory.path());
    // Not the text, and not a trace that tells whether it was this text.
    assert!(has(&disk, marker("text", 0).as_bytes()) && has(&disk, &digests[0]));
    // Also of what was deleted before.
    store.remove_many(&entries[3..9]).unwrap();
    store.wipe().unwrap();
    let disk = on_disk(directory.path());
    assert!(!has(&disk, b"made-up-text"));
    assert!(digests.iter().all(|it| !has(&disk, it)));
    let names: Vec<_> = fs::read_dir(directory.path())
        .unwrap()
        .map(|it| it.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            ![
                "history.db",
                "history.db-wal",
                "history.db-shm",
                "history.db.lock",
                "history.db-contents",
            ]
            .contains(&name.as_str())
        })
        .collect();
    assert!(names.is_empty(), "{names:?}");
    assert_eq!(
        fs::read_dir(directory.path().join("history.db-contents"))
            .unwrap()
            .count(),
        0
    );
    // And it goes on.
    fill(&store, "after", 7);
    assert_eq!(previews(&store).len(), 7);
    store.shutdown().unwrap();
    drop(store);
    assert_eq!(previews(&open(directory.path())).len(), 7);
}

struct Killed(Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Run `mode` in a process of its own and kill it `after` it began. Says whether it had
/// already reported the end of the work.
fn killed(mode: &str, root: &Path, after: Kill) -> bool {
    let log = File::create(root.join("log")).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_MODE, mode)
        .env(CHILD_ROOT, root)
        .env("HOME", root)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let mut child = Killed(child);
    let until = |what: &str, child: &mut Killed| {
        let start = Instant::now();
        while !root.join(what).exists() {
            let log = || fs::read_to_string(root.join("log")).unwrap();
            assert!(child.0.try_wait().unwrap().is_none(), "{}", log());
            assert!(start.elapsed() < TIMEOUT, "{}", log());
            thread::sleep(Duration::from_micros(200));
        }
    };
    until("begins", &mut child);
    match after {
        Kill::After(moment) => thread::sleep(moment),
        Kill::Done => until("done", &mut child),
    }
    drop(child);
    root.join("done").exists()
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        let to = to.join(file.file_name());
        if file.path().is_dir() {
            copy(&file.path(), &to);
        } else {
            fs::copy(file.path(), to).unwrap();
        }
    }
}

#[derive(Clone, Copy)]
enum Kill {
    After(Duration),
    Done,
}

/// How long to wait before each kill, spread over the time the whole work takes here.
fn moments(mode: &str, prepare: impl Fn(&Path)) -> Vec<Duration> {
    let root = tempfile::tempdir().unwrap();
    prepare(root.path());
    assert!(killed(mode, root.path(), Kill::Done));
    let at = |name: &str| {
        fs::metadata(root.path().join(name))
            .unwrap()
            .modified()
            .unwrap()
    };
    let whole = at("done").duration_since(at("begins")).unwrap();
    (0..22).map(|n| whole * n / 19).collect()
}

#[test]
fn a_kill_in_the_middle_of_a_deletion_leaves_all_or_nothing() {
    const COUNT: usize = 60;
    let made = tempfile::tempdir().unwrap();
    let store = open(&made.path().join("history"));
    let mut targets = String::new();
    for (n, entry) in fill(&store, "text", COUNT).into_iter().enumerate() {
        if n % 2 == 0 {
            targets += &format!("{} {}\n", entry.opaque_id, entry.expected_revision);
        }
    }
    store.shutdown().unwrap();
    drop(store);
    fs::write(made.path().join("targets"), targets).unwrap();

    for mode in ["wipe", "delete"] {
        let gone = |n: usize| mode == "wipe" || n.is_multiple_of(2);
        let (mut before, mut after) = (0, 0);
        for moment in moments(mode, |root| copy(made.path(), root)) {
            let root = tempfile::tempdir().unwrap();
            copy(made.path(), root.path());
            let done = killed(mode, root.path(), Kill::After(moment));
            let history = root.path().join("history");
            let store = open(&history);
            let left = previews(&store).len();
            if left == COUNT {
                assert!(!done, "{mode} was reported and is not there");
                before += 1;
            } else {
                assert_eq!(left, (0..COUNT).filter(|n| !gone(*n)).count(), "{mode}");
                let expected: HashSet<_> = (0..COUNT).filter(|n| !gone(*n)).collect();
                if mode == "wipe" {
                    let markers = markers(&on_disk(&history));
                    assert_eq!(markers, expected, "{mode} after {moment:?}");
                }
                after += 1;
            }
            // Whatever is left is whole.
            let files = fs::read_dir(history.join("history.db-contents")).unwrap();
            let large = (0..COUNT).filter(|n| SIZES[n % SIZES.len()] > 65_536);
            let expected = large.filter(|n| left == COUNT || !gone(*n)).count();
            assert_eq!(files.count(), expected);
            store.shutdown().unwrap();
        }
        eprintln!("{mode}: killed before the decision {before} times, after it {after} times");
    }
}

fn old_history(directory: &Path) {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("test_support/history-v2");
    fs::create_dir_all(directory).unwrap();
    for name in ["history.db", "history.db-wal"] {
        let packed = File::open(made.join(format!("{name}.gz"))).unwrap();
        let mut file = File::create(directory.join(name)).unwrap();
        std::io::copy(&mut flate2::read::GzDecoder::new(packed), &mut file).unwrap();
    }
}

#[test]
fn a_kill_while_the_old_history_is_taken_over_loses_nothing() {
    for moment in moments("open", |root| old_history(&root.join("history"))) {
        let root = tempfile::tempdir().unwrap();
        let history = root.path().join("history");
        old_history(&history);
        killed("open", root.path(), Kill::After(moment));
        let store = open(&history);
        assert_eq!(previews(&store).len(), 9, "after {moment:?}");
        let files = fs::read_dir(history.join("history.db-contents")).unwrap();
        assert_eq!(files.count(), 2, "after {moment:?}");
        assert!(!has(&on_disk(&history), b"deletedmarker"));
        store.shutdown().unwrap();
    }
}

/// Runs alone in a process that a test above started. In a normal run it does nothing.
#[test]
fn child_process() {
    let Ok(mode) = std::env::var(CHILD_MODE) else {
        return;
    };
    let root = PathBuf::from(std::env::var_os(CHILD_ROOT).unwrap());
    let begins = || fs::write(root.join("begins"), "").unwrap();
    if mode == "open" {
        begins();
    }
    let store = open(&root.join("history"));
    match mode.as_str() {
        "open" => {}
        "wipe" => {
            begins();
            store.wipe().unwrap();
        }
        "delete" => {
            let targets = fs::read_to_string(root.join("targets")).unwrap();
            let targets: Vec<_> = targets
                .lines()
                .map(|line| line.split_once(' ').unwrap())
                .map(|(id, revision)| EntryTarget {
                    opaque_id: id.into(),
                    expected_revision: revision.parse().unwrap(),
                })
                .collect();
            begins();
            store.remove_many(&targets).unwrap();
        }
        _ => panic!("unknown mode {mode}"),
    }
    fs::write(root.join("done"), "").unwrap();
    thread::sleep(TIMEOUT);
}
