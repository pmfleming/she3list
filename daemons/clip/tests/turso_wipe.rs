//! What is wiped is gone from the files of the store, which are read byte by byte, also after
//! the process was killed in the middle. What is deleted is gone from the history. Every
//! content is made up.
use clip_daemon::{
    backend::EntryTarget,
    history_store::{HistoryStore, StorePolicy, Unfinished},
    model::{EntrySummary, HistoryQuery},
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

const CHILD_MODE: &str = "CLIP_WIPE_CHILD";
const CHILD_ROOT: &str = "CLIP_WIPE_ROOT";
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
fn target(entry: &EntrySummary) -> EntryTarget {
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
        .map(|it| Sha256::digest(store.get(&it.opaque_id, None).unwrap().bytes()))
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
    // The rest of a wipe is the daemon's, and there is a mark until it has done that.
    assert_eq!(store.unfinished().unwrap(), Some(Unfinished::Clear));
    store.set_unfinished(None).unwrap();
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

/// All entries with their contents.
fn whole(store: &HistoryStore) -> Vec<(EntrySummary, Vec<u8>)> {
    let query = HistoryQuery {
        query: String::new(),
        generation: 0,
        offset: 0,
        limit: 200,
        collapse_self_echoes: false,
    };
    let entries = store.query(query).unwrap().entries.into_iter();
    entries
        .map(|it| {
            let stored = store.get(&it.id, Some(it.revision)).unwrap();
            (it, stored.bytes().to_vec())
        })
        .collect()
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

/// What a kill hit, by what it left on the disk.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
enum Hit {
    /// Nothing has changed.
    Before,
    /// There is a part of something new, and the old is still what counts.
    Begun,
    /// The new is what counts, but the process had more to do.
    Decided,
    /// The process was done.
    After,
}
/// What the files say about putting a new database into the place of the old one.
fn replacing(history: &Path) -> Hit {
    let decided = ["history.db-ready", "history.db-wiped"];
    if decided.iter().any(|it| history.join(it).exists()) {
        Hit::Decided
    } else if history.join("history.db-new").exists() {
        Hit::Begun
    } else {
        Hit::Before
    }
}

/// Kill the process at moments that are spread evenly over the time its work takes. That is
/// measured once, and corrected when a kill comes much earlier or later than it should. Then
/// go on until each of `wanted` was hit too, or this would have tested nothing.
fn kill_all_over(
    mode: &str,
    wanted: &[Hit],
    prepare: impl Fn(&Path),
    look: impl Fn(&Path, bool) -> Hit,
) {
    const KILLS: u32 = 22;
    const MOST: u32 = 400;
    let kill = |after| {
        let root = tempfile::tempdir().unwrap();
        prepare(root.path());
        let done = killed(mode, root.path(), after);
        (look(root.path(), done), root)
    };
    let (last, root) = kill(Kill::Done);
    assert_eq!(last, Hit::After);
    let whole = fs::read_to_string(root.path().join("done")).unwrap();
    let mut whole = Duration::from_micros(whole.parse().unwrap());
    let mut hits = Vec::new();
    for n in 0..KILLS {
        // Early and late ones in turns, the last ones after the end.
        let moment = whole * (n * 7 % KILLS) / (KILLS - 3);
        let (hit, _) = kill(Kill::After(moment));
        hits.push((hit, moment));
        if hit == Hit::Before && moment > whole / 2 {
            whole = whole * 3 / 2;
        } else if hit == Hit::After && moment < whole / 2 {
            whole = whole * 2 / 3;
        }
    }
    for wanted in wanted {
        while !hits.iter().any(|(hit, _)| hit == wanted) {
            let count = hits.len() as u32;
            assert!(
                count < MOST,
                "{mode}: no kill came when it was {wanted:?}: {hits:?}"
            );
            // Somewhere between the last one that was too early and the first that was too
            // late, or around both if the machine is in no mood to be measured.
            let moments = |late: bool| {
                hits.iter()
                    .filter(move |(hit, _)| if late { hit > wanted } else { hit < wanted })
                    .map(|(_, moment)| *moment)
            };
            let early = moments(false).max().unwrap_or_default();
            let late = moments(true).min().unwrap_or(whole);
            let (from, to) = (early.min(late) * 9 / 10, early.max(late) * 11 / 10);
            let moment = from + (to - from) * (count * 7 % 19) / 18;
            hits.push((kill(Kill::After(moment)).0, moment));
        }
    }
    let count = |wanted| hits.iter().filter(|(hit, _)| *hit == wanted).count();
    eprintln!(
        "{mode}: killed {} times before anything was done, {} before it was decided, {} until its end, {} after it",
        count(Hit::Before),
        count(Hit::Begun),
        count(Hit::Decided),
        count(Hit::After)
    );
}

#[test]
fn a_kill_in_the_middle_of_a_wipe_leaves_all_or_nothing() {
    all_or_nothing("wipe", &[Hit::Begun, Hit::Decided], |_| true);
}
/// The even ones are deleted. A kill leaves all of them or none, all others whole, and after
/// the next start no content file without its entry. The database file may still have their
/// text, as only a wipe replaces it.
#[test]
fn a_kill_in_the_middle_of_a_deletion_leaves_all_or_nothing() {
    all_or_nothing("delete", &[Hit::Decided], |n| n.is_multiple_of(2));
}
fn all_or_nothing(mode: &str, wanted: &[Hit], gone: impl Fn(usize) -> bool) {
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

    kill_all_over(
        mode,
        wanted,
        |root| copy(made.path(), root),
        |root, done| {
            let history = root.join("history");
            let replacing = replacing(&history);
            let store = open(&history);
            let left = previews(&store).len();
            let all = left == COUNT;
            // Whatever is left is whole.
            for (entry, bytes) in whole(&store) {
                let marker = &entry.preview[..entry.preview.find(' ').unwrap()];
                let text = format!("{marker} ").into_bytes();
                assert!(bytes.chunks(text.len()).all(|it| it == text), "{marker}");
            }
            store.shutdown().unwrap();
            let expected: HashSet<_> = (0..COUNT).filter(|n| all || !gone(*n)).collect();
            assert_eq!(left, expected.len(), "{mode}");
            let markers = markers(&on_disk(&history));
            if mode == "wipe" {
                assert_eq!(markers, expected);
            } else {
                assert!(markers.is_superset(&expected));
            }
            let large = expected.iter().filter(|n| SIZES[*n % SIZES.len()] > 65_536);
            let files = fs::read_dir(history.join("history.db-contents")).unwrap();
            assert_eq!(files.count(), large.count());
            if all {
                let answered = root.join("answered").exists();
                assert!(!answered, "{mode} was reported and is not there");
                assert!(
                    replacing < Hit::Decided,
                    "{mode} was decided and is not there"
                );
                replacing
            } else if done {
                Hit::After
            } else {
                Hit::Decided
            }
        },
    );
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
    kill_all_over(
        "open",
        &[Hit::Begun, Hit::Decided],
        |root| old_history(&root.join("history")),
        |root, done| {
            let history = root.join("history");
            // In the header: the layout of the file that has the name.
            let layout = fs::read(history.join("history.db")).map(|it| it[60..64] == [0, 0, 0, 3]);
            let hit = match (done, layout) {
                (true, _) => Hit::After,
                (_, Ok(true)) => Hit::Decided,
                _ => replacing(&history),
            };
            let store = open(&history);
            assert_eq!(previews(&store).len(), 9);
            let files = fs::read_dir(history.join("history.db-contents")).unwrap();
            assert_eq!(files.count(), 2);
            store.shutdown().unwrap();
            assert!(!has(&on_disk(&history), b"deletedmarker"));
            hit
        },
    );
}

/// Runs alone in a process that a test above started. In a normal run it does nothing.
#[test]
fn child_process() {
    let Ok(mode) = std::env::var(CHILD_MODE) else {
        return;
    };
    let root = PathBuf::from(std::env::var_os(CHILD_ROOT).unwrap());
    let mut start = Instant::now();
    let mut begins = || {
        start = Instant::now();
        fs::write(root.join("begins"), "").unwrap();
    };
    if mode == "open" {
        begins();
    }
    let store = open(&root.join("history"));
    match mode.as_str() {
        "open" => {}
        "wipe" => {
            begins();
            store.wipe().unwrap();
            fs::write(root.join("answered"), "").unwrap();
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
            fs::write(root.join("answered"), "").unwrap();
            // Which moves the log into the file, where a kill may come as well.
            store.shutdown().unwrap();
        }
        _ => panic!("unknown mode {mode}"),
    }
    // Under another name first, so that nobody finds it empty.
    fs::write(root.join("doing"), start.elapsed().as_micros().to_string()).unwrap();
    fs::rename(root.join("doing"), root.join("done")).unwrap();
    thread::sleep(TIMEOUT);
}
